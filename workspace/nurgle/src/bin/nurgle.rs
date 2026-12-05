//! Nurgle CLI - MPT Vulnerability Analysis
//!
//! ## Usage
//!
//! ```bash
//! # MPT vulnerability analysis
//! nurgle analyze 100000 --seed 42 --dist uniform
//!
//! # MPT dynamic attack (uses block gas limit to determine budget)
//! nurgle dynamic 100000 --seed 42 --num-epochs 10
//!
//! # MPT dynamic attack with custom block gas limit
//! nurgle dynamic 100000 --block-gas-limit 60000000 --num-epochs 10
//!
//! # MPT dynamic attack with explicit epoch budget (overrides block limit)
//! nurgle dynamic 100000 --epoch-budget 2000 --num-epochs 10
//!
//! # MPT real-trace based dynamic attack
//! nurgle dynamic-real-trace --trace-dir ./trace --warmup-epochs 5 --num-epochs 10
//!
//! # MPT real-trace vulnerability analysis
//! nurgle real-trace --trace-dir ./trace --group-size 50 --max-epoch 200
//!
//! # MPT random baseline
//! nurgle random 100000 --seed 42
//! ```

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Instant;

// RocksDB backend (for large experiments to avoid OOM)
use cfx_kvdb_rocksdb::{CompactionProfile, Database as RocksDB, DatabaseConfig};
use tempdir::TempDir;

use structopt::StructOpt;

use nurgle::common::{BlockConfig, RealTraceLoader, ExperimentTask};
use nurgle::mpt::{
    MptTraverser, NurgleAnalysisResult, run_mpt_real_trace,
    MptExperimentConfig, run_mpt_experiment, MptExperimentWrapper,
    MptRealTraceExperimentConfig, run_mpt_real_trace_experiment,
    MptDepthCollector,
};

// Unified attack imports
use nurgle::unified::{
    UnifiedNurgleConfig, run_mpt_round_robin_attack, print_mpt_round_robin_results,
    run_attack_on_target, print_structure_results,
    NurgleTarget, generate_prefix_matching_key,  // Import the trait and helper function
};
use nurgle::hot::HotWrapper;
use nurgle::lvmt::{
    LvmtWrapper, LvmtSmartAttackConfig, run_lvmt_smart_attack, print_smart_attack_results,
};

use asb_authdb::{KeyDistribution, generate_keys};
use parity_journaldb::{Algorithm, DBHasher};
use patricia_trie_ethereum::RlpNodeCodec;
use trie_db::{NodeCodec, TrieMut};

// HOT imports
use persistent_hot::hash::Blake3Hasher;
use persistent_hot::tree::{HashingMode, HOTTree};

// LVMT imports
use lvmt_db::{LvmtDB, lvmt_db::{cached_pp, NUM_COLS}};

type TrieDBMut<'db> = trie_db::TrieDBMut<'db, DBHasher, RlpNodeCodec<DBHasher>>;

#[derive(StructOpt, Debug)]
#[structopt(name = "nurgle", about = "MPT Nurgle attack vulnerability analysis")]
enum Cli {
    /// Vulnerability analysis
    Analyze {
        /// Number of keys to insert
        #[structopt(default_value = "10000")]
        keys: usize,

        /// Random seed
        #[structopt(long, default_value = "42")]
        seed: u64,

        /// Key distribution: uniform or prefix
        #[structopt(long, default_value = "uniform")]
        dist: String,
    },
    /// Real-trace vulnerability analysis
    RealTrace {
        /// Directory containing trace files
        #[structopt(long)]
        trace_dir: String,

        /// Number of blocks per epoch
        #[structopt(long, default_value = "50")]
        group_size: usize,

        /// Maximum number of epochs to analyze
        #[structopt(long, default_value = "200")]
        max_epoch: usize,

        /// Output CSV file for epoch statistics
        #[structopt(long)]
        output_csv: Option<String>,
    },
    /// Dynamic attack experiment (synthetic keys)
    Dynamic {
        /// Number of warmup keys
        #[structopt(default_value = "100000")]
        keys: usize,

        /// Random seed
        #[structopt(long, default_value = "42")]
        seed: u64,

        /// Key distribution: uniform or prefix
        #[structopt(long, default_value = "uniform")]
        dist: String,

        /// Block gas limit in gas units (default: 30M)
        /// Used to calculate max insertions per block: block_gas_limit / 20000
        #[structopt(long, default_value = "30000000")]
        block_gas_limit: u64,

        /// Attack budget per epoch (overrides block gas limit calculation if set)
        #[structopt(long)]
        epoch_budget: Option<usize>,

        /// Number of epochs
        #[structopt(long, default_value = "10")]
        num_epochs: usize,

        /// Output CSV file
        #[structopt(long)]
        output_csv: Option<String>,
    },
    /// Dynamic attack experiment using real-trace data
    DynamicRealTrace {
        /// Directory containing trace files
        #[structopt(long)]
        trace_dir: String,

        /// Number of blocks per epoch (default: 50)
        #[structopt(long, default_value = "50")]
        group_size: usize,

        /// Number of warmup epochs (use first N epochs as warmup)
        /// Warmup includes: init data + first N epochs' write operations
        #[structopt(long, default_value = "1")]
        warmup_epochs: usize,

        /// Number of attack epochs (after warmup)
        #[structopt(long, default_value = "10")]
        num_epochs: usize,

        /// Block gas limit in gas units (default: 30M)
        /// Used to calculate max insertions per block: block_gas_limit / 20000
        #[structopt(long, default_value = "30000000")]
        block_gas_limit: u64,

        /// Attack budget per epoch (overrides block gas limit calculation if set)
        #[structopt(long)]
        epoch_budget: Option<usize>,

        /// Output CSV file for epoch statistics
        #[structopt(long)]
        output_csv: Option<String>,
    },
    /// Random baseline (no attack)
    Random {
        /// Number of keys to insert
        #[structopt(default_value = "100000")]
        keys: usize,

        /// Random seed
        #[structopt(long, default_value = "42")]
        seed: u64,

        /// Key distribution: uniform or prefix
        #[structopt(long, default_value = "uniform")]
        dist: String,
    },
    /// HOT path info analysis (synthetic keys)
    HotPathInfo {
        /// Number of keys to insert
        #[structopt(default_value = "1000000")]
        keys: usize,

        /// Random seed
        #[structopt(long, default_value = "42")]
        seed: u64,

        /// Key distribution: uniform or prefix
        #[structopt(long, default_value = "uniform")]
        dist: String,
    },
    /// HOT path info analysis (real-trace)
    HotPathInfoRealTrace {
        /// Directory containing trace files
        #[structopt(long)]
        trace_dir: String,

        /// Number of blocks per epoch
        #[structopt(long, default_value = "50")]
        group_size: usize,

        /// Maximum number of epochs to analyze
        #[structopt(long, default_value = "200")]
        max_epoch: usize,
    },
    /// Print HOT root node BiNode structure (real-trace)
    HotRootStructure {
        /// Directory containing trace files
        #[structopt(long)]
        trace_dir: String,

        /// Number of blocks per epoch
        #[structopt(long, default_value = "50")]
        group_size: usize,

        /// Number of warmup epochs
        #[structopt(long, default_value = "200")]
        warmup_epochs: usize,
    },
    /// Nurgle attack simulation: test how many insertions to increase leaf depth
    HotNurgleAttack {
        /// Directory containing trace files
        #[structopt(long)]
        trace_dir: String,

        /// Number of blocks per epoch
        #[structopt(long, default_value = "50")]
        group_size: usize,

        /// Number of warmup epochs
        #[structopt(long, default_value = "200")]
        warmup_epochs: usize,

        /// Number of prefix bits to match (default: 52)
        #[structopt(long, default_value = "52")]
        prefix_bits: usize,

        /// Maximum insertions per leaf before giving up
        #[structopt(long, default_value = "10000")]
        max_insertions: usize,

        /// Number of leaves to sample (0 = all leaves)
        #[structopt(long, default_value = "100")]
        sample_size: usize,

        /// Random seed for sampling and key generation
        #[structopt(long, default_value = "42")]
        seed: u64,
    },

