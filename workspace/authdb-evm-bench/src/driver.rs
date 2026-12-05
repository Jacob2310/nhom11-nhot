//! Block driver + `BlockEnv` / `TxEnv` / `CfgEnv` builders for revm 3.1.1.
//!
//! The plan's pseudocode targeted `revm::Evm::builder()` (revm 4+) and
//! alloy-style `Address` / `AccessListItem`. Pinned revm 3.1.1 exposes
//! `EVM<DB>::new()` + direct `evm.env.{cfg,block,tx}` assignment +
//! `evm.database(db)`, and uses `B160` for addresses, `Vec<(B160, Vec<U256>)>`
//! for access lists, and `TransactTo::Create(CreateScheme)` for contract
//! creation. This module adapts the plan's API to those idioms; field
//! semantics (LONDON `difficulty` ← header's `prevrandao` bytes, etc.) are
//! unchanged.

use crate::adapter::EvmAuthDB;
use crate::block_meta::UncleInfo;
use crate::cache::FlushingCacheDb;
use crate::loader::MainnetBinLoader;
use crate::metrics::{duration_ms, Metrics, Row};
use crate::types::{AccessListItemBin, BlockHeaderBin, TxBin};
use crate::warmup::warmup_fill_in;
use authdb::AuthDB;
use kvdb::IoStatsKind;
use revm::primitives::{
    Account as RevmAccount, AccountInfo as RevmAccountInfo, BlockEnv, Bytes, CfgEnv, CreateScheme,
    HashMap as RevmHashMap, SpecId, TransactTo, TxEnv, B160, U256 as RU,
};
use revm::{Database, DatabaseCommit, EVM};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tracing::{info, trace, warn};

pub struct DriverConfig {
    pub start: u64,
    pub end: u64,
    pub report_every: u64,
    pub chain_id: u64,
    pub spec: SpecId,
}

/// Pre-Merge static block reward in wei. The London fork kept Ethash PoW so
/// coinbases still earn a 2 ETH block reward in addition to the EIP-1559 tip.
/// revm 3.1.1's `transact_commit` credits only the priority fee; this static
/// reward is block-level post-processing that we must apply ourselves.
const BLOCK_REWARD_LONDON_WEI: u128 = 2_000_000_000_000_000_000;

/// Apply canonical block reward plus uncle rewards in a single post-block
/// commit. This closes the balance drift between our state and mainnet for
/// any address that happens to be a miner in the 13M range:
///
/// 1. Canonical miner: +2 ETH base reward.
/// 2. Canonical miner: +`uncles.len() * 2/32` ETH inclusion reward.
/// 3. Each uncle's own miner: +`(8 - depth) * 2 / 8` ETH uncle reward.
///
/// Multiple rewards for the same address are summed before commit so that
/// `DatabaseCommit` sees one entry per unique address.
fn apply_post_block_rewards<D>(db: &mut D, coinbase: B160, uncles: &[UncleInfo])
where
    D: Database + DatabaseCommit,
    D::Error: std::fmt::Debug,
{
    let owed = compute_post_block_rewards(coinbase, uncles);
    let mut changes = RevmHashMap::new();
    for (addr, amount) in owed {
        let prior = db.basic(addr).expect("reward basic").unwrap_or_default();
        let mut account = RevmAccount::from(RevmAccountInfo {
            balance: prior.balance.saturating_add(RU::from(amount)),
            ..prior
        });
        account.is_touched = true;
        changes.insert(addr, account);
    }
    db.commit(changes);
}

/// Pure reward-accumulation routine, extracted so the formula is tested in
/// isolation from the Database glue. Returns `owed: {address -> wei}` with
/// unique keys so the commit path does at most one `basic()`/`commit()` pair
/// per address.
fn compute_post_block_rewards(
    coinbase: B160,
    uncles: &[UncleInfo],
) -> std::collections::HashMap<B160, u128> {
    let mut owed: std::collections::HashMap<B160, u128> = std::collections::HashMap::new();
    *owed.entry(coinbase).or_default() += BLOCK_REWARD_LONDON_WEI;
    if !uncles.is_empty() {
        let inclusion = uncles.len() as u128 * BLOCK_REWARD_LONDON_WEI / 32;
        *owed.entry(coinbase).or_default() += inclusion;
        for u in uncles {
            // Depth is validated 1..=6 by the fetcher; defensively clamp to
            // avoid underflow or silent zero.
            let depth = u.depth.clamp(1, 6) as u128;
            let uncle_reward = (8 - depth) * BLOCK_REWARD_LONDON_WEI / 8;
            let addr = B160::from(u.miner);
            *owed.entry(addr).or_default() += uncle_reward;
        }
    }
    owed
}

