//! `FlushingCacheDb` — revm `CacheDB` wrapped with a pending-diff queue that
//! is explicitly drained to an `AuthDB` backend during the commit phase.
//!
//! Architectural intent (see plan): isolate backend-specific cost (HOT vs MPT)
//! into the `commit` step so that `exec_ms` becomes backend-agnostic.
//!
//! ```text
//! revm EVM
//!   ↓  Database + DatabaseCommit
//! FlushingCacheDb<A>
//!   ├── cache: revm::db::CacheDB<AuthDbRef<A>>   ← revm's HashMap cache
//!   ├── pending: Vec<(B160, Account)>             ← per-tx commit diff accumulator
//!   └── block_hashes: BlockMetaAuxIndex           ← side-dataset for BLOCKHASH
//!
//! (cache miss) AuthDbRef<A: AuthDB>                ← read-only AuthDB view
//!   ↓  impl DatabaseRef
//! A: AuthDB                                        ← HOT / MPT / ...
//! ```
//!
//! Invariants:
//!   * `pending` accumulates authoritative per-tx diffs from revm. Draining
//!     it uses `adapter::flush_account_to_authdb`, producing byte-identical
//!     on-disk writes to `EvmAuthDB::commit` (no-cache path).
//!   * Cache seed is **overwrite**: each block's prestate snapshot is the
//!     mainnet-authoritative state at block start, so we overwrite both the
//!     account info and any touched storage slots unconditionally. The
//!     earlier additive semantics caused cross-block drift when a
//!     self-destruct left ghost slots in AuthDB (design.md §Self-destruct
//!     limitation). Overwriting reseeds mainnet-correct state every block,
//!     closing that precision loss at negligible perf cost.

use crate::adapter::flush_account_to_authdb;
use crate::block_meta::BlockMetaAuxIndex;
use crate::key_codec::{
    account_key, code_key, decode_account, normalize_code_hash, slot_key, DecodedAccount,
};
use crate::types::{
    Address as OnDiskAddress, B256 as OnDiskB256, CacheSnapshotOnDisk, U256Bytes,
};
use crate::warmup::warmup_fill_in_authdb;
use authdb::AuthDB;
use revm::db::CacheDB;
use revm::primitives::{
    Account as RevmAccount, AccountInfo as RevmAccountInfo, Bytecode, HashMap as RevmHashMap,
    B160, B256 as RevmB256, KECCAK_EMPTY, U256 as RevmU256,
};
use revm::db::DatabaseRef;
use revm::{Database, DatabaseCommit};
use std::cell::Cell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Read-only `DatabaseRef` over a shared `AuthDB`. Used as the fall-through
/// backing for `CacheDB<AuthDbRef<A>>` — when revm hits a cache miss, the
/// CacheDB routes through this ref to consult the authoritative AuthDB.
///
/// Lives behind `Arc<Mutex<_>>` so the same handle can be shared between the
/// cache (for reads) and the explicit flush path (for `&mut` writes) without
/// a second copy of the backend. Single-threaded bench so contention is nil.
pub struct AuthDbRef<A: AuthDB> {
    inner: Arc<Mutex<A>>,
    /// Cache of the block-hash side-dataset, consulted on `block_hash` miss.
    block_hashes: Arc<BlockMetaAuxIndex>,
    /// Interior-mutable miss counter. `DatabaseRef::basic/storage/code_by_hash`
    /// take `&self`, so we need `Cell` (not `&mut`) to bump it. Consumed by
    /// `FlushingCacheDb` to derive AuthDB-level read counts separate from
    /// cache-level reads.
    authdb_gets: Cell<u64>,
    /// One-shot WARN flag for block_hash miss.
    block_hash_miss_warned: Cell<bool>,
}

impl<A: AuthDB> AuthDbRef<A> {
    pub fn new(inner: Arc<Mutex<A>>, block_hashes: Arc<BlockMetaAuxIndex>) -> Self {
        Self {
            inner,
            block_hashes,
            authdb_gets: Cell::new(0),
            block_hash_miss_warned: Cell::new(false),
        }
    }

    pub fn authdb_gets(&self) -> u64 {
        self.authdb_gets.get()
    }

    /// Expose the block-hash side-dataset for driver consumers that need
    /// `mainnet_gas_used` per block (currently only `run_block_tasks_with_cache`).
    pub fn block_hashes_ref(&self) -> &BlockMetaAuxIndex {
        &self.block_hashes
    }

    fn bump_get(&self) {
        self.authdb_gets.set(self.authdb_gets.get() + 1);
    }
}

impl<A: AuthDB> DatabaseRef for AuthDbRef<A> {
    type Error = core::convert::Infallible;