    /// Unified Nurgle attack: test HOT, MPT, and LVMT with the same attack strategy
    UnifiedNurgle {
        /// Directory containing trace files
        #[structopt(long)]
        trace_dir: String,

        /// Number of blocks per epoch
        #[structopt(long, default_value = "50")]
        group_size: usize,

        /// Number of warmup epochs
        #[structopt(long, default_value = "200")]
        warmup_epochs: usize,

        /// Number of prefix bits to match (default: 52)
        #[structopt(long, default_value = "52")]
        prefix_bits: usize,

        /// Block gas limit in gas units (default: 30M)
        /// Used to calculate max insertions per leaf: block_gas_limit / 20000
        #[structopt(long, default_value = "30000000")]
        block_gas_limit: u64,

        /// Number of leaves to sample (0 = all leaves)
        #[structopt(long, default_value = "100")]
        sample_size: usize,

        /// Random seed for sampling and key generation
        #[structopt(long, default_value = "42")]
        seed: u64,

        /// Output CSV file for results
        #[structopt(long)]
        output_csv: Option<String>,

        /// LVMT pp directory (default: ./pp)
        #[structopt(long, default_value = "./pp")]
        pp_dir: String,

        /// Skip LVMT (useful if pp directory is not available)
        #[structopt(long)]
        skip_lvmt: bool,
    },

    /// LVMT Smart Attack: uses shadow state to intelligently target vulnerable nodes
    LvmtSmartAttack {
        /// Directory containing trace files
        #[structopt(long)]
        trace_dir: String,

        /// Number of blocks per epoch
        #[structopt(long, default_value = "50")]
        group_size: usize,

        /// Number of warmup epochs
        #[structopt(long, default_value = "200")]
        warmup_epochs: usize,

        /// Maximum attack insertions
        #[structopt(long, default_value = "5000")]
        max_insertions: usize,

        /// Number of prefix bits available for attack (default: 52)
        #[structopt(long, default_value = "52")]
        prefix_bits: usize,

        /// Random seed
        #[structopt(long, default_value = "42")]
        seed: u64,

        /// LVMT pp directory
        #[structopt(long, default_value = "./pp")]
        pp_dir: String,

        /// Actually commit changes (set to false for dry-run)
        #[structopt(long)]
        no_commit: bool,
    },
}

fn parse_distribution(name: &str) -> Result<KeyDistribution, String> {
    match name {
        "uniform" => Ok(KeyDistribution::uniform()),
        "prefix" => Ok(KeyDistribution::prefix_hot_default()),
        _ => Err(format!("Unknown distribution '{}'. Use: uniform, prefix", name)),
    }
}

fn run_analyze(keys: usize, seed: u64, dist_name: &str) {
    let dist = match parse_distribution(dist_name) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{}", e);
            return;
        }
    };

    println!("=== MPT Nurgle Attack Vulnerability Analysis ===");
    println!("Keys: {}, Seed: {}, Dist: {}, Cost Threshold: 13 nibbles\n",
        keys, seed, dist.name());

    // Build MPT
    let backend = Arc::new(kvdb_memorydb::create(1));
    let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
    let db = Arc::new(RefCell::new(db));

    let mut root = RlpNodeCodec::<DBHasher>::hashed_null_node();

    println!("Building MPT with {} keys (dist={})...", keys, dist.name());

    let mpt_keys = generate_keys(keys, &dist, seed);

    {
        let mut db_mut = db.borrow_mut();
        let hash_db = db_mut.as_hash_db_mut();

        let mut trie = TrieDBMut::new(hash_db, &mut root);

        for (i, key) in mpt_keys.iter().enumerate() {
            let value = vec![0u8; 32];
            trie.insert(key, &value).expect("Insert failed");

            if (i + 1) % 10000 == 0 {
                println!("  Inserted {} keys...", i + 1);
            }
        }
    }

    println!("MPT built. Root: {:?}", root);
    println!("\nAnalyzing MPT for Nurgle vulnerabilities...\n");

    let db_ref = db.borrow();
    let hash_db = db_ref.as_hash_db();

    let mut traverser = MptTraverser::new(hash_db);
    traverser.traverse(&root);

    let result = traverser.into_result();
    result.print_report();

    NurgleAnalysisResult::print_cost_reference();
}

fn run_dynamic(
    keys: usize,
    seed: u64,
    dist_name: &str,
    block_gas_limit: u64,
    epoch_budget: Option<usize>,
    num_epochs: usize,
    output_csv: Option<String>,
) {
    let dist = match parse_distribution(dist_name) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{}", e);
            return;
        }
    };

    // Calculate effective budget
    let block_config = BlockConfig::with_gas_limit(block_gas_limit);
    let effective_budget = epoch_budget.unwrap_or_else(|| block_config.max_inserts_per_block());

    println!("=== MPT Dynamic Nurgle Attack ===\n");
    println!("Configuration:");
    println!("  Warmup keys: {}", keys);
    println!("  Key distribution: {}", dist.name());
    println!("  Block gas limit: {} ({:.1}M)", block_gas_limit, block_gas_limit as f64 / 1_000_000.0);
    println!("  Gas per insert: 20,000");
    println!("  Max inserts per block: {}", block_config.max_inserts_per_block());
    if epoch_budget.is_some() {
        println!("  Epoch budget (override): {}", effective_budget);
    } else {
        println!("  Epoch budget (from block limit): {}", effective_budget);
    }
    println!("  Num epochs: {}", num_epochs);
    println!();

    let config = MptExperimentConfig {
        warmup_keys: keys,
        epoch_budget,
        num_epochs,
        seed,
        block_gas_limit,
    };

    // Create MPT wrapper
    let mut wrapper = MptExperimentWrapper::new_in_memory();

    // Phase 1: Warmup
    println!("=== Phase 1: Warmup ===\n");
    let warmup_keys = generate_keys(keys, &dist, seed);
    let value = vec![1u8; 32];

    println!("  Inserting {} world state keys ({})...", warmup_keys.len(), dist.name());
    for key in &warmup_keys {
        wrapper.insert_key(key, value.clone());
    }
    MptDepthCollector::commit(&mut wrapper);

    // Phase 2: Dynamic Attack
    println!("\n=== Phase 2: Dynamic Attack ===\n");
    let result = run_mpt_experiment(&mut wrapper, &warmup_keys, &config);

    // Output results
    println!("\n{}", result.summary());

    // CSV export
    if let Some(csv_path) = output_csv {
        export_epoch_stats_csv(&result.epoch_stats, &csv_path);
    }
}

