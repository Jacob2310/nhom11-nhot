//! LVMT Setup module
//!
//! Provides setup logic for LVMT database.

use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ethereum_types::H256;
use lvmt_db::crypto::{AMTParams, Pairing};
use lvmt_db::lvmt_db::{cached_pp, NUM_COLS};
use lvmt_db::{Key, LvmtDB};

use crate::trace::{ExperimentTask, TraceBlockLoader, TraceConfig};
use crate::{DEFAULT_VALUE_SIZE, SEED};

/// LVMT Setup structure
pub struct LVMTSetup {
    pub db: LvmtDB,
    pub keys: Vec<Key>,
    pub epoch_roots: HashMap<u64, H256>,
    pub pp: Arc<AMTParams<Pairing>>,
    pub avg_depth: f64,
    /// Keys at maximum depth (for worst-case testing)
    pub keys_at_max_depth: Vec<Key>,
    /// Maximum depth
    pub max_depth: usize,
}

/// Setup LVMT database with random data
pub fn setup_lvmt(num_keys: usize) -> LVMTSetup {
    let mut rng = ChaCha8Rng::seed_from_u64(SEED);

    let backend = lvmt_db::storage::test_kvdb(NUM_COLS);

    // Use cached_pp and warm the quotient cache for faster commits
    let pp = cached_pp("./pp");
    pp.warm_quotient();

    let mut db = LvmtDB::new(backend, pp.clone(), false, Some((0, 0)));

    let mut keys = Vec::with_capacity(num_keys);
    let mut epoch_roots = HashMap::new();

    // Batch insert all keys
    for _ in 0..num_keys {
        let mut key_bytes = vec![0u8; 32];
        rng.fill(&mut key_bytes[..]);
        let key = Key(key_bytes);

        let mut value = vec![0u8; DEFAULT_VALUE_SIZE];
        rng.fill(&mut value[..]);

        keys.push(key.clone());
        db.set(&key, value.into());
    }

    // Single commit
    let (_, epoch_root) = db.commit(0).unwrap();
    epoch_roots.insert(0, epoch_root);

    // Calculate average depth
    let sample_size = std::cmp::min(100, num_keys);
    let avg_depth = if sample_size == 0 {
        0.0
    } else {
        let total_depth: usize = keys
            .iter()
            .take(sample_size)
            .map(|k| db.prove(k).unwrap().1.len())
            .sum();
        total_depth as f64 / sample_size as f64
    };

    // Collect keys at max depth
    let (max_depth, keys_at_max_depth) = db.collect_keys_at_max_depth();

    LVMTSetup {
        db,
        keys,
        epoch_roots,
        pp,
        avg_depth,
        keys_at_max_depth,
        max_depth,
    }
}

/// Setup LVMT with trace data
///
/// Note: LVMT trace setup takes longer time because each epoch requires commit
pub fn setup_lvmt_trace(config: &TraceConfig) -> Option<LVMTSetup> {
    let backend = lvmt_db::storage::test_kvdb(NUM_COLS);

    // Use cached_pp and warm the quotient cache for faster commits
    let pp = cached_pp("./pp");
    pp.warm_quotient();

    let mut db = LvmtDB::new(backend, pp.clone(), false, Some((0, 0)));

    let mut keys_set = HashSet::new();
    let mut keys = Vec::new();
    let mut epoch_roots = HashMap::new();

    let mut loader = TraceBlockLoader::new(&config.trace_dir);

    println!(
        "   Loading {} warmup epochs...",
        config.warmup_epochs
    );

    let mut epoch_idx = 0u64;

    // Loop to consume all batches until warmup_epochs is satisfied
    while (epoch_idx as usize) < config.warmup_epochs {
        // Get next batch of blocks
        let all_blocks = match loader.next_batch() {
            Some(groups) => groups,
            None => {
                if epoch_idx == 0 {
                    println!("   ERROR: Could not load trace data");
                    return None;
                }
                // Data exhausted, use already loaded data
                println!("   Trace data exhausted at epoch {}", epoch_idx);
                break;
            }
        };

        if epoch_idx == 0 {
            println!("   First batch loaded, {} block groups", all_blocks.len());
        }

        // Process this batch of blocks
        let mut block_iter = all_blocks.into_iter().peekable();

        while block_iter.peek().is_some() && (epoch_idx as usize) < config.warmup_epochs {
            // Process group_size blocks per epoch
            for _ in 0..config.group_size {
                if let Some(block) = block_iter.next() {
                    for task in block {
                        if let ExperimentTask::Write(key, value) = task {
                            let lvmt_key = Key(key.to_vec());
                            if keys_set.insert(key) {
                                keys.push(lvmt_key.clone());
                            }
                            db.set(&lvmt_key, value.into());
                        }
                    }
                } else {
                    break;
                }
            }

            // Commit after each epoch
            let (_, epoch_root) = db.commit(epoch_idx).unwrap();
            epoch_roots.insert(epoch_idx, epoch_root);
            epoch_idx += 1;

            // Simple progress logging (no expensive operations)
            if epoch_idx % 10 == 0 {
                println!(
                    "   Epoch {}/{}, keys: {}",
                    epoch_idx, config.warmup_epochs, keys.len()
                );
            }
        }
    }

    // Need at least some keys
    if keys.len() < 100 {
        println!(
            "   WARNING: Only {} keys loaded, need at least 100",
            keys.len()
        );
        return None;
    }

    println!(
        "   Trace loaded: {} keys after {} epochs",
        keys.len(),
        epoch_idx
    );

    // Calculate average depth
    let sample_size = std::cmp::min(100, keys.len());
    let successful_proofs: Vec<_> = keys
        .iter()
        .take(sample_size)
        .filter_map(|k| db.prove(k).ok())
        .collect();
    let avg_depth = if successful_proofs.is_empty() {
        0.0
    } else {
        successful_proofs.iter().map(|p| p.1.len()).sum::<usize>() as f64
            / successful_proofs.len() as f64
    };

    // Collect keys at max depth
    let (max_depth, keys_at_max_depth) = db.collect_keys_at_max_depth();

    println!(
        "   Max depth: {}, keys at max depth: {}",
        max_depth,
        keys_at_max_depth.len()
    );

    Some(LVMTSetup {
        db,
        keys,
        epoch_roots,
        pp,
        avg_depth,
        keys_at_max_depth,
        max_depth,
    })
}