    fn basic(&self, addr: B160) -> Result<Option<RevmAccountInfo>, Self::Error> {
        self.bump_get();
        let addr_arr: OnDiskAddress = *addr.as_fixed_bytes();
        let key = account_key(&addr_arr).to_vec();
        let bytes = self.inner.lock().unwrap().get(key);
        match bytes {
            None => Ok(None),
            Some(b) => match decode_account(&b) {
                DecodedAccount::Tombstone => Ok(None),
                DecodedAccount::Normal {
                    nonce,
                    balance_be,
                    code_hash,
                } => {
                    let code_hash_norm =
                        normalize_code_hash(RevmB256::from_slice(&code_hash));
                    Ok(Some(RevmAccountInfo {
                        nonce,
                        balance: RevmU256::from_be_bytes(balance_be),
                        code_hash: code_hash_norm,
                        code: None,
                    }))
                }
            },
        }
    }

    fn storage(&self, addr: B160, slot: RevmU256) -> Result<RevmU256, Self::Error> {
        self.bump_get();
        let addr_arr: OnDiskAddress = *addr.as_fixed_bytes();
        let slot_be: U256Bytes = slot.to_be_bytes();
        let key = slot_key(&addr_arr, &slot_be).to_vec();
        match self.inner.lock().unwrap().get(key) {
            None => Ok(RevmU256::ZERO),
            Some(bytes) => {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&bytes);
                Ok(RevmU256::from_be_bytes(arr))
            }
        }
    }

    fn code_by_hash(&self, hash: RevmB256) -> Result<Bytecode, Self::Error> {
        self.bump_get();
        let h_arr: OnDiskB256 = *hash.as_fixed_bytes();
        let key = code_key(&h_arr).to_vec();
        match self.inner.lock().unwrap().get(key) {
            None => Ok(Bytecode::new()),
            Some(bytes) => Ok(Bytecode::new_raw(bytes.to_vec().into())),
        }
    }

    fn block_hash(&self, n: RevmU256) -> Result<RevmB256, Self::Error> {
        let n_u64: u64 = n.try_into().unwrap_or(u64::MAX);
        match self.block_hashes.get_hash(n_u64) {
            Some(h) => Ok(RevmB256::from_slice(h)),
            None => {
                if !self.block_hash_miss_warned.get() {
                    tracing::warn!(block_n = n_u64, "block_hash miss, returning zero");
                    self.block_hash_miss_warned.set(true);
                }
                Ok(RevmB256::zero())
            }
        }
    }
}

/// Cache layer wrapping revm's `CacheDB` with a pending-diff queue. All EVM
/// reads / commits hit `self.cache` (cache-only during execution); on commit,
/// `drain_pending_to_authdb` replays the accumulated diffs against the shared
/// `AuthDB` backend.
pub struct FlushingCacheDb<A: AuthDB> {
    pub cache: CacheDB<AuthDbRef<A>>,
    /// Authoritative per-tx commit stream from revm. Drained and cleared on
    /// `drain_pending_to_authdb`. We keep the raw `Account` values instead of
    /// scanning `cache.accounts` because the cache mixes read-loaded and
    /// committed entries, while `pending` is precisely what revm asked us to
    /// persist.
    pending: Vec<(B160, RevmAccount)>,
    /// Dedup contract-code writes across the entire run (mirrors
    /// `EvmAuthDB::seen_codes`).
    seen_codes: HashSet<OnDiskB256>,
    /// Total AuthDB-level writes emitted by the drain step.
    authdb_sets: u64,
    /// Shared handle to the AuthDB for the drain step. Same `Arc` as the one
    /// AuthDbRef holds for reads.
    authdb: Arc<Mutex<A>>,
}

impl<A: AuthDB> FlushingCacheDb<A> {
    pub fn new(authdb: Arc<Mutex<A>>, block_hashes: Arc<BlockMetaAuxIndex>) -> Self {
        let ext = AuthDbRef::new(Arc::clone(&authdb), block_hashes);
        Self {
            cache: CacheDB::new(ext),
            pending: Vec::new(),
            seen_codes: HashSet::new(),
            authdb_sets: 0,
            authdb,
        }
    }

    /// AuthDB-level read count, reflected from the underlying `AuthDbRef`.
    /// Reads that fell through the cache and consulted the authoritative
    /// backend.
    pub fn authdb_gets(&self) -> u64 {
        self.cache.db.authdb_gets()
    }

    pub fn authdb_sets(&self) -> u64 {
        self.authdb_sets
    }

    /// Shared handle to the AuthDB backend. The driver uses this to invoke
    /// `AuthDB::commit(block_n)` (HOT deferred-hash / MPT trie-root) right
    /// after `drain_pending_to_authdb`, and to sample
    /// `backend().io_stats(...)` before/after the commit window.
    pub fn authdb(&self) -> Arc<Mutex<A>> {
        Arc::clone(&self.authdb)
    }