fn run_dynamic_real_trace(
    trace_dir: &str,
    group_size: usize,
    warmup_epochs: usize,
    num_epochs: usize,
    block_gas_limit: u64,
    epoch_budget: Option<usize>,
    output_csv: Option<String>,
) {
    // Calculate effective budget
    let block_config = BlockConfig::with_gas_limit(block_gas_limit);
    let effective_budget = epoch_budget.unwrap_or_else(|| block_config.max_inserts_per_block());

    println!("=== MPT Real-Trace Dynamic Attack ===\n");
    println!("Configuration:");
    println!("  Trace dir: {}", trace_dir);
    println!("  Group size: {} blocks/epoch", group_size);
    println!("  Warmup epochs: {}", warmup_epochs);
    println!("  Attack epochs: {}", num_epochs);
    println!("  Block gas limit: {} ({:.1}M)", block_gas_limit, block_gas_limit as f64 / 1_000_000.0);
    println!("  Gas per insert: 20,000");
    println!("  Max inserts per block: {}", block_config.max_inserts_per_block());
    if epoch_budget.is_some() {
        println!("  Epoch budget (override): {}", effective_budget);
    } else {
        println!("  Epoch budget (from block limit): {}", effective_budget);
    }

    let config = MptRealTraceExperimentConfig {
        warmup_epochs,
        epoch_budget,
        num_epochs,
        block_gas_limit,
    };

    // Create loader (total epochs = warmup + attack)
    let total_epochs = warmup_epochs + num_epochs;
    let loader = RealTraceLoader::new(trace_dir, group_size, total_epochs);

    // Create MPT wrapper
    let mut wrapper = MptExperimentWrapper::new_in_memory();

    // Run experiment
    let result = run_mpt_real_trace_experiment(&mut wrapper, &loader, &config);

    // Output results
    println!("\n{}", result.summary());

    // CSV export
    if let Some(csv_path) = output_csv {
        export_epoch_stats_csv(&result.epoch_stats, &csv_path);
    }
}

fn export_epoch_stats_csv(epoch_stats: &[nurgle::mpt::MptEpochStats], csv_path: &str) {
    let mut csv_content = String::from(
        "epoch,keys_inserted,s1_attacks,s2_attacks,s3_attacks,depth_delta,real_trace_writes,real_trace_time_ms,real_trace_wa\n"
    );
    for stats in epoch_stats {
        csv_content.push_str(&format!(
            "{},{},{},{},{},{},{},{},{:.3}\n",
            stats.epoch,
            stats.keys_inserted,
            stats.s1_attacks,
            stats.s2_attacks,
            stats.s3_attacks,
            stats.total_depth_delta,
            stats.real_trace_writes,
            stats.real_trace_time_ms,
            stats.real_trace_write_amplification,
        ));
    }
    match std::fs::write(csv_path, csv_content) {
        Ok(()) => println!("\nEpoch stats exported to: {}", csv_path),
        Err(e) => eprintln!("Failed to export CSV: {}", e),
    }
}

fn run_random(keys: usize, seed: u64, dist_name: &str) {
    let dist = match parse_distribution(dist_name) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{}", e);
            return;
        }
    };

    println!("=== MPT Random Baseline ===\n");
    println!("Configuration:");
    println!("  Keys: {}", keys);
    println!("  Seed: {}", seed);
    println!("  Distribution: {}", dist.name());
    println!();

    // Build MPT
    let backend = Arc::new(kvdb_memorydb::create(1));
    let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
    let db = Arc::new(RefCell::new(db));

    let mut root = RlpNodeCodec::<DBHasher>::hashed_null_node();

    let mpt_keys = generate_keys(keys, &dist, seed);

    println!("Inserting {} keys...", keys);

    {
        let mut db_mut = db.borrow_mut();
        let hash_db = db_mut.as_hash_db_mut();

        let mut trie = TrieDBMut::new(hash_db, &mut root);

        for key in mpt_keys.iter() {
            let value = vec![0u8; 32];
            trie.insert(key, &value).expect("Insert failed");
        }
    }

    println!("Done. Root: {:?}\n", root);

    // Analyze
    let db_ref = db.borrow();
    let hash_db = db_ref.as_hash_db();

    let mut traverser = MptTraverser::new(hash_db);
    traverser.traverse(&root);

    let result = traverser.into_result();
    result.print_report();
}

// ========== HOT Path Info Analysis ==========

fn run_hot_path_info(keys: usize, seed: u64, dist_name: &str) {
    let dist = match parse_distribution(dist_name) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{}", e);
            return;
        }
    };

    println!("=== HOT Path Info Analysis ===\n");
    println!("Keys: {}, Seed: {}, Dist: {}\n", keys, seed, dist.name());

    // Build HOT
    let db = Arc::new(kvdb_memorydb::create(1));
    let mut tree: HOTTree<Blake3Hasher> = HOTTree::with_mode(db, 0, HashingMode::Deferred);

    let hot_keys = generate_keys(keys, &dist, seed);

    println!("Inserting {} keys...", keys);
    let start = Instant::now();
    for (i, key) in hot_keys.iter().enumerate() {
        let mut key_arr = [0u8; 32];
        key_arr.copy_from_slice(key);
        tree.insert(&key_arr, b"v".to_vec()).unwrap();

        if (i + 1) % 100_000 == 0 {
            eprintln!("  Inserted {} keys...", i + 1);
        }
    }
    println!("Insert time: {:.2}s\n", start.elapsed().as_secs_f64());

    // Collect and print stats
    print_hot_path_info_stats(&tree, keys);
}

fn run_hot_path_info_real_trace(trace_dir: &str, group_size: usize, max_epoch: usize) {
    println!("=== HOT Path Info Analysis (Real-Trace) ===\n");
    println!("Trace dir: {}", trace_dir);
    println!("Group size: {} blocks/epoch", group_size);
    println!("Max epochs: {}\n", max_epoch);

    let loader = RealTraceLoader::new(trace_dir, group_size, max_epoch);

    // Build HOT
    let db = Arc::new(kvdb_memorydb::create(1));
    let mut tree: HOTTree<Blake3Hasher> = HOTTree::with_mode(db, 0, HashingMode::Deferred);

    // Load warmup
    let warmup = loader.load_warmup();
    let warmup_count = warmup.len();
    println!("Loading {} warmup entries...", warmup_count);

    let start = Instant::now();
    for (i, (key, _value)) in warmup.iter().enumerate() {
        tree.insert(key, b"v".to_vec()).unwrap();

        if (i + 1) % 100_000 == 0 {
            eprintln!("  Inserted {} keys...", i + 1);
        }
    }
    println!("Warmup time: {:.2}s\n", start.elapsed().as_secs_f64());

    // Process epochs
    let mut total_keys = warmup_count;
    for (epoch_idx, tasks) in loader.iter_grouped_blocks().enumerate() {
        let epoch = epoch_idx + 1;
        let mut write_count = 0;

        for task in &tasks {
            if let ExperimentTask::Write(key, _value) = task {
                tree.insert(key, b"v".to_vec()).unwrap();
                write_count += 1;
            }
        }

        total_keys += write_count;
        println!("Epoch {}: +{} writes, total {} keys", epoch, write_count, total_keys);
    }

    println!("\n=== Final Statistics ===\n");
    print_hot_path_info_stats(&tree, total_keys);
}

