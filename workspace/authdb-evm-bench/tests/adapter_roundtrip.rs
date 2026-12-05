//! Integration test: EvmAuthDB against a kvdb-memorydb-backed `Arc<dyn KeyValueDB>`.
//!
//! Verifies four behaviors end-to-end:
//!   1. `warmup_fill_in` seeds accounts / slots / codes without tripping the
//!      adapter's `get_count` / `set_count` metrics.
//!   2. `DatabaseCommit::commit` writes a TAG_TOMBSTONE row on self-destruct,
//!      and `basic` subsequently reads back `None`.
//!   3. A changed `StorageSlot` (present != original) flows through `commit`
//!      and comes back on `storage()`.
//!   4. Contract code is written exactly once per `code_hash` (seen_codes dedup).

use authdb_evm_bench::adapter::EvmAuthDB;
use authdb_evm_bench::block_meta::{BlockMetaAux, BlockMetaAuxIndex};
use authdb_evm_bench::types::{AccountInfo as OnDiskAccountInfo, AccountSnapshotOnDisk, CacheSnapshotOnDisk};
use kvdb::KeyValueDB;
use std::sync::Arc;
use tempdir::TempDir;

fn make_memkv_adapter() -> EvmAuthDB<Arc<dyn KeyValueDB>> {
    // 1 column is enough for the adapter's single-namespace usage.
    let kv: Arc<dyn KeyValueDB> = Arc::new(kvdb_memorydb::create(1));

    let td = TempDir::new("bma").unwrap();
    let p = td.path().join("block_meta_aux.bin");
    std::fs::write(
        &p,
        authdb_evm_bench::block_meta::serialize_file(&[(
            13000000,
            BlockMetaAux { hash: [0x11; 32], gas_used: 21000, uncles: Vec::new() },
        )])
        .unwrap(),
    )
    .unwrap();
    let bha = BlockMetaAuxIndex::load(&p).unwrap();

    // The TempDir must outlive the test; leaking keeps the directory on disk
    // until process exit. That's fine for a unit-test binary.
    Box::leak(Box::new(td));

    EvmAuthDB::new(kv, bha)
}

/// Construct a revm 3.1.1 `Account` with the given field flags.
/// revm 3.1.1 uses struct fields (no `AccountStatus` bitflag enum), so every
/// test-side helper that wants "Created" / "SelfDestructed" must set the
/// individual booleans.
fn make_account(
    info: revm::primitives::AccountInfo,
    storage: revm::primitives::HashMap<revm::primitives::U256, revm::primitives::StorageSlot>,
    is_touched: bool,
    is_destroyed: bool,
    storage_cleared: bool,
) -> revm::primitives::Account {
    revm::primitives::Account {
        info,
        storage,
        storage_cleared,
        is_destroyed,
        is_touched,
        is_not_existing: false,
    }
}

#[test]
fn warmup_writes_prestate_without_counting() {
    use authdb_evm_bench::warmup::warmup_fill_in;
    use revm::primitives::{Address as RA, U256 as RU};
    use revm::Database;

    let mut db = make_memkv_adapter();
    let snap = CacheSnapshotOnDisk {
        block_number: 13000000,
        has_state_clear: true,
        accounts: vec![(
            [7u8; 20],
            AccountSnapshotOnDisk {
                info: Some(OnDiskAccountInfo {
                    balance: [1u8; 32],
                    nonce: 3,
                    code_hash: [0xAB; 32],
                }),
                storage: vec![([0u8; 32], [0x42u8; 32])],
            },
        )],
        codes: vec![([0xAB; 32], b"EVM".to_vec())],
    };

    let gets_before = db.get_count();
    let sets_before = db.set_count();
    warmup_fill_in(&mut db, &snap);
    // Counters must NOT increment during warmup — this is the whole point of
    // bypassing `set_counted` in the warmup path.
    assert_eq!(db.get_count(), gets_before, "warmup get counted");
    assert_eq!(db.set_count(), sets_before, "warmup set counted");

    // Verify the primed values are reachable through the revm Database trait.
    let acct = db.basic(RA::from([7u8; 20])).unwrap();
    assert!(acct.is_some(), "account should be present after warmup");

    let slot_val = db.storage(RA::from([7u8; 20]), RU::ZERO).unwrap();
    assert_eq!(slot_val.to_be_bytes::<32>(), [0x42u8; 32]);

    let code = db
        .code_by_hash(revm::primitives::B256::from([0xAB; 32]))
        .unwrap();
    assert_eq!(code.bytes().as_ref(), b"EVM");
}

