use authdb::AuthDB;
use authdb_evm_bench::adapter::EvmAuthDB;
use authdb_evm_bench::block_meta::BlockMetaAuxIndex;
use authdb_evm_bench::cache::FlushingCacheDb;
use authdb_evm_bench::driver::{
    run_block_tasks_with_cache, run_block_tasks_with_stop, DriverConfig,
};
use authdb_evm_bench::loader::MainnetBinLoader;
use authdb_evm_bench::manifest;
use authdb_evm_bench::metrics::{Aggregate, Metrics};
use authdb_evm_bench::reporter::{
    read_host_meta, write_summary, CsvReporter, DatasetMeta, HotSpecific,
    RunMetadata, Summary,
};
use revm::primitives::SpecId;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use structopt::StructOpt;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(StructOpt, Debug)]
#[structopt(name = "authdb-evm-bench-bench", about = "revm EVM e2e benchmark over AuthDB backends")]
struct Opts {
    #[structopt(long, default_value = "/home/ubuntu/sipeng/bench_mainnet_13m_data")]
    bench_dir: PathBuf,

    #[structopt(long, possible_values = &["HOT", "MPT"])]
    backend: String,

    #[structopt(long, default_value = "blake3", possible_values = &["blake3", "keccak"])]
    hash_algo: String,

    #[structopt(long, default_value = "13000000")]
    start: u64,

    #[structopt(long, default_value = "13009999")]
    end: u64,

    #[structopt(long, default_value = "100")]
    report_every: u64,

    #[structopt(long, default_value = "./reports")]
    output_dir: PathBuf,

    #[structopt(long)]
    db_dir: Option<PathBuf>,

    #[structopt(long)]
    max_blocks: Option<u64>,

    /// Route revm reads and commits through a CacheDB layer (default on), so
    /// per-tx cost becomes backend-agnostic and HOT/MPT divergence lands in
    /// the commit step. Pass `--no-cache` to fall back to the v1 path
    /// (direct AuthDB `Database` impl).
    #[structopt(long)]
    no_cache: bool,
}