    /// Borrowed access to the shared AuthDB handle — use this inside a block's
    /// body to avoid repeatedly cloning the `Arc`. Semantics are identical to
    /// `authdb()` (both return the same `Arc<Mutex<A>>`).
    pub fn authdb_ref(&self) -> &Arc<Mutex<A>> {
        &self.authdb
    }

    /// Flush the accumulated per-tx diffs to the AuthDB. Should be called
    /// once per block right before `AuthDB::commit(block_n)`.
    pub fn drain_pending_to_authdb(&mut self) {
        let mut authdb = self.authdb.lock().unwrap();
        let set_count = &mut self.authdb_sets;
        let seen = &mut self.seen_codes;
        let authdb_mut: &mut A = &mut authdb;
        for (addr, account) in self.pending.drain(..) {
            flush_account_to_authdb(
                addr,
                account,
                seen,
                || *set_count += 1,
                authdb_mut,
            );
        }
    }

    /// Seed **both** the AuthDB baseline and the cache from a block's
    /// prestate snapshot. The AuthDB sink reuses `warmup_fill_in_authdb` so
    /// both driver paths emit identical on-disk bytes and share `seen_codes`;
    /// the cache sink is a separate HashMap seeded to make `exec_ms`
    /// backend-agnostic. Both sinks apply "only-if-missing" so a stale
    /// prestate cannot clobber live state populated by a prior block's
    /// `commit`.
    pub fn warmup_from_snapshot(&mut self, snapshot: &CacheSnapshotOnDisk) {
        {
            let mut authdb = self.authdb.lock().unwrap();
            warmup_fill_in_authdb(&mut *authdb, &mut self.seen_codes, snapshot);
        }
        self.cache_seed_from_snapshot(snapshot);
    }

    /// Seed the cache from a block's prestate snapshot, overwriting any
    /// existing entries. Each block's snapshot is mainnet-authoritative for
    /// every account/slot revm will read in this block; re-seeding aligns
    /// cache state with mainnet by construction and closes the design.md
    /// §Self-destruct precision loss that manifested as cross-block gas
    /// drift at 10k-block scale.
    pub fn cache_seed_from_snapshot(&mut self, snapshot: &CacheSnapshotOnDisk) {
        // 1. Contracts — content-addressed; `or_insert_with` stays since
        //    re-hashing the same bytes would be redundant work, and code
        //    hashes cannot collide with different bytecode.
        for (hash, bytes) in &snapshot.codes {
            let rh = RevmB256::from_slice(hash);
            // Skip sentinel hashes CacheDB::new pre-populates.
            if rh == KECCAK_EMPTY || rh == RevmB256::zero() {
                continue;
            }
            self.cache
                .contracts
                .entry(rh)
                .or_insert_with(|| Bytecode::new_raw(bytes.clone().into()));
        }

        // 2. Accounts + slots — overwrite unconditionally.
        for (addr, acct) in &snapshot.accounts {
            let b160 = B160::from(*addr);
            if let Some(info) = &acct.info {
                let code_hash_norm =
                    normalize_code_hash(RevmB256::from_slice(&info.code_hash));
                let acc_info = RevmAccountInfo {
                    nonce: info.nonce,
                    balance: RevmU256::from_be_bytes(info.balance),
                    code_hash: code_hash_norm,
                    code: None,
                };
                // `insert_account_info` overwrites the account entry,
                // resetting AccountState to default (None). This preserves
                // fall-through for slots the prestate did not capture.
                self.cache.insert_account_info(b160, acc_info);
            }

            if let Some(db_acct) = self.cache.accounts.get_mut(&b160) {
                for (slot, val) in &acct.storage {
                    let rslot = RevmU256::from_be_bytes(*slot);
                    db_acct
                        .storage
                        .insert(rslot, RevmU256::from_be_bytes(*val));
                }
            }
        }
    }
}

impl<A: AuthDB> Database for FlushingCacheDb<A> {
    type Error = core::convert::Infallible;

    fn basic(&mut self, addr: B160) -> Result<Option<RevmAccountInfo>, Self::Error> {
        self.cache.basic(addr)
    }

    fn storage(&mut self, addr: B160, slot: RevmU256) -> Result<RevmU256, Self::Error> {
        self.cache.storage(addr, slot)
    }

    fn code_by_hash(&mut self, hash: RevmB256) -> Result<Bytecode, Self::Error> {
        self.cache.code_by_hash(hash)
    }

    fn block_hash(&mut self, n: RevmU256) -> Result<RevmB256, Self::Error> {
        self.cache.block_hash(n)
    }
}

impl<A: AuthDB> DatabaseCommit for FlushingCacheDb<A> {
    fn commit(&mut self, changes: RevmHashMap<B160, RevmAccount>) {
        // Record the authoritative diff for the next drain, then forward to
        // the cache so subsequent txs in this block see the write.
        for (addr, account) in &changes {
            self.pending.push((*addr, account.clone()));
        }
        self.cache.commit(changes);
    }
}