#[test]
fn commit_writes_selfdestruct_tombstone() {
    use revm::primitives::{
        AccountInfo, Address as RA, B256 as RB256, HashMap as RHashMap, U256 as RU,
    };
    use revm::{Database, DatabaseCommit};

    let mut db = make_memkv_adapter();
    let addr = RA::from([9u8; 20]);

    // 1. Create the account (Touched | Created → is_touched + storage_cleared).
    let info = AccountInfo {
        nonce: 1,
        balance: RU::from(100u64),
        code_hash: RB256::zero(),
        code: None,
    };
    let created = make_account(
        info.clone(),
        RHashMap::new(),
        /*is_touched=*/ true,
        /*is_destroyed=*/ false,
        /*storage_cleared=*/ true,
    );
    let mut changes: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes.insert(addr, created);
    db.commit(changes);

    let before = db.basic(addr).unwrap();
    assert!(before.is_some(), "account must exist after Created commit");

    // 2. Selfdestruct (Touched | SelfDestructed → is_touched + is_destroyed).
    let dead = make_account(
        AccountInfo::default(),
        RHashMap::new(),
        /*is_touched=*/ true,
        /*is_destroyed=*/ true,
        /*storage_cleared=*/ false,
    );
    let mut changes2: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes2.insert(addr, dead);
    db.commit(changes2);

    let after = db.basic(addr).unwrap();
    assert!(after.is_none(), "tombstone must read as None (Nonexistent)");
}

#[test]
fn commit_stores_and_reads_storage_slot_diff() {
    use revm::primitives::{
        AccountInfo, Address as RA, B256 as RB256, HashMap as RHashMap, StorageSlot, U256 as RU,
    };
    use revm::{Database, DatabaseCommit};

    let mut db = make_memkv_adapter();
    let addr = RA::from([1u8; 20]);

    // revm 3.1.1's `StorageSlot` has no `new_changed` constructor — just the
    // two public fields. The adapter writes a slot iff present != original.
    let mut storage: RHashMap<RU, StorageSlot> = RHashMap::new();
    storage.insert(
        RU::from(1u64),
        StorageSlot {
            original_value: RU::ZERO,
            present_value: RU::from(99u64),
        },
    );
    let info = AccountInfo {
        nonce: 0,
        balance: RU::ZERO,
        code_hash: RB256::zero(),
        code: None,
    };
    let acc = make_account(
        info,
        storage,
        /*is_touched=*/ true,
        /*is_destroyed=*/ false,
        /*storage_cleared=*/ false,
    );

    let mut changes: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes.insert(addr, acc);
    db.commit(changes);

    let v = db.storage(addr, RU::from(1u64)).unwrap();
    assert_eq!(v, RU::from(99u64));
}

#[test]
fn commit_stores_code_deduped() {
    use revm::primitives::{
        AccountInfo, Address as RA, Bytecode, Bytes, HashMap as RHashMap, U256 as RU,
    };
    use revm::{Database, DatabaseCommit};

    let mut db = make_memkv_adapter();
    let bc_bytes = Bytes::from(b"hello_code".to_vec());
    let bc = Bytecode::new_raw(bc_bytes.clone());
    // revm 3.1.1's Bytecode exposes `hash()` (not `hash_slow`).
    let ch = bc.hash();
    let info = AccountInfo {
        nonce: 1,
        balance: RU::ZERO,
        code_hash: ch,
        code: Some(bc),
    };

    let addr = RA::from([2u8; 20]);
    let acc = make_account(
        info,
        RHashMap::new(),
        /*is_touched=*/ true,
        /*is_destroyed=*/ false,
        /*storage_cleared=*/ true,
    );
    let mut changes: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes.insert(addr, acc);
    db.commit(changes);

    let sets_after_first = db.set_count();

    // Re-commit with the info we read back (which has code=None per
    // `EvmAuthDB::basic`, matching revm's lazy-code contract). Net new sets
    // should be 0 or 1 — at most the basic row gets re-written; the code path
    // must NOT re-write because `seen_codes` already tracks `ch`.
    let info2 = db.basic(addr).unwrap().unwrap();
    let acc2 = make_account(
        info2,
        RHashMap::new(),
        /*is_touched=*/ true,
        /*is_destroyed=*/ false,
        /*storage_cleared=*/ false,
    );
    let mut changes2: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes2.insert(addr, acc2);
    db.commit(changes2);

    let sets_after_second = db.set_count();
    assert!(
        sets_after_second - sets_after_first <= 1,
        "code path must not re-write dedup'd hash (delta = {})",
        sets_after_second - sets_after_first
    );

    let read = db.code_by_hash(ch).unwrap();
    assert_eq!(read.bytes().as_ref(), b"hello_code");
}