fn main() {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let mut opts: Opts = Opts::from_args();
    if opts.db_dir.is_none() {
        opts.db_dir = Some(PathBuf::from(format!("/tmp/authdb-evm-bench-{}", opts.backend)));
    }
    let db_dir = opts.db_dir.as_ref().unwrap().clone();
    std::fs::create_dir_all(&opts.output_dir).expect("create output_dir");

    // Safety check: refuse to wipe db_dir if it equals, or is an ancestor of,
    // bench_dir — a typo like `--db-dir <bench-dir>` would otherwise destroy
    // the source dataset before any guard fires.
    if opts.bench_dir.starts_with(&db_dir) || db_dir == opts.bench_dir {
        eprintln!(
            "refusing to wipe db_dir {db_dir:?}: equals or contains bench_dir {bench_dir:?}",
            bench_dir = opts.bench_dir
        );
        std::process::exit(6);
    }

    // 1. Manifest + block_meta_aux guards (before any destructive filesystem op).
    let m = match manifest::load(&opts.bench_dir) {
        Ok(m) => m,
        Err(e) => { eprintln!("manifest guard failed: {e}"); std::process::exit(2); }
    };
    let end_effective = opts.max_blocks.map(|n| opts.start + n - 1).unwrap_or(opts.end);
    let cfg = DriverConfig {
        start: opts.start,
        end: end_effective,
        report_every: opts.report_every,
        chain_id: m.chain_id,
        spec: SpecId::LONDON,
    };

    let bma_path = opts.bench_dir.join("block_meta_aux.bin");
    let bma = BlockMetaAuxIndex::load(&bma_path).unwrap_or_else(|e| {
        eprintln!("block_meta_aux guard failed: {e}. Run `--features aux --bin block-meta-aux` first.");
        std::process::exit(3);
    });
    bma.verify_covers(cfg.start.saturating_sub(256), cfg.end).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(3);
    });

    // Wipe db_dir for reproducibility (design §Run Lifecycle). Only runs after
    // both guards pass, so a bad --bench-dir can never cost us the dataset.
    let _ = std::fs::remove_dir_all(&db_dir);
    std::fs::create_dir_all(&db_dir).expect("create db_dir");

    // 2. Construct AuthDB via asb dispatch (HOT or MPT)
    let asb_opts = build_asb_options(&opts, &db_dir);
    let (backend_kv, rocksdb_db) = asb_backend::backend_with_rocksdb(&asb_opts);
    let (authdb, _reporter) = asb_authdb::new(backend_kv, rocksdb_db, &asb_opts);

    // 3. Loader, reporter, SIGINT handler — shared between cache / no-cache.
    let loader = MainnetBinLoader::new(&opts.bench_dir);
    let csv_path = opts.output_dir.join(format!("report_{}.csv", opts.backend));
    let mut csv = CsvReporter::create(&csv_path).expect("create csv");

    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let flag = Arc::clone(&stop_flag);
        if let Err(e) = ctrlc::set_handler(move || {
            flag.store(true, Ordering::Relaxed);
            eprintln!("SIGINT received; finishing current block then stopping…");
        }) {
            eprintln!("warning: failed to install SIGINT handler: {e}");
        }
    }

    let mut metrics = Metrics::new();
    let t0 = Instant::now();

    // 4. Run — branch on --no-cache. Both branches end up with populated
    // metrics + a handle to the AuthDB for the final summary.
    let authdb_for_summary: Arc<Mutex<Box<dyn AuthDB>>>;
    let cache_mode = !opts.no_cache;
    let on_row = |row: &_| {
        if let Err(e) = csv.write_row(row) {
            eprintln!("csv write: {e}");
        }
    };
    if cache_mode {
        let authdb_arc: Arc<Mutex<Box<dyn AuthDB>>> = Arc::new(Mutex::new(authdb));
        let bma_arc = Arc::new(bma);
        let mut flushing = FlushingCacheDb::new(Arc::clone(&authdb_arc), bma_arc);
        if let Err(e) = run_block_tasks_with_cache(
            &mut flushing,
            &loader,
            &cfg,
            &mut metrics,
            on_row,
            Some(&stop_flag),
        ) {
            eprintln!("driver error: {e}");
            std::process::exit(4);
        }
        authdb_for_summary = authdb_arc;
    } else {
        let mut evm_db: EvmAuthDB<Box<dyn AuthDB>> = EvmAuthDB::new(authdb, bma);
        if let Err(e) = run_block_tasks_with_stop(
            &mut evm_db,
            &loader,
            &cfg,
            &mut metrics,
            on_row,
            Some(&stop_flag),
        ) {
            eprintln!("driver error: {e}");
            std::process::exit(4);
        }
        // Wrap the consumed AuthDB back into an Arc<Mutex<_>> so the
        // summary-emission code below is uniform across branches.
        authdb_for_summary = Arc::new(Mutex::new(evm_db.into_inner()));
    }
    let duration_s = t0.elapsed().as_secs_f64();

    // 5. Summary — tree height / optimization stats live on the underlying
    // AuthDB regardless of cache mode.
    let tree_height;
    {
        let guard = authdb_for_summary.lock().unwrap();
        tree_height = guard.get_tree_height();
        guard.print_optimization_stats();
    }
    let hot_specific = if opts.backend == "HOT" {
        Some(HotSpecific { tree_height })
    } else { None };

    let host = read_host_meta();
    let git = std::process::Command::new("git").args(["rev-parse", "HEAD"]).output().ok()
        .and_then(|o| String::from_utf8(o.stdout).ok()).map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".into());

    let summary = Summary {
        run: RunMetadata {
            backend: &opts.backend,
            hash_algo: &opts.hash_algo,
            start_block: cfg.start,
            end_block: cfg.end,
            duration_s,
            git_commit: &git,
            dataset: DatasetMeta {
                schema_version: m.schema_version,
                extractor_git_commit: &m.extractor_git_commit,
                chain_id: m.chain_id,
            },
            host,
        },
        aggregate: Aggregate::compute(&metrics),
        hot_specific,
    };
    let json_path = opts.output_dir.join(format!("summary_{}.json", opts.backend));
    if let Err(e) = write_summary(&json_path, &summary) {
        eprintln!("summary write: {e}");
        std::process::exit(5);
    }

    info!(backend = %opts.backend, blocks = metrics.len(), duration_s, "done");
}

fn build_asb_options(opts: &Opts, db_dir: &PathBuf) -> asb_options::Options {
    use asb_options::{AuthAlgo, Backend, HashAlgo, Options};
    // `-a <algo>` is a required structopt field on `asb_options::Options`
    // (no default_value); pass a placeholder so parsing succeeds, then
    // overwrite the real value below. Every other `Options` field has a
    // structopt default_value and picks that up here.
    let mut o: Options = Options::from_iter(&["authdb-evm-bench", "-a", "hot"]);
    o.algorithm = match opts.backend.as_str() {
        "HOT" => AuthAlgo::HOT,
        "MPT" => AuthAlgo::MPT,
        other => panic!("unknown backend {other}"),
    };
    o.hash_algo = match opts.hash_algo.as_str() {
        "blake3" => HashAlgo::Blake3,
        "keccak" => HashAlgo::Keccak,
        other => panic!("unknown hash-algo {other}"),
    };
    o.db_dir = db_dir.display().to_string();
    o.backend = Backend::RocksDB;  // HOT/MPT against a real RocksDB for realistic numbers
    o.immediate = false;           // deferred mode (CLAUDE.md scope)
    o.no_warmup = true;            // bench.rs drives warmup via our own warmup.rs
    // HOT optimizations enabled via `async-flush` + `parallel-commit` features
    // on the `asb-authdb` / `persistent-hot` deps. `async_flush=true` plus a
    // small `flush_interval` lets HOT's commit return as soon as the deferred
    // write buffer is handed to a background worker, so subsequent blocks'
    // warmup/exec overlap with RocksDB flush. Fields are present unconditionally
    // on `asb-options::Options`; the backend wiring only consults them when
    // persistent-hot is built with its `async-flush` feature on.
    o.async_flush = true;
    o.flush_interval = 10;
    o
}