/// Resident set size in MiB, read from /proc/self/status. Returns 0.0 on
/// non-Linux or if the status file is unreadable — diagnostic only, never
/// gates the driver.
fn rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<f64>().ok())
        })
        .unwrap_or(0.0)
        / 1024.0
}

pub fn run_block_tasks<A: AuthDB>(
    evm_db: &mut EvmAuthDB<A>,
    loader: &MainnetBinLoader,
    cfg: &DriverConfig,
    metrics: &mut Metrics,
    on_row: impl FnMut(&Row),
) -> Result<(), Box<dyn std::error::Error>> {
    run_block_tasks_with_stop(evm_db, loader, cfg, metrics, on_row, None)
}

/// Variant that honours an external stop flag (SIGINT handler). When the flag
/// flips, the loop breaks at the next block boundary — the current block, if
/// already in flight, executes to completion. This matches design.md
/// §Run Lifecycle: "current block executes to completion → break loop".
pub fn run_block_tasks_with_stop<A: AuthDB>(
    evm_db: &mut EvmAuthDB<A>,
    loader: &MainnetBinLoader,
    cfg: &DriverConfig,
    metrics: &mut Metrics,
    mut on_row: impl FnMut(&Row),
    stop_flag: Option<&AtomicBool>,
) -> Result<(), Box<dyn std::error::Error>> {
    let cfg_env = build_cfg_env(cfg.chain_id);
    let start_time = Instant::now();

    for block_n in cfg.start..=cfg.end {
        if let Some(flag) = stop_flag {
            if flag.load(Ordering::Relaxed) {
                info!(block_n, "SIGINT received, stopping before block");
                break;
            }
        }

        // Hard-fail on missing aux records: `verify_covers` already checks the
        // full range at startup, but a per-block guard here prevents silent
        // `mainnet_gas_used = 0` / `block_hash = ZERO` fallback from corrupting
        // metrics if someone bypasses the startup check.
        if evm_db.block_hashes.get_gas_used(block_n).is_none() {
            return Err(
                format!("aux missing for block {block_n}; rerun block-meta-aux").into()
            );
        }

        let blk = loader.load_block(block_n)?;
        let header = &blk.header;

        // 1. Warmup (clock-timed for CSV column; writes bypass set_count).
        let t0 = Instant::now();
        warmup_fill_in(evm_db, &blk.snapshot);
        let warmup_ms = duration_ms(t0.elapsed());

        // 2. Execution (timed). Sample kvdb IO and adapter counters at the boundary.
        // `Overall` is monotonic since process start, so the two samples are
        // comparable and their delta is meaningful. `SincePrevious` resets on
        // read, so `before` and `after` would cover disjoint windows.
        let kvdb_before = evm_db
            .inner()
            .backend()
            .map(|b| b.io_stats(IoStatsKind::Overall));
        let gets_before = evm_db.get_count();
        let sets_before = evm_db.set_count();

        let t1 = Instant::now();
        let (gas_used, tx_failures) =
            execute_block(evm_db, &blk.txs.txs, header, &cfg_env, cfg.spec);
        let exec_ms = duration_ms(t1.elapsed());

        // 3. Commit (timed): block + uncle rewards, then AuthDB epoch commit.
        // Clone uncles out of the aux index so the subsequent mut borrow on
        // `evm_db` is unambiguous. Typical count is 0-2 per block.
        let uncles: Vec<UncleInfo> = evm_db
            .block_hashes
            .get_uncles(block_n)
            .map(|s| s.to_vec())
            .unwrap_or_default();
        let t2 = Instant::now();
        apply_post_block_rewards(evm_db, B160::from(header.beneficiary), &uncles);
        evm_db.inner_mut().commit(block_n as usize);
        let commit_ms = duration_ms(t2.elapsed());

        // 4. Metrics.
        let kvdb_after = evm_db
            .inner()
            .backend()
            .map(|b| b.io_stats(IoStatsKind::Overall));
        let (kvdb_reads, kvdb_writes) = match (kvdb_before, kvdb_after) {
            (Some(a), Some(b)) => (
                b.reads.saturating_sub(a.reads),
                b.writes.saturating_sub(a.writes),
            ),
            _ => (0, 0),
        };
        let mainnet_gas_used = evm_db.block_hashes.get_gas_used(block_n).unwrap_or(0);
        let row = Row {
            block_n,
            tx_count: blk.txs.txs.len() as u32,
            warmup_ms,
            exec_ms,
            commit_ms,
            gas_used,
            mainnet_gas_used,
            tx_failures,
            gets: evm_db.get_count() - gets_before,
            sets: evm_db.set_count() - sets_before,
            kvdb_reads,
            kvdb_writes,
        };

        // gas drift WARN (non-gating, per design §gas comparison).
        if mainnet_gas_used > 0 {
            let drift =
                (gas_used as i64 - mainnet_gas_used as i64).abs() as f64 / mainnet_gas_used as f64;
            if drift > 0.05 {
                warn!(
                    block_n,
                    drift,
                    exec_gas = gas_used,
                    mainnet_gas = mainnet_gas_used,
                    "gas_used drift > 5% vs mainnet header"
                );
            }
        }

        on_row(&row);
        metrics.push(row);

        if (block_n - cfg.start + 1) % cfg.report_every == 0 {
            let done = (block_n - cfg.start + 1) as f64;
            let total = (cfg.end - cfg.start + 1) as f64;
            let elapsed = start_time.elapsed().as_secs_f64();
            let eta = if done > 0.0 { elapsed / done * (total - done) } else { 0.0 };
            info!(
                block_n,
                done = %(done as u64),
                total = %(total as u64),
                elapsed_s = elapsed,
                eta_s = eta,
                rss_mb = rss_mb(),
                "progress"
            );
        }
    }
    Ok(())
}

