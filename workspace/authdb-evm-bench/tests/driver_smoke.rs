//! Smoke test: drive 3 non-contiguous mainnet blocks through the full pipeline
//! (MainnetBinLoader → warmup → revm execute → commit → metrics) for HOT and
//! MPT backends. Both tests are `#[ignore]` because they need the real
//! mainnet-exporter dataset at `AUTHDB_BENCH_DIR` (default
//! `/home/ubuntu/sipeng/bench_mainnet_13m_data`).
//!
//! **`block_meta_aux.bin` fallback.** The real block-meta-aux file is generated
//! by the `block-meta-aux` binary (Task 13) and may not exist when this smoke
//! test runs in isolation. When missing, we synthesize a minimal in-TempDir
//! `block_meta_aux.bin` that covers only the 3 test blocks with zero hashes
//! and zero `gas_used`. This is sufficient because:
//!   * The adapter's `block_hash` returns zero on miss with a one-shot WARN —
//!     BLOCKHASH-opcode misses are tolerated by design (§Adapter).
//!   * The driver's `mainnet_gas_used` drift warning is gated on
//!     `mainnet_gas_used > 0`, so zero entries disable drift noise.
//! The smoke assertions concern `exec_ms`, `commit_ms`, `tx_count`, and
//! `gas_used`/`tx_failures` symmetry — all independent of aux fidelity.

use authdb_evm_bench::{
    adapter::EvmAuthDB,
    block_meta::{BlockMetaAux, BlockMetaAuxIndex},
    cache::FlushingCacheDb,
    driver::{run_block_tasks, run_block_tasks_with_cache, DriverConfig},
    loader::MainnetBinLoader,
    manifest,
    metrics::Metrics,
};
use authdb::AuthDB;
use revm::primitives::SpecId;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use structopt::StructOpt;
use tempdir::TempDir;

fn bench_dir_from_env() -> Option<PathBuf> {
    let raw = std::env::var("AUTHDB_BENCH_DIR")
        .unwrap_or_else(|_| "/home/ubuntu/sipeng/bench_mainnet_13m_data".into());
    let p = PathBuf::from(raw);
    if p.join("manifest.json").exists() {
        Some(p)
    } else {
        None
    }
}

/// Load the real `block_meta_aux.bin` when present; otherwise synthesize a
/// minimal one into `fallback_dir` covering only `blocks` with zero hashes
/// and zero `gas_used`. Returns the loaded index.
fn load_or_synth_bma(bench_dir: &Path, fallback_dir: &Path, blocks: &[u64]) -> BlockMetaAuxIndex {
    let real = bench_dir.join("block_meta_aux.bin");
    if real.exists() {
        return BlockMetaAuxIndex::load(&real).expect("load real block_meta_aux.bin");
    }
    eprintln!(
        "note: {} missing — synthesizing zero-hash aux file for smoke test",
        real.display()
    );
    let synth_path = fallback_dir.join("block_meta_aux.bin");
    let entries: Vec<(u64, BlockMetaAux)> = blocks
        .iter()
        .map(|&n| {
            (
                n,
                BlockMetaAux {
                    hash: [0u8; 32],
                    gas_used: 0,
                    uncles: Vec::new(),
                },
            )
        })
        .collect();
    std::fs::write(
        &synth_path,
        authdb_evm_bench::block_meta::serialize_file(&entries).unwrap(),
    )
        .expect("write synth aux");
    BlockMetaAuxIndex::load(&synth_path).expect("load synth aux")
}

fn build_asb_options_for_smoke(backend: &str, db_dir: &Path) -> asb_options::Options {
    use asb_options::{AuthAlgo, Backend, HashAlgo, Options};
    let mut opts: Options = Options::from_iter(&["smoke", "-a", "hot"]);
    opts.algorithm = match backend {
        "HOT" => AuthAlgo::HOT,
        "MPT" => AuthAlgo::MPT,
        other => panic!("unknown backend {other}"),
    };
    opts.hash_algo = HashAlgo::Blake3;
    opts.db_dir = db_dir.display().to_string();
    opts.backend = Backend::RocksDB;
    opts.immediate = false;
    opts.no_warmup = true;
    opts
}

