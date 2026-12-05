//! MPT Real-Trace Analysis
//!
//! Analyzes MPT vulnerability evolution over real blockchain traces.

use std::cell::RefCell;
use std::io::Write;
use std::sync::Arc;

use parity_journaldb::{Algorithm, DBHasher};
use patricia_trie_ethereum::RlpNodeCodec;
use trie_db::{NodeCodec, TrieMut};

use crate::common::{ExperimentTask, RealTraceLoader};
use crate::mpt::{MptTraverser, NurgleAnalysisResult};

type TrieDBMut<'db> = trie_db::TrieDBMut<'db, DBHasher, RlpNodeCodec<DBHasher>>;

/// Stats for a single epoch
#[derive(Debug, Clone)]
pub struct EpochStats {
    pub epoch: usize,
    pub total_leaves: usize,
    pub total_branches: usize,
    pub total_extensions: usize,
    pub s1_vulns: usize,
    pub s2_vulns: usize,
    pub s3_vulns: usize,
    pub writes: usize,
}

impl EpochStats {
    fn from_result(epoch: usize, result: &NurgleAnalysisResult, writes: usize) -> Self {
        Self {
            epoch,
            total_leaves: result.total_leaf_nodes,
            total_branches: result.total_branch_nodes,
            total_extensions: result.total_extension_nodes,
            s1_vulns: result.s1_vulnerable.len(),
            s2_vulns: result.s2_vulnerable.len(),
            s3_vulns: result.s3_vulnerable.len(),
            writes,
        }
    }
}

/// Run MPT real-trace analysis
pub fn run_mpt_real_trace(
    trace_dir: &str,
    group_size: usize,
    max_epoch: usize,
    output_csv: Option<&str>,
) {
    println!("=== MPT Real-Trace Vulnerability Analysis ===\n");
    println!("Trace dir: {}", trace_dir);
    println!("Group size: {} blocks/epoch", group_size);
    println!("Max epochs: {}\n", max_epoch);

    let loader = RealTraceLoader::new(trace_dir, group_size, max_epoch);

    // Build in-memory MPT
    let backend = Arc::new(kvdb_memorydb::create(1));
    let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
    let db = Arc::new(RefCell::new(db));

    let mut root = RlpNodeCodec::<DBHasher>::hashed_null_node();

    // Load warmup data
    let warmup = loader.load_warmup();
    let warmup_count = warmup.len();
    println!("Loading {} warmup entries...", warmup_count);

    {
        let mut db_mut = db.borrow_mut();
        let hash_db = db_mut.as_hash_db_mut();
        let mut trie = TrieDBMut::new(hash_db, &mut root);

        for (key, value) in warmup {
            trie.insert(&key, &value).expect("Warmup insert failed");
        }
    }

    println!("Warmup complete.\n");

    // Print header
    println!(
        "{:>6}  {:>8}  {:>8}  {:>10}  {:>8}  {:>8}  {:>8}  {:>8}",
        "Epoch", "Leaves", "Branches", "Extensions", "S1-Vulns", "S2-Vulns", "S3-Vulns", "Writes"
    );
    println!("{}", "-".repeat(78));

    let mut all_stats: Vec<EpochStats> = Vec::new();

    // Iterate epochs
    for (epoch_idx, tasks) in loader.iter_grouped_blocks().enumerate() {
        let epoch = epoch_idx + 1;
        let mut write_count = 0;

        // Apply writes
        {
            let mut db_mut = db.borrow_mut();
            let hash_db = db_mut.as_hash_db_mut();
            let mut trie = TrieDBMut::from_existing(hash_db, &mut root)
                .expect("Trie open failed");

            for task in &tasks {
                if let ExperimentTask::Write(key, value) = task {
                    trie.insert(key, value).expect("Insert failed");
                    write_count += 1;
                }
            }
        }

        // Analyze MPT
        let db_ref = db.borrow();
        let hash_db = db_ref.as_hash_db();
        let mut traverser = MptTraverser::new(hash_db);
        traverser.traverse(&root);
        let result = traverser.into_result();

        let stats = EpochStats::from_result(epoch, &result, write_count);

        println!(
            "{:>6}  {:>8}  {:>8}  {:>10}  {:>8}  {:>8}  {:>8}  {:>8}",
            stats.epoch,
            stats.total_leaves,
            stats.total_branches,
            stats.total_extensions,
            stats.s1_vulns,
            stats.s2_vulns,
            stats.s3_vulns,
            stats.writes
        );

        all_stats.push(stats);
    }

    println!("\n=== Analysis Complete ===");
    println!("Total epochs: {}", all_stats.len());

    // Export CSV if requested
    if let Some(csv_path) = output_csv {
        if let Err(e) = export_epoch_stats_csv(&all_stats, csv_path) {
            eprintln!("Failed to export CSV: {}", e);
        } else {
            println!("Stats exported to: {}", csv_path);
        }
    }
}

fn export_epoch_stats_csv(stats: &[EpochStats], path: &str) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    writeln!(
        file,
        "epoch,leaves,branches,extensions,s1_vulns,s2_vulns,s3_vulns,writes"
    )?;

    for s in stats {
        writeln!(
            file,
            "{},{},{},{},{},{},{},{}",
            s.epoch,
            s.total_leaves,
            s.total_branches,
            s.total_extensions,
            s.s1_vulns,
            s.s2_vulns,
            s.s3_vulns,
            s.writes
        )?;
    }

    Ok(())
}