fn print_hot_path_info_stats(tree: &HOTTree<Blake3Hasher>, expected_keys: usize) {
    // Collect leaf path info
    eprintln!("Collecting leaf path info...");
    let start = Instant::now();
    let infos = tree.collect_leaf_path_info().unwrap();
    eprintln!("Collect time: {:.2}s", start.elapsed().as_secs_f64());

    println!("Total leaves: {} (expected: {})", infos.len(), expected_keys);

    if infos.is_empty() {
        println!("Tree is empty.");
        return;
    }

    // PathMask size stats
    let mut path_mask_sizes: Vec<usize> = infos.iter().map(|i| i.path_mask_size()).collect();
    path_mask_sizes.sort();
    println!("\nPathMask size: min={}, median={}, max={}, avg={:.2}",
        path_mask_sizes[0],
        path_mask_sizes[path_mask_sizes.len() / 2],
        path_mask_sizes.last().unwrap(),
        path_mask_sizes.iter().sum::<usize>() as f64 / path_mask_sizes.len() as f64
    );

    // max_d_path stats
    let mut d_paths: Vec<u16> = infos.iter().map(|i| i.max_d_path).collect();
    d_paths.sort();
    println!("max(D_path): min={}, median={}, max={}, p99={}",
        d_paths[0],
        d_paths[d_paths.len() / 2],
        d_paths.last().unwrap(),
        d_paths[(d_paths.len() as f64 * 0.99) as usize]
    );

    // bits_to_forge stats
    let mut forge_bits: Vec<usize> = infos.iter().map(|i| i.bits_to_forge()).collect();
    forge_bits.sort();
    println!("bits_to_forge: min={}, median={}, max={}, avg={:.2}",
        forge_bits[0],
        forge_bits[forge_bits.len() / 2],
        forge_bits.last().unwrap(),
        forge_bits.iter().sum::<usize>() as f64 / forge_bits.len() as f64
    );

    // max_span stats
    eprintln!("\nCollecting max_span_for_normal_insert...");
    let start = Instant::now();
    let mut max_spans = tree.collect_max_span_for_normal_insert().unwrap();
    eprintln!("Collect time: {:.2}s", start.elapsed().as_secs_f64());

    let node_count = max_spans.len();
    println!("\nTotal internal nodes: {}", node_count);

    if !max_spans.is_empty() {
        max_spans.sort();
        println!("max_span_for_normal_insert: min={}, median={}, max={}, avg={:.2}",
            max_spans[0],
            max_spans[max_spans.len() / 2],
            max_spans.last().unwrap(),
            max_spans.iter().sum::<usize>() as f64 / max_spans.len() as f64
        );
    }

    // Pull up analysis
    eprintln!("\nAnalyzing pull up availability (k=32)...");
    let start = Instant::now();
    let pullup = tree.analyze_pullup_availability(32).unwrap();
    eprintln!("Analyze time: {:.2}s", start.elapsed().as_secs_f64());

    let total = pullup.already_sufficient + pullup.has_pullup_candidate + pullup.no_pullup_candidate;
    println!("\nPull Up Analysis (k=32):");
    println!("  Already sufficient: {} ({:.2}%)", pullup.already_sufficient, pullup.already_sufficient as f64 / total as f64 * 100.0);
    println!("  Has pullup candidate: {} ({:.2}%)", pullup.has_pullup_candidate, pullup.has_pullup_candidate as f64 / total as f64 * 100.0);
    println!("  No pullup candidate: {} ({:.2}%)", pullup.no_pullup_candidate, pullup.no_pullup_candidate as f64 / total as f64 * 100.0);
}

fn main() {
    let cli = Cli::from_args();

    match cli {
        Cli::Analyze { keys, seed, dist } => {
            run_analyze(keys, seed, &dist);
        }
        Cli::RealTrace { trace_dir, group_size, max_epoch, output_csv } => {
            run_mpt_real_trace(&trace_dir, group_size, max_epoch, output_csv.as_deref());
        }
        Cli::Dynamic { keys, seed, dist, block_gas_limit, epoch_budget, num_epochs, output_csv } => {
            run_dynamic(keys, seed, &dist, block_gas_limit, epoch_budget, num_epochs, output_csv);
        }
        Cli::DynamicRealTrace { trace_dir, group_size, warmup_epochs, num_epochs, block_gas_limit, epoch_budget, output_csv } => {
            run_dynamic_real_trace(&trace_dir, group_size, warmup_epochs, num_epochs, block_gas_limit, epoch_budget, output_csv);
        }
        Cli::Random { keys, seed, dist } => {
            run_random(keys, seed, &dist);
        }
        Cli::HotPathInfo { keys, seed, dist } => {
            run_hot_path_info(keys, seed, &dist);
        }
        Cli::HotPathInfoRealTrace { trace_dir, group_size, max_epoch } => {
            run_hot_path_info_real_trace(&trace_dir, group_size, max_epoch);
        }
        Cli::HotRootStructure { trace_dir, group_size, warmup_epochs } => {
            run_hot_root_structure(&trace_dir, group_size, warmup_epochs);
        }
        Cli::HotNurgleAttack { trace_dir, group_size, warmup_epochs, prefix_bits, max_insertions, sample_size, seed } => {
            run_hot_nurgle_attack(&trace_dir, group_size, warmup_epochs, prefix_bits, max_insertions, sample_size, seed);
        }
        Cli::UnifiedNurgle { trace_dir, group_size, warmup_epochs, prefix_bits, block_gas_limit, sample_size, seed, output_csv, pp_dir, skip_lvmt } => {
            run_unified_nurgle(&trace_dir, group_size, warmup_epochs, prefix_bits, block_gas_limit, sample_size, seed, output_csv.as_deref(), &pp_dir, skip_lvmt);
        }
        Cli::LvmtSmartAttack { trace_dir, group_size, warmup_epochs, max_insertions, prefix_bits, seed, pp_dir, no_commit } => {
            run_lvmt_smart_attack_cli(&trace_dir, group_size, warmup_epochs, max_insertions, prefix_bits, seed, &pp_dir, !no_commit);
        }
    }
}

/// Debug helper: trace path_analysis step by step
fn debug_path_analysis(tree: &HOTTree<Blake3Hasher>, key: &[u8; 32]) {
    use persistent_hot::node::NodeRef;

    let root_ref = match tree.root_ref {
        Some(r) => r,
        None => {
            eprintln!("  root_ref is None");
            return;
        }
    };

    eprintln!("  Starting from root_ref: {:?}", root_ref);
    let mut current_ref = root_ref;
    let mut depth = 0;

    loop {
        depth += 1;
        if depth > 20 {
            eprintln!("  ERROR: depth exceeded 20, likely infinite loop");
            break;
        }

        match &current_ref {
            NodeRef::Real(id) if id.is_leaf() => {
                let leaf = tree.get_leaf(id).unwrap().unwrap();
                let matches = &leaf.key == key;
                eprintln!("  [depth {}] Real Leaf: key matches = {}", depth, matches);
                if !matches {
                    eprintln!("    leaf.key[0..8]: {:?}", &leaf.key[..8]);
                    eprintln!("    target[0..8]:   {:?}", &key[..8]);
                }
                break;
            }
            NodeRef::Real(node_id) => {
                let node = tree.get_node(node_id).unwrap().unwrap();
                let result = node.search(key);
                let dense_key = node.extract_dense_partial_key(key);
                eprintln!("  [depth {}] Real Node: entries={}, span={}, search_index={}, dense_key=0x{:08x}",
                    depth, node.len(), node.span(), result.index, dense_key);

                // Print ALL sparse keys to understand the problem
                eprintln!("    --- All entries in this node ---");
                for i in 0..node.len() {
                    let sk = node.sparse_partial_keys[i];
                    let matches = (dense_key & sk) == sk;
                    let marker = if i == result.index { " <-- SELECTED" } else if matches { " (also matches)" } else { "" };
                    eprintln!("    [{}] sparse=0x{:08x}, child={:?}{}", i, sk, node.children[i], marker);
                }
                eprintln!("    --------------------------------");

                let child = node.children[result.index];
                eprintln!("    -> Following child: {:?}", child);
                current_ref = child;
            }
            NodeRef::Temp(tid) => {
                if tree.is_temp_leaf(*tid) {
                    if let Some(leaf) = tree.get_pending_leaf(*tid) {
                        let matches = &leaf.key == key;
                        eprintln!("  [depth {}] Temp Leaf: key matches = {}", depth, matches);
                        if !matches {
                            eprintln!("    leaf.key[0..8]: {:?}", &leaf.key[..8]);
                            eprintln!("    target[0..8]:   {:?}", &key[..8]);
                        }
                    } else {
                        eprintln!("  [depth {}] Temp Leaf: NOT FOUND in pending_leaves!", depth);
                    }
                    break;
                }

                if let Some(node) = tree.get_pending_node(*tid) {
                    let result = node.search(key);
                    let dense_key = node.extract_dense_partial_key(key);
                    eprintln!("  [depth {}] Temp Node (tid={}): entries={}, span={}, search_index={}, dense_key=0x{:08x}",
                        depth, tid, node.len(), node.span(), result.index, dense_key);

                    // Print ALL sparse keys to understand the problem
                    eprintln!("    --- All entries in this node ---");
                    for i in 0..node.len() {
                        let sk = node.sparse_partial_keys[i];
                        let matches = (dense_key & sk) == sk;
                        let marker = if i == result.index { " <-- SELECTED" } else if matches { " (also matches)" } else { "" };
                        eprintln!("    [{}] sparse=0x{:08x}, child={:?}{}", i, sk, node.children[i], marker);
                    }
                    eprintln!("    --------------------------------");

                    // Check if index is valid
                    if result.index >= node.len() {
                        eprintln!("    !!! ERROR: search_index {} >= len {}", result.index, node.len());
                        break;
                    }

                    let child = node.children[result.index];
                    eprintln!("    -> Following child: {:?}", child);
                    current_ref = child;
                } else {
                    eprintln!("  [depth {}] Temp Node (tid={}): NOT FOUND in pending_nodes!", depth, tid);
                    break;
                }
            }
        }
    }
}