fn run_one(backend: &str, bench_dir: &Path, blocks: &[u64]) -> Metrics {
    let _ = tracing_subscriber::fmt::try_init();

    let m = manifest::load(bench_dir).expect("manifest.json load");
    let rocks_tmp = TempDir::new("smoke-rocks").unwrap();
    let aux_tmp = TempDir::new("smoke-aux").unwrap();
    let db_dir = rocks_tmp.path().to_path_buf();

    let bma = load_or_synth_bma(bench_dir, aux_tmp.path(), blocks);
    let opts = build_asb_options_for_smoke(backend, &db_dir);
    let (backend_kv, rocksdb_db) = asb_backend::backend_with_rocksdb(&opts);
    let (authdb, _reporter) = asb_authdb::new(backend_kv, rocksdb_db, &opts);

    let mut evm_db: EvmAuthDB<Box<dyn AuthDB>> = EvmAuthDB::new(authdb, bma);
    let loader = MainnetBinLoader::new(bench_dir);

    let mut metrics = Metrics::new();
    for &block_n in blocks {
        let cfg = DriverConfig {
            start: block_n,
            end: block_n,
            report_every: 1,
            chain_id: m.chain_id,
            spec: SpecId::LONDON,
        };
        run_block_tasks(&mut evm_db, &loader, &cfg, &mut metrics, |_r| {})
            .expect("run_block_tasks");
    }

    drop(evm_db);
    drop(rocks_tmp);
    drop(aux_tmp);

    metrics
}

fn run_one_cache(backend: &str, bench_dir: &Path, blocks: &[u64]) -> Metrics {
    run_one_cache_with(backend, bench_dir, blocks, |_flushing| {})
}

/// Same as `run_one_cache` but lets the caller inspect the `FlushingCacheDb`
/// (which holds the AuthDB handle) after every block has committed. Used by
/// cross-block flush coherence tests.
fn run_one_cache_with(
    backend: &str,
    bench_dir: &Path,
    blocks: &[u64],
    after_each: impl FnMut(&FlushingCacheDb<Box<dyn AuthDB>>),
) -> Metrics {
    let _ = tracing_subscriber::fmt::try_init();

    let m = manifest::load(bench_dir).expect("manifest.json load");
    let rocks_tmp = TempDir::new("smoke-rocks-cache").unwrap();
    let aux_tmp = TempDir::new("smoke-aux-cache").unwrap();
    let db_dir = rocks_tmp.path().to_path_buf();

    let bma = load_or_synth_bma(bench_dir, aux_tmp.path(), blocks);
    let opts = build_asb_options_for_smoke(backend, &db_dir);
    let (backend_kv, rocksdb_db) = asb_backend::backend_with_rocksdb(&opts);
    let (authdb, _reporter) = asb_authdb::new(backend_kv, rocksdb_db, &opts);

    let authdb_arc: Arc<Mutex<Box<dyn AuthDB>>> = Arc::new(Mutex::new(authdb));
    let mut flushing = FlushingCacheDb::new(Arc::clone(&authdb_arc), Arc::new(bma));
    let loader = MainnetBinLoader::new(bench_dir);

    let mut metrics = Metrics::new();
    let mut after_each = after_each;
    for &block_n in blocks {
        let cfg = DriverConfig {
            start: block_n,
            end: block_n,
            report_every: 1,
            chain_id: m.chain_id,
            spec: SpecId::LONDON,
        };
        run_block_tasks_with_cache(&mut flushing, &loader, &cfg, &mut metrics, |_r| {}, None)
            .expect("run_block_tasks_with_cache");
        after_each(&flushing);
    }

    drop(flushing);
    drop(authdb_arc);
    drop(rocks_tmp);
    drop(aux_tmp);

    metrics
}

#[test]
#[ignore]
fn smoke_hot_3_blocks() {
    let Some(bd) = bench_dir_from_env() else {
        eprintln!("bench dir missing, skip");
        return;
    };
    let m = run_one("HOT", &bd, &[13000000, 13005000, 13009999]);
    assert_eq!(m.len(), 3);
    for row in &m.rows {
        assert!(row.exec_ms >= 0.0);
        assert!(row.commit_ms >= 0.0);
        // Rough sanity: a block with transactions must produce gas, OR every
        // tx must have failed validation — otherwise we're silently dropping
        // tx execution somewhere in the pipeline.
        if row.tx_count > 0 {
            assert!(
                row.gas_used > 0 || row.tx_failures >= row.tx_count,
                "block {} had {} tx but 0 gas and {} failures",
                row.block_n,
                row.tx_count,
                row.tx_failures
            );
        }
    }
}

#[test]
#[ignore]
fn smoke_mpt_3_blocks() {
    let Some(bd) = bench_dir_from_env() else {
        eprintln!("bench dir missing, skip");
        return;
    };
    let m = run_one("MPT", &bd, &[13000000, 13005000, 13009999]);
    assert_eq!(m.len(), 3);
    for row in &m.rows {
        assert!(row.exec_ms >= 0.0);
        assert!(row.commit_ms >= 0.0);
    }
}