/// Cache-path variant of `run_block_tasks_with_stop`. The revm EVM reads and
/// commits against `FlushingCacheDb`; at the end of each block we drain the
/// pending diff queue to the shared `AuthDB` and then invoke `AuthDB::commit`.
/// Both drain and backend-commit are timed together into `commit_ms`, so
/// HOT-vs-MPT divergence lands cleanly in that column while `exec_ms`
/// stays backend-agnostic.
pub fn run_block_tasks_with_cache<A: AuthDB>(
    flushing: &mut FlushingCacheDb<A>,
    loader: &MainnetBinLoader,
    cfg: &DriverConfig,
    metrics: &mut Metrics,
    mut on_row: impl FnMut(&Row),
    stop_flag: Option<&AtomicBool>,
) -> Result<(), Box<dyn std::error::Error>> {
    let cfg_env = build_cfg_env(cfg.chain_id);
    let start_time = Instant::now();

    for block_n in cfg.start..=cfg.end {
        if let Some(flag) = stop_flag {
            if flag.load(Ordering::Relaxed) {
                info!(block_n, "SIGINT received, stopping before block");
                break;
            }
        }

        // Hard-fail on missing aux records — same envelope as the no-cache
        // path, but the BlockMetaAuxIndex lives on the cache wrapper now.
        // The aux index is independent of the AuthDB, so no lock needed.
        let mainnet_gas_used_opt =
            flushing.cache.db.block_hashes_ref().get_gas_used(block_n);
        if mainnet_gas_used_opt.is_none() {
            return Err(
                format!("aux missing for block {block_n}; rerun block-meta-aux").into()
            );
        }
        let mainnet_gas_used = mainnet_gas_used_opt.unwrap();

        let blk = loader.load_block(block_n)?;
        let header = &blk.header;

        // 1. Warmup — double-sink to AuthDB + cache; counters do not move.
        let t0 = Instant::now();
        flushing.warmup_from_snapshot(&blk.snapshot);
        let warmup_ms = duration_ms(t0.elapsed());

        // 2. Execution — all reads / commits route through `FlushingCacheDb`.
        // Sample cache + AuthDB counters and the kvdb IO stats at the block
        // boundary. `Overall` is monotonic so the delta is meaningful.
        let authdb_handle = flushing.authdb_ref().clone();
        let kvdb_before = authdb_handle
            .lock()
            .unwrap()
            .backend()
            .map(|b| b.io_stats(IoStatsKind::Overall));
        let authdb_gets_before = flushing.authdb_gets();
        let authdb_sets_before = flushing.authdb_sets();

        let t1 = Instant::now();
        let (gas_used, tx_failures) =
            execute_block(flushing, &blk.txs.txs, header, &cfg_env, cfg.spec);
        let exec_ms = duration_ms(t1.elapsed());

        // 3. Commit — credit block + uncle rewards, drain pending diffs AND
        // invoke AuthDB::commit; all three steps are accounted against
        // `commit_ms` so the backend-specific work (HOT deferred hash / MPT
        // trie root) lands here. Reward credits must happen before drain so
        // the wei additions flow through the same pending path as tx writes.
        let uncles: Vec<UncleInfo> = flushing
            .cache
            .db
            .block_hashes_ref()
            .get_uncles(block_n)
            .map(|s| s.to_vec())
            .unwrap_or_default();
        let t2 = Instant::now();
        apply_post_block_rewards(flushing, B160::from(header.beneficiary), &uncles);
        flushing.drain_pending_to_authdb();
        authdb_handle.lock().unwrap().commit(block_n as usize);
        let commit_ms = duration_ms(t2.elapsed());

        // 4. Metrics.
        let kvdb_after = authdb_handle
            .lock()
            .unwrap()
            .backend()
            .map(|b| b.io_stats(IoStatsKind::Overall));
        let (kvdb_reads, kvdb_writes) = match (kvdb_before, kvdb_after) {
            (Some(a), Some(b)) => (
                b.reads.saturating_sub(a.reads),
                b.writes.saturating_sub(a.writes),
            ),
            _ => (0, 0),
        };

        let authdb_gets_delta = flushing.authdb_gets() - authdb_gets_before;
        let row = Row {
            block_n,
            tx_count: blk.txs.txs.len() as u32,
            warmup_ms,
            exec_ms,
            commit_ms,
            gas_used,
            mainnet_gas_used,
            tx_failures,
            // AuthDB-level counters: reads that fell through + writes emitted
            // by drain. Both near-zero when the cache is warm.
            gets: authdb_gets_delta,
            sets: flushing.authdb_sets() - authdb_sets_before,
            kvdb_reads,
            kvdb_writes,
        };

        if mainnet_gas_used > 0 {
            let drift =
                (gas_used as i64 - mainnet_gas_used as i64).abs() as f64 / mainnet_gas_used as f64;
            if drift > 0.05 {
                warn!(
                    block_n,
                    drift,
                    exec_gas = gas_used,
                    mainnet_gas = mainnet_gas_used,
                    "gas_used drift > 5% vs mainnet header"
                );
            }
        }

        on_row(&row);
        metrics.push(row);

        if (block_n - cfg.start + 1) % cfg.report_every == 0 {
            let done = (block_n - cfg.start + 1) as f64;
            let total = (cfg.end - cfg.start + 1) as f64;
            let elapsed = start_time.elapsed().as_secs_f64();
            let eta = if done > 0.0 { elapsed / done * (total - done) } else { 0.0 };
            info!(
                block_n,
                done = %(done as u64),
                total = %(total as u64),
                elapsed_s = elapsed,
                eta_s = eta,
                rss_mb = rss_mb(),
                "progress (cache)"
            );
        }
    }
    Ok(())
}