/// Nurgle attack simulation result (for HotNurgleAttack command)
/// Note: UnifiedNurgle command uses unified::AttackResult
struct NurgleAttackResult {
    original_depth: usize,
    insertions_to_increase: Option<usize>, // None = failed (hit max_insertions)
}

fn run_hot_nurgle_attack(
    trace_dir: &str,
    group_size: usize,
    warmup_epochs: usize,
    prefix_bits: usize,
    max_insertions: usize,
    sample_size: usize,
    seed: u64,
) {
    use rand::seq::SliceRandom;
    use rand::SeedableRng;

    println!("=== HOT Nurgle Attack Simulation ===\n");
    println!("Configuration:");
    println!("  Trace dir: {}", trace_dir);
    println!("  Group size: {} blocks/epoch", group_size);
    println!("  Warmup epochs: {}", warmup_epochs);
    println!("  Prefix bits to match: {}", prefix_bits);
    println!("  Max insertions per leaf: {}", max_insertions);
    println!("  Sample size: {} (0 = all leaves)", sample_size);
    println!("  Seed: {}", seed);
    println!();

    let loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);

    // Build HOT with warmup data
    let db = Arc::new(kvdb_memorydb::create(1));
    let mut tree: HOTTree<Blake3Hasher> = HOTTree::with_mode(db, 0, HashingMode::Deferred);

    // Load warmup
    let warmup = loader.load_warmup();
    let warmup_count = warmup.len();
    println!("Loading {} warmup entries...", warmup_count);

    let start = Instant::now();
    for (i, (key, _value)) in warmup.iter().enumerate() {
        tree.insert(key, b"v".to_vec()).unwrap();

        if (i + 1) % 100_000 == 0 {
            eprintln!("  Inserted {} keys...", i + 1);
        }
    }
    println!("Warmup init time: {:.2}s\n", start.elapsed().as_secs_f64());

    // Process warmup epochs
    let mut total_keys = warmup_count;
    for (epoch_idx, tasks) in loader.iter_grouped_blocks().enumerate() {
        let epoch = epoch_idx + 1;
        let mut write_count = 0;

        for task in &tasks {
            if let ExperimentTask::Write(key, _value) = task {
                tree.insert(key, b"v".to_vec()).unwrap();
                write_count += 1;
            }
        }

        total_keys += write_count;
        if epoch % 50 == 0 {
            println!("Epoch {}: total {} keys", epoch, total_keys);
        }
    }

    println!("\n=== Warmup Complete ===");
    println!("Total keys: {}\n", total_keys);

    // Commit to get a stable baseline state
    let commit_result = tree.commit_pending().unwrap();
    println!("Committed. root_id = {:?}", commit_result);

    // Verify pending state is clean after commit
    println!("Verifying pending state after commit:");
    println!("  pending_nodes.len() = {}", tree.pending_nodes.len());
    println!("  pending_leaves.len() = {}", tree.pending_leaves.len());
    println!("  real_to_temp.len() = {}", tree.real_to_temp.len());
    println!("  root_ref = {:?}", tree.root_ref);

    // Collect all leaf keys
    println!("\nCollecting leaf keys...");
    let start = Instant::now();
    let leaf_keys = tree.collect_leaf_keys().unwrap();
    println!("Collected {} leaf keys in {:.2}s\n", leaf_keys.len(), start.elapsed().as_secs_f64());

    // Sample leaves if needed
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
    let target_leaves: Vec<[u8; 32]> = if sample_size > 0 && sample_size < leaf_keys.len() {
        leaf_keys.choose_multiple(&mut rng, sample_size).cloned().collect()
    } else {
        leaf_keys
    };

    println!("Testing {} leaves for depth increase...\n", target_leaves.len());

    // Run attack simulation
    let mut results: Vec<NurgleAttackResult> = Vec::with_capacity(target_leaves.len());
    let start = Instant::now();

    for (leaf_idx, leaf_key) in target_leaves.iter().enumerate() {
        // Get original depth
        let original_depth = match tree.path_analysis(leaf_key).unwrap() {
            Some(path) => path.len(),
            None => {
                eprintln!("Warning: leaf key not found, skipping");
                continue;
            }
        };

        // Save original state (after commit, root_ref should be Real)
        let saved_root_ref = tree.save_root_ref();

        // Attack: insert keys matching prefix until depth increases
        let mut insertions = 0;
        let mut success = false;

        for _ in 0..max_insertions {
            // Generate a key matching the prefix
            let attack_key = generate_prefix_matching_key(leaf_key, prefix_bits, &mut rng);

            // Skip if key already exists (unlikely but possible)
            if tree.path_analysis(&attack_key).unwrap().is_some() {
                continue;
            }

            // Insert the attack key
            tree.insert(&attack_key, b"v".to_vec()).unwrap();
            insertions += 1;

            // Check if depth increased
            let new_depth = match tree.path_analysis(leaf_key) {
                Ok(Some(path)) => path.len(),
                Ok(None) => {
                    // This shouldn't happen - the original key should still exist
                    eprintln!("\n!!! ERROR: original key disappeared after insert !!!");
                    eprintln!("  leaf_key: {:?}", &leaf_key[..8]);
                    eprintln!("  attack_key: {:?}", &attack_key[..8]);
                    eprintln!("  insertions so far: {}", insertions);
                    eprintln!("  root_ref: {:?}", tree.root_ref);
                    eprintln!("  pending_nodes: {}", tree.pending_nodes.len());
                    eprintln!("  pending_leaves: {}", tree.pending_leaves.len());

                    // Try to verify: can we find the attack key?
                    match tree.path_analysis(&attack_key) {
                        Ok(Some(path)) => {
                            eprintln!("  attack_key exists: YES (depth={})", path.len());
                        }
                        Ok(None) => eprintln!("  attack_key exists: NO"),
                        Err(e) => eprintln!("  attack_key check error: {:?}", e),
                    }

                    // Compare keys bit by bit
                    eprintln!("  Key comparison (first 8 bytes):");
                    eprintln!("    leaf_key:   {:08b} {:08b} {:08b} {:08b} {:08b} {:08b} {:08b} {:08b}",
                        leaf_key[0], leaf_key[1], leaf_key[2], leaf_key[3],
                        leaf_key[4], leaf_key[5], leaf_key[6], leaf_key[7]);
                    eprintln!("    attack_key: {:08b} {:08b} {:08b} {:08b} {:08b} {:08b} {:08b} {:08b}",
                        attack_key[0], attack_key[1], attack_key[2], attack_key[3],
                        attack_key[4], attack_key[5], attack_key[6], attack_key[7]);

                    // Count differing bits
                    let mut diff_bits = 0;
                    let mut first_diff_bit = None;
                    for i in 0..32 {
                        for b in 0..8 {
                            let bit_pos = i * 8 + b;
                            let leaf_bit = (leaf_key[i] >> (7 - b)) & 1;
                            let attack_bit = (attack_key[i] >> (7 - b)) & 1;
                            if leaf_bit != attack_bit {
                                diff_bits += 1;
                                if first_diff_bit.is_none() {
                                    first_diff_bit = Some(bit_pos);
                                }
                            }
                        }
                    }
                    eprintln!("  Differing bits: {}, first diff at bit {}", diff_bits, first_diff_bit.unwrap_or(999));
                    eprintln!("  prefix_bits = {} (first {} bits should match)", prefix_bits, prefix_bits);

                    // CRITICAL: Check if the leaf is actually in the tree by collecting all leaves
                    eprintln!("  Collecting all leaves to verify...");
                    let all_current_leaves = tree.collect_leaf_keys().unwrap();
                    let found = all_current_leaves.iter().any(|k| k == leaf_key);
                    eprintln!("  leaf_key found in tree via collect_leaf_keys: {}", found);
                    eprintln!("  Total leaves in tree: {}", all_current_leaves.len());

                    // Detailed path tracing for debugging
                    eprintln!("\n  === Detailed path_analysis trace ===");
                    debug_path_analysis(&tree, leaf_key);

                    break;
                }
                Err(e) => {
                    eprintln!("\n!!! ERROR: path_analysis returned error: {:?}", e);
                    eprintln!("  leaf_key: {:?}", &leaf_key[..8]);
                    eprintln!("  insertions so far: {}", insertions);
                    break;
                }
            };

            if new_depth > original_depth {
                success = true;
                break;
            }
        }

        // Record result
        results.push(NurgleAttackResult {
            original_depth,
            insertions_to_increase: if success { Some(insertions) } else { None },
        });

        // Restore tree state
        tree.clear_pending_state();
        tree.restore_root_ref(saved_root_ref);

        // Progress report
        if (leaf_idx + 1) % 100 == 0 || leaf_idx + 1 == target_leaves.len() {
            let elapsed = start.elapsed().as_secs_f64();
            let rate = (leaf_idx + 1) as f64 / elapsed;
            eprintln!(
                "  Progress: {}/{} leaves ({:.1}/s), elapsed: {:.1}s",
                leaf_idx + 1,
                target_leaves.len(),
                rate,
                elapsed
            );
        }
    }

    // Print results
    println!("\n=== Nurgle Attack Results ===\n");

    let successful: Vec<_> = results.iter().filter(|r| r.insertions_to_increase.is_some()).collect();
    let failed: Vec<_> = results.iter().filter(|r| r.insertions_to_increase.is_none()).collect();

    println!("Successful depth increases: {} / {} ({:.1}%)",
        successful.len(),
        results.len(),
        100.0 * successful.len() as f64 / results.len() as f64
    );
    println!("Failed (hit max_insertions={}): {}\n", max_insertions, failed.len());

    if !successful.is_empty() {
        let insertion_counts: Vec<usize> = successful.iter()
            .filter_map(|r| r.insertions_to_increase)
            .collect();

        let min_ins = *insertion_counts.iter().min().unwrap();
        let max_ins = *insertion_counts.iter().max().unwrap();
        let sum: usize = insertion_counts.iter().sum();
        let avg = sum as f64 / insertion_counts.len() as f64;

        let mut sorted = insertion_counts.clone();
        sorted.sort();
        let median = sorted[sorted.len() / 2];
        let p90 = sorted[(sorted.len() as f64 * 0.9) as usize];
        let p99 = sorted[(sorted.len() as f64 * 0.99).min(sorted.len() as f64 - 1.0) as usize];

        println!("Insertions to increase depth:");
        println!("  Min: {}", min_ins);
        println!("  Max: {}", max_ins);
        println!("  Avg: {:.2}", avg);
        println!("  Median: {}", median);
        println!("  P90: {}", p90);
        println!("  P99: {}", p99);

        // Distribution by original depth
        println!("\nBy original depth:");
        let mut depth_groups: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
        for r in &successful {
            if let Some(ins) = r.insertions_to_increase {
                depth_groups.entry(r.original_depth).or_default().push(ins);
            }
        }
        let mut depths: Vec<_> = depth_groups.keys().cloned().collect();
        depths.sort();
        for depth in depths {
            let ins_list = &depth_groups[&depth];
            let avg_ins = ins_list.iter().sum::<usize>() as f64 / ins_list.len() as f64;
            println!("  depth={}: {} leaves, avg={:.1} insertions", depth, ins_list.len(), avg_ins);
        }

        // Histogram
        println!("\nInsertion count histogram:");
        let buckets = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000];
        let mut prev = 0;
        for &bucket in &buckets {
            let count = insertion_counts.iter().filter(|&&x| x > prev && x <= bucket).count();
            if count > 0 {
                let bar_len = count * 50 / insertion_counts.len().max(1);
                let bar: String = "█".repeat(bar_len);
                println!("  {:>5}-{:<5}: {:>5} ({:>5.1}%) {}", prev + 1, bucket, count,
                    100.0 * count as f64 / insertion_counts.len() as f64, bar);
            }
            prev = bucket;
        }
        if insertion_counts.iter().any(|&x| x > 10000) {
            let count = insertion_counts.iter().filter(|&&x| x > 10000).count();
            println!("  >10000: {} ({:.1}%)", count, 100.0 * count as f64 / insertion_counts.len() as f64);
        }
    }

    println!("\nTotal time: {:.2}s", start.elapsed().as_secs_f64());
}