// ─────────────────────────────────────────────────────────────────────────────
// Cache-path variants: same four invariants, now exercised against
// `FlushingCacheDb`. Plus one end-to-end "commit + drain → AuthDB really has
// the bytes" test covering the flush pipeline.
// ─────────────────────────────────────────────────────────────────────────────

use authdb::AuthDB;
use authdb_evm_bench::cache::FlushingCacheDb;
use std::sync::Mutex;

fn make_memkv_flushing_cache() -> (
    FlushingCacheDb<Arc<dyn KeyValueDB>>,
    Arc<Mutex<Arc<dyn KeyValueDB>>>,
) {
    let kv: Arc<dyn KeyValueDB> = Arc::new(kvdb_memorydb::create(1));

    let td = TempDir::new("bma_cache").unwrap();
    let p = td.path().join("block_meta_aux.bin");
    std::fs::write(
        &p,
        authdb_evm_bench::block_meta::serialize_file(&[(
            13000000,
            BlockMetaAux {
                hash: [0x22; 32],
                gas_used: 21000,
                uncles: Vec::new(),
            },
        )])
        .unwrap(),
    )
    .unwrap();
    let bma = authdb_evm_bench::block_meta::BlockMetaAuxIndex::load(&p).unwrap();
    Box::leak(Box::new(td));

    let authdb = Arc::new(Mutex::new(kv));
    let flushing = FlushingCacheDb::new(Arc::clone(&authdb), Arc::new(bma));
    (flushing, authdb)
}

#[test]
fn cache_warmup_writes_prestate_without_counting() {
    // Cache-path analog of `warmup_writes_prestate_without_counting`: seeding
    // the cache from a snapshot must NOT bump `authdb_sets` — seeding is an
    // initialization, not an EVM-driven write.
    use authdb_evm_bench::types::{
        AccountInfo as OnDiskAccountInfo, AccountSnapshotOnDisk, CacheSnapshotOnDisk,
    };
    use revm::primitives::{Address as RA, U256 as RU};
    use revm::Database;

    let (mut flushing, _authdb) = make_memkv_flushing_cache();
    let snap = CacheSnapshotOnDisk {
        block_number: 13000000,
        has_state_clear: true,
        accounts: vec![(
            [7u8; 20],
            AccountSnapshotOnDisk {
                info: Some(OnDiskAccountInfo {
                    balance: [1u8; 32],
                    nonce: 3,
                    code_hash: [0xAB; 32],
                }),
                storage: vec![([0u8; 32], [0x42u8; 32])],
            },
        )],
        codes: vec![([0xAB; 32], b"EVM".to_vec())],
    };

    let as_before = flushing.authdb_sets();
    flushing.cache_seed_from_snapshot(&snap);
    assert_eq!(flushing.authdb_sets(), as_before, "seed must not count as AuthDB write");

    // Reading must hit the cache (authdb_gets stays flat).
    let ag_before = flushing.authdb_gets();
    let acct = flushing.basic(RA::from([7u8; 20])).unwrap();
    assert!(acct.is_some(), "account primed by seed must be visible");
    let slot_val = flushing.storage(RA::from([7u8; 20]), RU::ZERO).unwrap();
    assert_eq!(slot_val.to_be_bytes::<32>(), [0x42u8; 32]);
    let code = flushing
        .code_by_hash(revm::primitives::B256::from([0xAB; 32]))
        .unwrap();
    assert_eq!(code.bytes().as_ref(), b"EVM");
    assert_eq!(
        flushing.authdb_gets(),
        ag_before,
        "seeded reads must hit the cache, not fall through to AuthDB"
    );
}