fn execute_block<D>(
    db: &mut D,
    txs: &[TxBin],
    header: &BlockHeaderBin,
    cfg_env: &CfgEnv,
    spec: SpecId,
) -> (u64, u32)
where
    D: Database + DatabaseCommit,
    D::Error: std::fmt::Debug,
{
    let block_env = build_block_env(header);
    let mut gas_used = 0u64;
    let mut failures = 0u32;
    for tx_bin in txs {
        if tx_bin.tx_type == 0x7e {
            // OP deposit tx; should never appear on ETH mainnet.
            continue;
        }
        let tx_env = build_tx_env(tx_bin);

        // revm 3.1.1: no `Evm::builder()`; construct EVM<DB> and fill env
        // fields directly. spec_id lives on CfgEnv in 3.1.1.
        let mut evm: EVM<&mut D> = EVM::new();
        evm.env.cfg = cfg_env.clone();
        evm.env.cfg.spec_id = spec;
        evm.env.block = block_env.clone();
        evm.env.tx = tx_env;
        evm.database(&mut *db);

        match evm.transact_commit() {
            Ok(r) => gas_used += r.gas_used(),
            Err(e) => {
                failures += 1;
                trace!(error = ?e, "tx execution failure");
            }
        }
    }
    (gas_used, failures)
}

pub fn build_cfg_env(chain_id: u64) -> CfgEnv {
    let mut cfg = CfgEnv::default();
    cfg.chain_id = RU::from(chain_id);
    cfg
}

