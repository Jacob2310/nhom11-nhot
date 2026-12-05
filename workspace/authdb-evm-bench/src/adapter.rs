//! `EvmAuthDB` — revm `Database` + `DatabaseCommit` adapter over an AuthDB backend.
//!
//! Translates between revm 3.1.1's state model (`B160` address, `AccountInfo`,
//! `Account`, `StorageSlot`) and our flat 32-byte-key / 73-byte-account wire
//! format (see `key_codec.rs`). Tracks `get_count` / `set_count` for read/write
//! amplification metrics and deduplicates contract-code writes via
//! `seen_codes`. Block-hash lookups consult the on-disk
//! `BlockMetaAuxIndex` (sampled from Alchemy by Task 13); a miss returns
//! zero and logs once at WARN.
//!
//! Real integration tests live in `tests/adapter_roundtrip.rs` (Task 14).

use crate::block_meta::BlockMetaAuxIndex;
use crate::key_codec::{
    account_key, code_key, decode_account, encode_account, normalize_code_hash, slot_key,
    tombstone_bytes, DecodedAccount,
};
use crate::types::{Address as OnDiskAddress, B256 as OnDiskB256, U256Bytes};
use authdb::AuthDB;
use std::collections::HashSet;

// revm 3.1.1 imports. `Address` in 3.1.1 is a type alias for `B160` — use
// `B160` directly so our signatures match the `Database` trait verbatim.
use revm::primitives::{
    Account as RevmAccount, AccountInfo as RevmAccountInfo, Bytecode, HashMap as RevmHashMap,
    B160, B256 as RevmB256, U256 as RevmU256,
};
use revm::{Database, DatabaseCommit};

pub struct EvmAuthDB<A: AuthDB> {
    pub inner: A,
    pub block_hashes: BlockMetaAuxIndex,
    pub seen_codes: HashSet<OnDiskB256>,
    pub get_count: u64,
    pub set_count: u64,
    pub block_hash_miss_warned: bool,
}

impl<A: AuthDB> EvmAuthDB<A> {
    pub fn new(inner: A, block_hashes: BlockMetaAuxIndex) -> Self {
        Self {
            inner,
            block_hashes,
            seen_codes: HashSet::new(),
            get_count: 0,
            set_count: 0,
            block_hash_miss_warned: false,
        }
    }

    pub fn get_count(&self) -> u64 {
        self.get_count
    }

    pub fn set_count(&self) -> u64 {
        self.set_count
    }

    pub fn inner(&self) -> &A {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut A {
        &mut self.inner
    }

    /// Consume the adapter, returning the underlying AuthDB. Used by the
    /// bench binary to unwrap the no-cache path's owned AuthDB before
    /// re-wrapping it for the final summary.
    pub fn into_inner(self) -> A {
        self.inner
    }
}

/// Translate a single revm `Account` diff into `(key, value)` writes against an
/// `AuthDB`. Shared between `EvmAuthDB::commit` (no-cache path) and
/// `FlushingCacheDb::drain_pending_to_authdb` (cache path) so both paths
/// produce identical on-disk bytes. `seen_codes` dedups contract code across
/// the whole run; `inc_set_counter` receives one call per successful AuthDB
/// `.set(...)`.
pub(crate) fn flush_account_to_authdb<A: AuthDB + ?Sized>(
    addr: B160,
    mut account: RevmAccount,
    seen_codes: &mut HashSet<OnDiskB256>,
    mut inc_set_counter: impl FnMut(),
    authdb: &mut A,
) {
    let addr_arr: OnDiskAddress = *addr.as_fixed_bytes();
    let ack = account_key(&addr_arr);

    // 1. Account basic record.
    //
    // revm 3.1.1 exposes Account flags as struct fields, not the
    // `is_selfdestructed()` / `is_created()` methods that appeared in
    // 1.3.0+: `is_destroyed` marks SELFDESTRUCT, `is_touched` marks
    // any write (including CREATE), and `storage_cleared` is set on
    // newly-created accounts. See Task 0 findings for the full API
    // divergence note.
    if account.is_destroyed {
        inc_set_counter();
        authdb.set(ack.to_vec(), tombstone_bytes().to_vec());
    } else if account.is_touched || account.storage_cleared {
        let nonce = account.info.nonce;
        let balance_be: U256Bytes = account.info.balance.to_be_bytes();
        let ch: OnDiskB256 = *account.info.code_hash.as_fixed_bytes();
        let enc = encode_account(nonce, &balance_be, &ch);
        inc_set_counter();
        authdb.set(ack.to_vec(), enc.to_vec());
    }

    // 2. Storage diffs (write only slots whose present != original).
    for (slot, sslot) in account.storage.iter() {
        if sslot.present_value != sslot.original_value {
            let slot_be: U256Bytes = slot.to_be_bytes();
            let sk = slot_key(&addr_arr, &slot_be);
            let v: U256Bytes = sslot.present_value.to_be_bytes();
            inc_set_counter();
            authdb.set(sk.to_vec(), v.to_vec());
        }
    }

    // 3. Contract code — content-addressed, written once per hash.
    if let Some(code) = account.info.code.take() {
        let ch: OnDiskB256 = *account.info.code_hash.as_fixed_bytes();
        if seen_codes.insert(ch) {
            inc_set_counter();
            authdb.set(code_key(&ch).to_vec(), code.bytes().to_vec());
        }
    }
}

impl<A: AuthDB> Database for EvmAuthDB<A> {
    type Error = core::convert::Infallible;

