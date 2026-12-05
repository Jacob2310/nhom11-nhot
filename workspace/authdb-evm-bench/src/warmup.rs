//! Per-block prestate fill-in.
//!
//! Before timed EVM execution of block N, we seed the AuthDB with every
//! account / slot / contract code that A's extractor captured as N's
//! prestate. Writes go **directly** against the underlying AuthDB, bypassing
//! the adapter's `get_count` / `set_count` counters and the shared
//! `flush_account_to_authdb` helper: primings are amortised across the run
//! and must not inflate the per-block read/write metrics. See
//! `.planning/design.md` §Warmup Fill-in for the rationale.

use crate::adapter::EvmAuthDB;
use crate::key_codec::{account_key, code_key, encode_account, slot_key};
use crate::types::{CacheSnapshotOnDisk, B256};
use authdb::AuthDB;
use std::collections::HashSet;

/// Seed the AuthDB with a block's prestate, using `seen_codes` to dedup
/// contract-code writes across the run. Each block's prestate snapshot is
/// mainnet-authoritative for every account/slot revm will read during that
/// block's execution, so account info and storage slots overwrite any
/// existing entries. The earlier "only-if-missing" semantics caused
/// cross-block drift under the documented v1 self-destruct precision loss
/// (design.md §EvmAuthDB Self-destruct): stale slots from destroyed
/// accounts lived on in AuthDB and poisoned later SLOAD/SSTORE gas
/// accounting. Overwriting closes that precision loss at negligible cost.
/// Shared between `EvmAuthDB` warmup (no-cache path) and
/// `FlushingCacheDb` warmup (cache path).
pub fn warmup_fill_in_authdb<A: AuthDB>(
    authdb: &mut A,
    seen_codes: &mut HashSet<B256>,
    snapshot: &CacheSnapshotOnDisk,
) {
    // 1. Contract code — `seen_codes` dedups across the entire run, so a
    //    code we've already written for an earlier block is skipped here.
    //    Bytecode is content-addressed, so re-writing the same hash is
    //    either redundant or a no-op.
    for (hash, bytes) in &snapshot.codes {
        let h: B256 = *hash;
        if seen_codes.insert(h) {
            authdb.set(code_key(&h).to_vec(), bytes.clone());
        }
    }

    // 2. Accounts + slots — overwrite with the snapshot's authoritative value.
    for (addr, acct) in &snapshot.accounts {
        let key = account_key(addr).to_vec();
        if let Some(info) = &acct.info {
            let enc = encode_account(info.nonce, &info.balance, &info.code_hash);
            authdb.set(key, enc.to_vec());
        }
        for (slot, val) in &acct.storage {
            let sk = slot_key(addr, slot).to_vec();
            authdb.set(sk, val.to_vec());
        }
    }
}

/// `EvmAuthDB` wrapper for the no-cache driver path. Delegates to
/// `warmup_fill_in_authdb` against the adapter's inner AuthDB + seen_codes.
pub fn warmup_fill_in<A: AuthDB>(
    evm_db: &mut EvmAuthDB<A>,
    snapshot: &CacheSnapshotOnDisk,
) {
    warmup_fill_in_authdb(&mut evm_db.inner, &mut evm_db.seen_codes, snapshot);
}

#[cfg(test)]
mod tests {
    // Real integration test lives in `tests/adapter_roundtrip.rs` (Task 14),
    // where a kvdb-memorydb-backed `Arc<dyn KeyValueDB>` exercises the full
    // seed-then-read path.
    #[test]
    fn placeholder() {}
}