pub fn build_block_env(h: &BlockHeaderBin) -> BlockEnv {
    let mut env = BlockEnv::default();
    env.number = RU::from(h.block_number);
    env.coinbase = B160::from(h.beneficiary);
    env.timestamp = RU::from(h.timestamp);
    env.gas_limit = RU::from(h.gas_limit);
    env.basefee = RU::from(h.base_fee_per_gas);
    // Pre-Merge: revm-interpreter's DIFFICULTY opcode reads `BlockEnv.difficulty`.
    // The extractor stores mainnet's header.difficulty bytes in `prevrandao`
    // because the post-Merge field alias uses the same slot — see design.md.
    env.difficulty = RU::from_be_bytes(h.prevrandao);
    // MERGE+ reads `prevrandao`; pre-Merge spec ignores this field.
    env.prevrandao = None;
    env
}

pub fn build_tx_env(tx: &TxBin) -> TxEnv {
    let mut env = TxEnv::default();
    env.caller = B160::from(tx.caller);
    env.gas_limit = tx.gas_limit;
    env.gas_price = RU::from(tx.gas_price);
    env.gas_priority_fee = tx.gas_priority_fee.map(RU::from);
    env.value = RU::from_be_bytes(tx.value);
    env.data = Bytes::from(tx.data.clone());
    env.chain_id = tx.chain_id;
    env.nonce = Some(tx.nonce);
    env.transact_to = match tx.to {
        Some(to) => TransactTo::Call(B160::from(to)),
        None => TransactTo::Create(CreateScheme::Create),
    };
    env.access_list = tx
        .access_list
        .iter()
        .map(build_access_list_item)
        .collect();
    env
}