    fn basic(&mut self, addr: B160) -> Result<Option<RevmAccountInfo>, Self::Error> {
        self.get_count += 1;
        let addr_arr: OnDiskAddress = *addr.as_fixed_bytes();
        let key = account_key(&addr_arr).to_vec();
        match self.inner.get(key) {
            None => Ok(None),
            Some(bytes) => match decode_account(&bytes) {
                DecodedAccount::Tombstone => Ok(None),
                DecodedAccount::Normal {
                    nonce,
                    balance_be,
                    code_hash,
                } => {
                    let code_hash_norm =
                        normalize_code_hash(RevmB256::from_slice(&code_hash));
                    let info = RevmAccountInfo {
                        nonce,
                        balance: RevmU256::from_be_bytes(balance_be),
                        code_hash: code_hash_norm,
                        // revm will invoke `code_by_hash` on demand.
                        code: None,
                    };
                    Ok(Some(info))
                }
            },
        }
    }

    fn storage(&mut self, addr: B160, slot: RevmU256) -> Result<RevmU256, Self::Error> {
        self.get_count += 1;
        let addr_arr: OnDiskAddress = *addr.as_fixed_bytes();
        let slot_be: U256Bytes = slot.to_be_bytes();
        let key = slot_key(&addr_arr, &slot_be).to_vec();
        match self.inner.get(key) {
            None => Ok(RevmU256::ZERO),
            Some(bytes) => {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&bytes);
                Ok(RevmU256::from_be_bytes(arr))
            }
        }
    }

    fn code_by_hash(&mut self, hash: RevmB256) -> Result<Bytecode, Self::Error> {
        self.get_count += 1;
        let h_arr: OnDiskB256 = *hash.as_fixed_bytes();
        let key = code_key(&h_arr).to_vec();
        match self.inner.get(key) {
            None => Ok(Bytecode::new()),
            Some(bytes) => Ok(Bytecode::new_raw(bytes.to_vec().into())),
        }
    }

    fn block_hash(&mut self, n: RevmU256) -> Result<RevmB256, Self::Error> {
        // revm 3.1.1's `block_hash` passes `U256`. Mainnet block heights fit
        // in u64 comfortably; anything wider is a pathological test input.
        let n_u64: u64 = n.try_into().unwrap_or(u64::MAX);
        match self.block_hashes.get_hash(n_u64) {
            Some(h) => Ok(RevmB256::from_slice(h)),
            None => {
                if !self.block_hash_miss_warned {
                    tracing::warn!(block_n = n_u64, "block_hash miss, returning zero");
                    self.block_hash_miss_warned = true;
                }
                Ok(RevmB256::zero())
            }
        }
    }
}

impl<A: AuthDB> DatabaseCommit for EvmAuthDB<A> {
    fn commit(&mut self, changes: RevmHashMap<B160, RevmAccount>) {
        // Defer the per-write counter bump and AuthDB write to the shared
        // helper; it produces identical on-disk bytes to the cache-path drain
        // in `FlushingCacheDb::drain_pending_to_authdb`.
        let set_count = &mut self.set_count;
        let seen = &mut self.seen_codes;
        let inner = &mut self.inner;
        for (addr, account) in changes {
            flush_account_to_authdb(
                addr,
                account,
                seen,
                || *set_count += 1,
                inner,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    // Integration test lives in `tests/adapter_roundtrip.rs` (Task 14) where
    // a real `Arc<dyn KeyValueDB>` + `AuthDB` memorydb-backed roundtrip is
    // exercised.
    #[test]
    fn placeholder() {}
}