fn run_hot_root_structure(trace_dir: &str, group_size: usize, warmup_epochs: usize) {
    println!("=== HOT Root Node BiNode Structure ===\n");
    println!("Trace dir: {}", trace_dir);
    println!("Group size: {} blocks/epoch", group_size);
    println!("Warmup epochs: {}\n", warmup_epochs);

    let loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);

    // Build HOT
    let db = Arc::new(kvdb_memorydb::create(1));
    let mut tree: HOTTree<Blake3Hasher> = HOTTree::with_mode(db, 0, HashingMode::Deferred);

    // Load warmup
    let warmup = loader.load_warmup();
    let warmup_count = warmup.len();
    println!("Loading {} warmup entries...", warmup_count);

    let start = Instant::now();
    for (i, (key, _value)) in warmup.iter().enumerate() {
        tree.insert(key, b"v".to_vec()).unwrap();

        if (i + 1) % 100_000 == 0 {
            eprintln!("  Inserted {} keys...", i + 1);
        }
    }
    println!("Warmup init time: {:.2}s\n", start.elapsed().as_secs_f64());

    // Process epochs
    let mut total_keys = warmup_count;
    for (epoch_idx, tasks) in loader.iter_grouped_blocks().enumerate() {
        let epoch = epoch_idx + 1;
        let mut write_count = 0;

        for task in &tasks {
            if let ExperimentTask::Write(key, _value) = task {
                tree.insert(key, b"v".to_vec()).unwrap();
                write_count += 1;
            }
        }

        total_keys += write_count;
        println!("Epoch {}: +{} writes, total {} keys", epoch, write_count, total_keys);
    }

    println!("\n=== Root Node Structure ===\n");

    // Get and print root node structure
    match tree.get_root_node() {
        Ok(Some(root)) => {
            root.print_binode_structure();
        }
        Ok(None) => {
            println!("Tree is empty or root is a leaf.");
        }
        Err(e) => {
            eprintln!("Error getting root node: {:?}", e);
        }
    }

    // Check for height gaps
    if let Err(e) = tree.print_root_children_heights() {
        eprintln!("Error checking height gaps: {:?}", e);
    }

    // Print second level node structures (skip detailed output)
    // if let Err(e) = tree.print_second_level_structure() {
    //     eprintln!("Error printing second level: {:?}", e);
    // }

    // Print third level statistics (skip for now)
    // if let Err(e) = tree.print_third_level_stats() {
    //     eprintln!("Error printing third level stats: {:?}", e);
    // }

    // Analyze h=1 nodes (attack surface)
    if let Err(e) = tree.analyze_h1_nodes() {
        eprintln!("Error analyzing h=1 nodes: {:?}", e);
    }

    // Analyze pushdown opportunities
    println!("\n=== Leaf Pushdown Analysis ===\n");
    match tree.analyze_structure(32) {
        Ok(result) => {
            println!("Total keys: {}", result.total_keys);
            println!("Total internal nodes: {}", result.total_nodes);
            println!("Nodes with h > 1: {}", result.internal_nodes_h_gt_1);
            println!("\nPushdown vulnerable leaves: {}", result.pushdown_vulnerable_count);
            println!("  (leaves in nodes with h > 1, can trigger pushdown on collision)");

            if !result.pushdown_container_height_dist.is_empty() {
                println!("\nPushdown container height distribution:");
                let mut heights: Vec<_> = result.pushdown_container_height_dist.iter().collect();
                heights.sort_by_key(|(h, _)| *h);
                for (h, count) in heights {
                    println!("  h={}: {} leaves", h, count);
                }
            }

            // Height gap distribution
            println!("\nHeight gap (g*) distribution:");
            let mut gaps: Vec<_> = result.gap_position_distribution.iter().collect();
            gaps.sort_by_key(|(g, _)| *g);
            for (g, count) in gaps {
                if *g == 0 {
                    println!("  g*=0 (no gap): {} paths", count);
                } else {
                    println!("  g*={}: {} paths (gap at position {})", g, count, g);
                }
            }
        }
        Err(e) => {
            eprintln!("Error analyzing structure: {:?}", e);
        }
    }
}