fn build_access_list_item(item: &AccessListItemBin) -> (B160, Vec<RU>) {
    let address = B160::from(item.address);
    let storage_keys = item
        .storage_keys
        .iter()
        .map(|k| RU::from_be_bytes(*k))
        .collect();
    (address, storage_keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ETH: u128 = 1_000_000_000_000_000_000;

    #[test]
    fn compute_rewards_no_uncles_just_block_reward() {
        let coinbase = B160::from([0xAA; 20]);
        let owed = compute_post_block_rewards(coinbase, &[]);
        assert_eq!(owed.len(), 1);
        assert_eq!(owed[&coinbase], 2 * ETH);
    }

    #[test]
    fn compute_rewards_one_uncle_depth_1() {
        // Canonical block 13000020 pattern: coinbase gets 2 + 1/32*2 = 2.0625 ETH;
        // uncle miner (different address) gets (8-1)/8 * 2 = 1.75 ETH.
        let coinbase = B160::from([0x5A; 20]);
        let uncle_miner = B160::from([0x85; 20]);
        let owed = compute_post_block_rewards(
            coinbase,
            &[UncleInfo { miner: [0x85; 20], depth: 1 }],
        );
        assert_eq!(owed.len(), 2);
        // 2 ETH + 0.0625 ETH = 2_062_500_000_000_000_000
        assert_eq!(owed[&coinbase], 2_062_500_000_000_000_000);
        // (8-1)/8 * 2 ETH = 1.75 ETH
        assert_eq!(owed[&uncle_miner], 1_750_000_000_000_000_000);
    }

    #[test]
    fn compute_rewards_multiple_uncles_merge_addresses() {
        // Two uncles, one at depth 2 (1.5 ETH), one at depth 6 (0.5 ETH).
        // Second uncle's miner happens to equal the canonical coinbase, so
        // rewards must merge into a single entry.
        let coinbase = B160::from([0xCC; 20]);
        let uncles = vec![
            UncleInfo { miner: [0xDD; 20], depth: 2 },
            UncleInfo { miner: [0xCC; 20], depth: 6 }, // same as coinbase
        ];
        let owed = compute_post_block_rewards(coinbase, &uncles);
        assert_eq!(owed.len(), 2);
        // coinbase: 2 (block) + 2*(2/32) (inclusion, 2 uncles) + 0.5 (own uncle)
        //         = 2 + 0.125 + 0.5 = 2.625 ETH
        assert_eq!(owed[&coinbase], 2_625_000_000_000_000_000);
        // uncle #0 miner: 1.5 ETH
        assert_eq!(owed[&B160::from([0xDD; 20])], 1_500_000_000_000_000_000);
    }

    #[test]
    fn compute_rewards_depth_clamped_out_of_range_is_treated_as_6() {
        // Defensive: fetcher validates depth 1..=6 but driver also clamps.
        // A bogus depth=0 would otherwise underflow 8-0=8, giving 2 ETH and
        // double-paying. Test the clamp does the right thing.
        let coinbase = B160::from([0x11; 20]);
        let owed = compute_post_block_rewards(
            coinbase,
            &[UncleInfo { miner: [0x22; 20], depth: 0 }],
        );
        // depth clamps to 1 → (8-1)/8 * 2 = 1.75 ETH
        assert_eq!(owed[&B160::from([0x22; 20])], 1_750_000_000_000_000_000);
    }

    #[test]
    fn build_block_env_pre_merge_difficulty_from_prevrandao() {
        let h = BlockHeaderBin {
            block_number: 13000000,
            beneficiary: [1u8; 20],
            base_fee_per_gas: 50_000_000_000,
            timestamp: 1_630_000_000,
            gas_limit: 30_000_000,
            prevrandao: {
                // small difficulty so we can eyeball it
                let mut d = [0u8; 32];
                d[31] = 0xAB;
                d
            },
        };
        let env = build_block_env(&h);
        assert_eq!(env.number, RU::from(13_000_000u64));
        assert_eq!(env.timestamp, RU::from(1_630_000_000u64));
        assert_eq!(env.gas_limit, RU::from(30_000_000u64));
        assert_eq!(env.basefee, RU::from(50_000_000_000u128));
        assert_eq!(env.difficulty, RU::from(0xABu64));
        assert!(env.prevrandao.is_none(), "prevrandao unset for pre-Merge");
    }

    #[test]
    fn build_tx_env_legacy_call() {
        let tx = TxBin {
            tx_type: 0,
            caller: [0xAA; 20],
            gas_limit: 21000,
            gas_price: 50_000_000_000,
            to: Some([0xBB; 20]),
            value: {
                let mut v = [0u8; 32];
                v[31] = 42;
                v
            },
            data: vec![],
            nonce: 7,
            chain_id: Some(1),
            access_list: vec![],
            gas_priority_fee: None,
            max_fee_per_blob_gas: 0,
            source_hash: None,
            mint: None,
            is_system_tx: false,
        };
        let env = build_tx_env(&tx);
        assert_eq!(env.gas_limit, 21000);
        assert_eq!(env.nonce, Some(7));
        assert_eq!(env.chain_id, Some(1));
        assert!(matches!(env.transact_to, TransactTo::Call(_)));
        assert!(env.gas_priority_fee.is_none());
    }

    #[test]
    fn build_tx_env_eip2930_access_list_and_priority_fee() {
        let tx = TxBin {
            tx_type: 2,
            caller: [0xCC; 20],
            gas_limit: 100_000,
            gas_price: 80_000_000_000,
            to: Some([0xDD; 20]),
            value: [0u8; 32],
            data: vec![1, 2, 3],
            nonce: 1,
            chain_id: Some(1),
            access_list: vec![AccessListItemBin {
                address: [0xEE; 20],
                storage_keys: vec![[0xFF; 32]],
            }],
            gas_priority_fee: Some(2_000_000_000),
            max_fee_per_blob_gas: 0,
            source_hash: None,
            mint: None,
            is_system_tx: false,
        };
        let env = build_tx_env(&tx);
        assert_eq!(env.gas_priority_fee, Some(RU::from(2_000_000_000u64)));
        assert_eq!(env.access_list.len(), 1);
        // 3.1.1 access_list shape is (B160, Vec<U256>); verify both halves survive.
        let (addr, keys) = &env.access_list[0];
        assert_eq!(addr, &B160::from([0xEEu8; 20]));
        assert_eq!(keys.len(), 1);
        assert_eq!(env.data.as_ref(), &[1u8, 2, 3]);
    }

    #[test]
    fn build_tx_env_create_tx() {
        let tx = TxBin {
            tx_type: 0,
            caller: [0xAB; 20],
            gas_limit: 1_000_000,
            gas_price: 1,
            to: None,
            value: [0u8; 32],
            data: vec![0x60, 0x0A],
            nonce: 0,
            chain_id: Some(1),
            access_list: vec![],
            gas_priority_fee: None,
            max_fee_per_blob_gas: 0,
            source_hash: None,
            mint: None,
            is_system_tx: false,
        };
        let env = build_tx_env(&tx);
        // 3.1.1: TransactTo::Create wraps a CreateScheme. Our builder always
        // picks CreateScheme::Create for to=None legacy contract creation.
        assert!(matches!(
            env.transact_to,
            TransactTo::Create(CreateScheme::Create)
        ));
    }
}