#[test]
fn cache_commit_writes_selfdestruct_tombstone() {
    use revm::primitives::{
        AccountInfo, Address as RA, B256 as RB256, HashMap as RHashMap, U256 as RU,
    };
    use revm::{Database, DatabaseCommit};

    let (mut flushing, _authdb) = make_memkv_flushing_cache();
    let addr = RA::from([9u8; 20]);

    let info = AccountInfo {
        nonce: 1,
        balance: RU::from(100u64),
        code_hash: RB256::zero(),
        code: None,
    };
    let created = make_account(
        info.clone(),
        RHashMap::new(),
        true,
        false,
        true,
    );
    let mut changes: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes.insert(addr, created);
    flushing.commit(changes);
    flushing.drain_pending_to_authdb();

    let before = flushing.basic(addr).unwrap();
    assert!(before.is_some(), "account must exist after Created commit + drain");

    let dead = make_account(
        AccountInfo::default(),
        RHashMap::new(),
        true,
        true,
        false,
    );
    let mut changes2: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes2.insert(addr, dead);
    flushing.commit(changes2);
    flushing.drain_pending_to_authdb();

    let after = flushing.basic(addr).unwrap();
    assert!(after.is_none(), "selfdestructed account must read as None");
}

#[test]
fn cache_commit_stores_and_reads_storage_slot_diff() {
    use revm::primitives::{
        AccountInfo, Address as RA, B256 as RB256, HashMap as RHashMap, StorageSlot, U256 as RU,
    };
    use revm::{Database, DatabaseCommit};

    let (mut flushing, _authdb) = make_memkv_flushing_cache();
    let addr = RA::from([1u8; 20]);

    let mut storage: RHashMap<RU, StorageSlot> = RHashMap::new();
    storage.insert(
        RU::from(1u64),
        StorageSlot {
            original_value: RU::ZERO,
            present_value: RU::from(99u64),
        },
    );
    let info = AccountInfo {
        nonce: 0,
        balance: RU::ZERO,
        code_hash: RB256::zero(),
        code: None,
    };
    let acc = make_account(info, storage, true, false, false);

    let mut changes: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes.insert(addr, acc);
    flushing.commit(changes);
    flushing.drain_pending_to_authdb();

    let v = flushing.storage(addr, RU::from(1u64)).unwrap();
    assert_eq!(v, RU::from(99u64));
}

#[test]
fn cache_commit_stores_code_deduped() {
    use revm::primitives::{
        AccountInfo, Address as RA, Bytecode, Bytes, HashMap as RHashMap, U256 as RU,
    };
    use revm::{DatabaseCommit};

    let (mut flushing, _authdb) = make_memkv_flushing_cache();
    let bc_bytes = Bytes::from(b"hello_code".to_vec());
    let bc = Bytecode::new_raw(bc_bytes.clone());
    let ch = bc.hash();
    let info = AccountInfo {
        nonce: 1,
        balance: RU::ZERO,
        code_hash: ch,
        code: Some(bc.clone()),
    };

    let addr = RA::from([2u8; 20]);
    let acc = make_account(info, RHashMap::new(), true, false, true);
    let mut changes: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes.insert(addr, acc);
    flushing.commit(changes);
    flushing.drain_pending_to_authdb();
    let sets_after_first = flushing.authdb_sets();

    // Re-commit with the same bytecode but a freshly-constructed Account
    // carrying `code: Some(...)` again — the adapter's `seen_codes` must
    // suppress the second write. In the cache path `seen_codes` lives on
    // `FlushingCacheDb`, not `EvmAuthDB`, so this is the real dedup test.
    let info2 = AccountInfo {
        nonce: 2,
        balance: RU::ZERO,
        code_hash: ch,
        code: Some(bc),
    };
    let acc2 = make_account(info2, RHashMap::new(), true, false, false);
    let mut changes2: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes2.insert(addr, acc2);
    flushing.commit(changes2);
    flushing.drain_pending_to_authdb();
    let sets_after_second = flushing.authdb_sets();

    // Second commit: expect exactly one new AuthDB write (the basic row),
    // NOT two (which would include a redundant code row).
    assert_eq!(
        sets_after_second - sets_after_first,
        1,
        "second commit must write only the basic row; code path must dedup"
    );
}