// ========== LVMT Smart Attack ==========

fn run_lvmt_smart_attack_cli(
    trace_dir: &str,
    group_size: usize,
    warmup_epochs: usize,
    max_insertions: usize,
    prefix_bits: usize,
    seed: u64,
    pp_dir: &str,
    commit: bool,
) {
    println!("=== LVMT Smart Nurgle Attack ===\n");
    println!("Configuration:");
    println!("  Trace dir: {}", trace_dir);
    println!("  Group size: {} blocks/epoch", group_size);
    println!("  Warmup epochs: {}", warmup_epochs);
    println!("  Max insertions: {}", max_insertions);
    println!("  Prefix bits: {}", prefix_bits);
    println!("  Seed: {}", seed);
    println!("  pp dir: {}", pp_dir);
    println!("  Commit: {}", commit);
    println!();

    // Check pp directory
    let pp_path = std::path::Path::new(pp_dir);
    if !pp_path.exists() {
        eprintln!("ERROR: LVMT pp directory '{}' does not exist.", pp_dir);
        return;
    }

    // Load trace data
    let loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);
    let warmup = loader.load_warmup();
    let warmup_count = warmup.len();
    println!("Loaded {} warmup init entries\n", warmup_count);

    // Initialize LVMT
    let backend = Arc::new(kvdb_memorydb::create(NUM_COLS));
    let pp = cached_pp(pp_dir);
    let lvmt = LvmtDB::new(backend, pp, true, None);
    let mut wrapper = LvmtWrapper::new(lvmt);

    println!("Loading warmup init data into LVMT...");
    let start = Instant::now();
    for (i, (key, _value)) in warmup.iter().enumerate() {
        wrapper.insert(key, b"v".to_vec()).unwrap();
        if (i + 1) % 100_000 == 0 {
            eprintln!("  LVMT: Inserted {} init keys...", i + 1);
        }
    }
    wrapper.commit();
    println!("LVMT init time: {:.2}s", start.elapsed().as_secs_f64());

    // Process warmup epochs
    let mut total_keys = warmup_count;
    let epoch_loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);
    for (epoch_idx, tasks) in epoch_loader.iter_grouped_blocks().enumerate() {
        let epoch = epoch_idx + 1;
        let mut write_count = 0;

        for task in &tasks {
            if let ExperimentTask::Write(key, _value) = task {
                wrapper.insert(key, b"v".to_vec()).unwrap();
                write_count += 1;
            }
        }
        wrapper.commit();

        total_keys += write_count;
        if epoch % 50 == 0 || epoch == warmup_epochs {
            println!("LVMT epoch {}: total {} keys", epoch, total_keys);
        }
    }

    println!("\nLVMT warmup complete. Total keys: {}", total_keys);
    println!("LVMT DEPTHS: {} bits per level\n", LvmtDB::depths());

    // Run smart attack
    let config = LvmtSmartAttackConfig {
        max_insertions,
        prefix_bits,
        seed,
        commit,
    };

    println!("Running LVMT smart attack...\n");
    let attack_start = Instant::now();
    let result = run_lvmt_smart_attack(&mut wrapper, &config);
    println!("Attack time: {:.2}s\n", attack_start.elapsed().as_secs_f64());

    // Print results
    print_smart_attack_results(&result, &config);

    println!("\nTotal time: {:.2}s", start.elapsed().as_secs_f64());
}

// ========== Unified Nurgle Attack ==========