#[test]
#[ignore]
fn smoke_hot_3_blocks_cache() {
    let Some(bd) = bench_dir_from_env() else {
        eprintln!("bench dir missing, skip");
        return;
    };
    let m = run_one_cache("HOT", &bd, &[13000000, 13005000, 13009999]);
    assert_eq!(m.len(), 3);
    for row in &m.rows {
        assert!(row.exec_ms >= 0.0);
        assert!(row.commit_ms >= 0.0);
        if row.tx_count > 0 {
            assert!(
                row.gas_used > 0 || row.tx_failures >= row.tx_count,
                "block {} had {} tx but 0 gas and {} failures",
                row.block_n,
                row.tx_count,
                row.tx_failures
            );
        }
    }
}

#[test]
#[ignore]
fn smoke_mpt_3_blocks_cache() {
    let Some(bd) = bench_dir_from_env() else {
        eprintln!("bench dir missing, skip");
        return;
    };
    let m = run_one_cache("MPT", &bd, &[13000000, 13005000, 13009999]);
    assert_eq!(m.len(), 3);
    for row in &m.rows {
        assert!(row.exec_ms >= 0.0);
        assert!(row.commit_ms >= 0.0);
    }
}

#[test]
#[ignore]
fn smoke_cache_nocache_gas_parity_hot() {
    // T2 — gas parity: cache and no-cache driver paths must produce bit-exact
    // identical `total_gas` for the same block range. Any divergence indicates
    // a cache-vs-AuthDB state drift during execution.
    let Some(bd) = bench_dir_from_env() else {
        eprintln!("bench dir missing, skip");
        return;
    };
    let blocks = [13000000u64, 13005000, 13009999];
    let m_no = run_one("HOT", &bd, &blocks);
    let m_ca = run_one_cache("HOT", &bd, &blocks);
    let gas_no: u64 = m_no.rows.iter().map(|r| r.gas_used).sum();
    let gas_ca: u64 = m_ca.rows.iter().map(|r| r.gas_used).sum();
    assert_eq!(
        gas_no, gas_ca,
        "cache vs no-cache total_gas drifted (nocache={gas_no}, cache={gas_ca})"
    );
    // Also check per-block, so a test report points at the diverging block.
    for (a, b) in m_no.rows.iter().zip(m_ca.rows.iter()) {
        assert_eq!(a.block_n, b.block_n);
        assert_eq!(
            a.gas_used, b.gas_used,
            "block {} gas_used diverged (nocache={}, cache={})",
            a.block_n, a.gas_used, b.gas_used
        );
        assert_eq!(a.tx_failures, b.tx_failures, "block {} tx_failures diverged", a.block_n);
    }
}

#[test]
#[ignore]
fn smoke_cache_cross_block_flush_coherence() {
    // T2 — cross-block flush coherence: after every block commits, every
    // account whose prestate was seeded for that block must be readable
    // directly from AuthDB (bypassing the cache). Catches cache-vs-AuthDB
    // divergence at block boundaries.
    use authdb_evm_bench::key_codec::account_key;
    use authdb_evm_bench::loader::MainnetBinLoader;

    let Some(bd) = bench_dir_from_env() else {
        eprintln!("bench dir missing, skip");
        return;
    };
    let blocks = [13000000u64, 13005000, 13009999];
    let loader = MainnetBinLoader::new(&bd);
    // Block being committed, rotated per callback. Captured by the closure
    // so we know which block's snapshot to cross-check on each callback.
    let block_iter: std::cell::RefCell<std::slice::Iter<u64>> =
        std::cell::RefCell::new(blocks.iter());

    let _ = run_one_cache_with("HOT", &bd, &blocks, |flushing| {
        let &block_n = block_iter.borrow_mut().next().unwrap();
        let blk = loader.load_block(block_n).expect("load block for coherence check");
        let authdb = flushing.authdb();
        let kv = authdb.lock().unwrap();
        // Pick a handful of accounts from the snapshot (keep check cheap).
        for (addr, acct) in blk.snapshot.accounts.iter().take(32) {
            if acct.info.is_some() {
                let key = account_key(addr).to_vec();
                assert!(
                    AuthDB::get(&**kv, key).is_some(),
                    "block {block_n}: account {addr:02x?} missing from AuthDB after commit"
                );
            }
        }
    });
}