#[test]
fn cache_warmup_from_snapshot_seeds_both_sinks() {
    // T1: the production entry point `warmup_from_snapshot` must seed BOTH
    // the AuthDB baseline (shared with the no-cache path) and the cache
    // (so exec_ms is backend-agnostic). Verify both halves independently.
    use authdb_evm_bench::key_codec::{account_key, code_key, slot_key};
    use authdb_evm_bench::types::{
        AccountInfo as OnDiskAccountInfo, AccountSnapshotOnDisk, CacheSnapshotOnDisk,
    };
    use revm::primitives::{Address as RA, U256 as RU};
    use revm::Database;

    let (mut flushing, authdb) = make_memkv_flushing_cache();
    let snap = CacheSnapshotOnDisk {
        block_number: 13000000,
        has_state_clear: true,
        accounts: vec![(
            [7u8; 20],
            AccountSnapshotOnDisk {
                info: Some(OnDiskAccountInfo {
                    balance: [1u8; 32],
                    nonce: 3,
                    code_hash: [0xAB; 32],
                }),
                storage: vec![([0u8; 32], [0x42u8; 32])],
            },
        )],
        codes: vec![([0xAB; 32], b"EVM".to_vec())],
    };

    let ag_before = flushing.authdb_gets();
    let as_before = flushing.authdb_sets();
    flushing.warmup_from_snapshot(&snap);
    assert_eq!(
        flushing.authdb_sets(),
        as_before,
        "warmup must not bump authdb_sets (counter is for EVM-driven writes)"
    );

    // (a) AuthDB sink has the prestate — read raw bytes, bypassing the cache.
    {
        let kv_locked = authdb.lock().unwrap();
        let acct_bytes = AuthDB::get(&*kv_locked, account_key(&[7u8; 20]).to_vec())
            .expect("account row must be present on AuthDB after warmup");
        assert_eq!(acct_bytes[0], 0x00, "tag NORMAL");
        let slot_bytes = AuthDB::get(&*kv_locked, slot_key(&[7u8; 20], &[0u8; 32]).to_vec())
            .expect("slot row must be present on AuthDB after warmup");
        assert_eq!(&slot_bytes[..], &[0x42u8; 32]);
        let code_bytes = AuthDB::get(&*kv_locked, code_key(&[0xAB; 32]).to_vec())
            .expect("code row must be present on AuthDB after warmup");
        assert_eq!(&code_bytes[..], b"EVM");
    }

    // (b) Cache has it — reads should hit the cache, not fall through.
    let acct = flushing.basic(RA::from([7u8; 20])).unwrap();
    assert!(acct.is_some(), "cache must surface the seeded account");
    let slot_val = flushing.storage(RA::from([7u8; 20]), RU::ZERO).unwrap();
    assert_eq!(slot_val.to_be_bytes::<32>(), [0x42u8; 32]);
    let code = flushing
        .code_by_hash(revm::primitives::B256::from([0xAB; 32]))
        .unwrap();
    assert_eq!(code.bytes().as_ref(), b"EVM");
    assert_eq!(
        flushing.authdb_gets(),
        ag_before,
        "seeded reads must not fall through to AuthDB"
    );
}

#[test]
fn cache_commit_drain_actually_persists_to_authdb() {
    // End-to-end: verify the pending queue → AuthDB flush pipeline actually
    // writes the committed bytes into the underlying AuthDB. Independent
    // check: we bypass the cache and read through the raw `Arc<dyn KeyValueDB>`
    // to confirm the on-disk bytes arrived.
    use authdb_evm_bench::key_codec::account_key;
    use revm::primitives::{
        AccountInfo, Address as RA, B256 as RB256, HashMap as RHashMap, U256 as RU,
    };
    use revm::DatabaseCommit;

    let (mut flushing, authdb) = make_memkv_flushing_cache();
    let addr = RA::from([0xAB; 20]);
    let info = AccountInfo {
        nonce: 42,
        balance: RU::from(1_000_000u64),
        code_hash: RB256::zero(),
        code: None,
    };
    let acc = make_account(info, RHashMap::new(), true, false, true);
    let mut changes: RHashMap<RA, revm::primitives::Account> = RHashMap::new();
    changes.insert(addr, acc);

    // Before drain: pending is queued but AuthDB is untouched.
    flushing.commit(changes);
    let key = account_key(&[0xAB; 20]).to_vec();
    {
        let kv_locked = authdb.lock().unwrap();
        assert!(
            AuthDB::get(&*kv_locked, key.clone()).is_none(),
            "AuthDB must be untouched before drain_pending_to_authdb"
        );
    }

    flushing.drain_pending_to_authdb();
    {
        let kv_locked = authdb.lock().unwrap();
        let bytes = AuthDB::get(&*kv_locked, key).expect("row must be present after drain");
        // Minimal shape check: the flat codec lays nonce LE at [1..9].
        assert_eq!(bytes[0], 0x00, "tag must be NORMAL");
        assert_eq!(u64::from_le_bytes(bytes[1..9].try_into().unwrap()), 42);
    }
}