fn run_unified_nurgle(
    trace_dir: &str,
    group_size: usize,
    warmup_epochs: usize,
    prefix_bits: usize,
    block_gas_limit: u64,
    sample_size: usize,
    seed: u64,
    _output_csv: Option<&str>,
    pp_dir: &str,
    skip_lvmt: bool,
) {
    let max_insertions = (block_gas_limit / 20_000) as usize;

    println!("=== Unified Nurgle Attack ===\n");
    println!("Configuration:");
    println!("  Trace dir: {}", trace_dir);
    println!("  Group size: {} blocks/epoch", group_size);
    println!("  Warmup epochs: {}", warmup_epochs);
    println!("  Prefix bits: {}", prefix_bits);
    println!("  Block gas limit: {} ({:.1}M gas)", block_gas_limit, block_gas_limit as f64 / 1_000_000.0);
    println!("  Max insertions: {}", max_insertions);
    println!("  Sample size: {}", sample_size);
    println!("  Seed: {}", seed);
    println!("  LVMT pp dir: {}", pp_dir);
    println!("  Skip LVMT: {}", skip_lvmt);
    println!();

    // Create trace loader
    let loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);

    // Load warmup data
    let warmup = loader.load_warmup();
    let warmup_count = warmup.len();
    println!("Loaded {} warmup init entries\n", warmup_count);

    // ========== HOT ==========
    // NOTE: HOT has not been successfully attacked under the known framework,
    // but we still run the attack to show 0% success rate as evidence.
    println!("=== Initializing HOT ===\n");
    let hot_tempdir = TempDir::new("nurgle_hot_rocksdb").expect("Failed to create temp dir for HOT");
    {
        let db = {
            let mut db_config = DatabaseConfig::with_columns(1);
            db_config.memory_budget = Some(256); // 256 MB block cache
            db_config.compaction = CompactionProfile::auto(hot_tempdir.path());
            db_config.disable_wal = false;
            Arc::new(RocksDB::open(&db_config, hot_tempdir.path().to_str().unwrap()).expect("Failed to open HOT RocksDB"))
        };
        let mut tree: HOTTree<Blake3Hasher> = HOTTree::with_mode(db, 0, HashingMode::Deferred);

        println!("Loading warmup init data into HOT...");
        let start = Instant::now();
        for (i, (key, _value)) in warmup.iter().enumerate() {
            tree.insert(key, b"v".to_vec()).unwrap();
            if (i + 1) % 100_000 == 0 {
                eprintln!("  HOT: Inserted {} init keys...", i + 1);
            }
        }
        println!("HOT init time: {:.2}s", start.elapsed().as_secs_f64());

        // Process warmup epochs
        let mut total_keys = warmup_count;
        let epoch_loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);
        for (epoch_idx, tasks) in epoch_loader.iter_grouped_blocks().enumerate() {
            let epoch = epoch_idx + 1;
            let mut write_count = 0;

            for task in &tasks {
                if let ExperimentTask::Write(key, _value) = task {
                    tree.insert(key, b"v".to_vec()).unwrap();
                    write_count += 1;
                }
            }

            total_keys += write_count;
            if epoch % 50 == 0 || epoch == warmup_epochs {
                println!("HOT epoch {}: total {} keys", epoch, total_keys);
            }
        }

        // Commit to get stable baseline state
        let _ = tree.commit_pending();
        println!("HOT warmup complete. Total keys: {}\n", total_keys);

        // Run attack on HOT (expected 0% success rate)
        println!("Running attack on HOT...");
        let hot_config = UnifiedNurgleConfig::with_gas_limit(prefix_bits, block_gas_limit, sample_size, seed);
        let mut wrapper = HotWrapper::new(tree);
        let hot_results = run_attack_on_target(&mut wrapper, &hot_config);
        print_structure_results(&hot_results, max_insertions);
    }

    // ========== MPT (Round-Robin Attack) ==========
    println!("=== Initializing MPT ===\n");
    // Use RocksDB to avoid OOM on large experiments
    let mpt_tempdir = TempDir::new("nurgle_mpt_rocksdb").expect("Failed to create temp dir for MPT");
    {
        let mut mpt = MptExperimentWrapper::new_with_rocksdb(mpt_tempdir.path().to_str().unwrap());

        println!("Loading warmup init data into MPT...");
        let start = Instant::now();
        for (i, (key, _value)) in warmup.iter().enumerate() {
            let mut key_arr = [0u8; 32];
            key_arr.copy_from_slice(key);
            mpt.insert_key(&key_arr, b"v".to_vec());
            if (i + 1) % 100_000 == 0 {
                eprintln!("  MPT: Inserted {} init keys...", i + 1);
            }
        }
        MptDepthCollector::commit(&mut mpt);
        println!("MPT init time: {:.2}s", start.elapsed().as_secs_f64());

        // Process warmup epochs
        let mut total_keys = warmup_count;
        let epoch_loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);
        for (epoch_idx, tasks) in epoch_loader.iter_grouped_blocks().enumerate() {
            let epoch = epoch_idx + 1;
            let mut write_count = 0;

            for task in &tasks {
                if let ExperimentTask::Write(key, _value) = task {
                    let mut key_arr = [0u8; 32];
                    key_arr.copy_from_slice(key);
                    mpt.insert_key(&key_arr, b"v".to_vec());
                    write_count += 1;
                }
            }
            MptDepthCollector::commit(&mut mpt);

            total_keys += write_count;
            if epoch % 50 == 0 || epoch == warmup_epochs {
                println!("MPT epoch {}: total {} keys", epoch, total_keys);
            }
        }

        println!("MPT warmup complete. Total keys: {}\n", total_keys);

        // Run round-robin attack on sample keys
        println!("Running MPT round-robin attack on {} sample keys...", sample_size);
        let config = UnifiedNurgleConfig::with_gas_limit(prefix_bits, block_gas_limit, sample_size, seed);
        let mpt_result = run_mpt_round_robin_attack(&mut mpt, &config);
        print_mpt_round_robin_results(&mpt_result);
    }

    // ========== LVMT (Smart Attack) ==========
    if !skip_lvmt {
        println!("\n=== Initializing LVMT ===\n");

        // Check if pp directory exists
        let pp_path = std::path::Path::new(pp_dir);
        if !pp_path.exists() {
            eprintln!("WARNING: LVMT pp directory '{}' does not exist. Skipping LVMT.", pp_dir);
            eprintln!("         Use --skip-lvmt to suppress this warning.");
        } else {
            let backend = Arc::new(kvdb_memorydb::create(NUM_COLS));
            let pp = cached_pp(pp_dir);
            let lvmt = LvmtDB::new(backend, pp, true, None);
            let mut wrapper = LvmtWrapper::new(lvmt);

            println!("Loading warmup init data into LVMT...");
            let start = Instant::now();
            for (i, (key, _value)) in warmup.iter().enumerate() {
                wrapper.insert(key, b"v".to_vec()).unwrap();
                if (i + 1) % 100_000 == 0 {
                    eprintln!("  LVMT: Inserted {} init keys...", i + 1);
                }
            }
            wrapper.commit();
            println!("LVMT init time: {:.2}s", start.elapsed().as_secs_f64());

            // Process warmup epochs
            let mut total_keys = warmup_count;
            let epoch_loader = RealTraceLoader::new(trace_dir, group_size, warmup_epochs);
            for (epoch_idx, tasks) in epoch_loader.iter_grouped_blocks().enumerate() {
                let epoch = epoch_idx + 1;
                let mut write_count = 0;

                for task in &tasks {
                    if let ExperimentTask::Write(key, _value) = task {
                        wrapper.insert(key, b"v".to_vec()).unwrap();
                        write_count += 1;
                    }
                }
                wrapper.commit();

                total_keys += write_count;
                if epoch % 50 == 0 || epoch == warmup_epochs {
                    println!("LVMT epoch {}: total {} keys", epoch, total_keys);
                }
            }

            println!("LVMT warmup complete. Total keys: {}\n", total_keys);
            println!("LVMT DEPTHS: {} bits per level\n", LvmtDB::depths());

            // Run LVMT smart attack (focuses on whole tree avg/max depth)
            println!("Running LVMT smart attack...");
            let lvmt_config = LvmtSmartAttackConfig {
                max_insertions,
                prefix_bits,
                seed,
                commit: true,
            };
            let attack_start = Instant::now();
            let lvmt_result = run_lvmt_smart_attack(&mut wrapper, &lvmt_config);
            println!("Attack time: {:.2}s\n", attack_start.elapsed().as_secs_f64());

            // Print LVMT smart attack results
            print_smart_attack_results(&lvmt_result, &lvmt_config);
        }
    } else {
        println!("\n=== Skipping LVMT (--skip-lvmt flag set) ===\n");
    }

    println!("\n=== Unified Nurgle Attack Complete ===");
}
