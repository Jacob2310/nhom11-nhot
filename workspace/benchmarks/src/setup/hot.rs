//! HOT Setup module
//!
//! Provides setup logic for HOT tree.

use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::collections::HashSet;
use std::sync::Arc;

use authdb::AuthDB;
use persistent_hot::hash::Hasher;
use persistent_hot::node::NodeId;
use persistent_hot::tree::{HashingMode, HOTTree};

use crate::trace::{ExperimentTask, TraceBlockLoader, TraceConfig};
use crate::{DEFAULT_VALUE_SIZE, PROOF_SAMPLE_SIZE, SEED};

/// HOT Setup structure
pub struct HOTSetup<H: Hasher> {
    pub tree: HOTTree<H>,
    pub keys: Vec<[u8; 32]>,
    pub root_id: NodeId,
    pub avg_depth: f64,
    pub non_existing_keys: Vec<[u8; 32]>,
}

/// Setup HOT tree with random data
pub fn setup_hot<H: Hasher + 'static>(num_keys: usize) -> HOTSetup<H> {
    let mut rng = ChaCha8Rng::seed_from_u64(SEED);
    let db = Arc::new(kvdb_memorydb::create(2));
    let mut tree = HOTTree::<H>::with_mode(db, 0, HashingMode::Deferred);

    let mut keys = Vec::with_capacity(num_keys);
    for _ in 0..num_keys {
        let mut key = [0u8; 32];
        rng.fill(&mut key);
        let mut value = vec![0u8; DEFAULT_VALUE_SIZE];
        rng.fill(&mut value[..]);
        keys.push(key);
        tree.insert(&key, value).unwrap();
    }

    tree.commit(0).unwrap();
    let root_id = tree.root_id().unwrap().clone();

    // Sort keys for range queries (same as setup_hot_trace)
    keys.sort();

    // Calculate average depth
    let sample_size = std::cmp::min(100, num_keys);
    let avg_depth = if sample_size == 0 {
        0.0
    } else {
        let total_depth: usize = keys
            .iter()
            .take(sample_size)
            .filter_map(|k| tree.prove(k).ok().flatten())
            .map(|p| p.path.len())
            .sum();
        total_depth as f64 / sample_size as f64
    };

    // Generate non-existing keys
    let mut non_existing_keys = Vec::with_capacity(PROOF_SAMPLE_SIZE);
    let mut attempts = 0;
    while non_existing_keys.len() < PROOF_SAMPLE_SIZE && attempts < num_keys * 10 {
        let mut key = [0u8; 32];
        rng.fill(&mut key);
        if tree.get(key.to_vec()).is_none() {
            non_existing_keys.push(key);
        }
        attempts += 1;
    }

    HOTSetup {
        tree,
        keys,
        root_id,
        avg_depth,
        non_existing_keys,
    }
}

/// Setup HOT tree with trace data
pub fn setup_hot_trace<H: Hasher + 'static>(config: &TraceConfig) -> Option<HOTSetup<H>> {
    let db = Arc::new(kvdb_memorydb::create(2));
    let mut tree = HOTTree::<H>::with_mode(db, 0, HashingMode::Deferred);
    let mut keys_set = HashSet::new();
    let mut keys = Vec::new();
    let mut rng = ChaCha8Rng::seed_from_u64(SEED);

    let mut loader = TraceBlockLoader::new(&config.trace_dir);

    println!(
        "   Loading {} warmup epochs (waiting for data)...",
        config.warmup_epochs
    );

    let mut epoch_idx = 0u64;
    let mut total_blocks_processed = 0usize;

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
                            if keys_set.insert(key) {
                                keys.push(key);
                            }
                            tree.insert(&key, value).unwrap();
                        }
                    }
                    total_blocks_processed += 1;
                } else {
                    break;
                }
            }

            // Commit after each epoch
            tree.commit(epoch_idx).unwrap();
            epoch_idx += 1;

            if epoch_idx % 10 == 0 {
                println!(
                    "   Epoch {}/{}, keys: {}, blocks: {}",
                    epoch_idx, config.warmup_epochs, keys.len(), total_blocks_processed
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
        "   Trace loaded: {} keys after {} epochs ({} blocks)",
        keys.len(),
        epoch_idx,
        total_blocks_processed
    );
    let root_id = tree.root_id()?.clone();

    // Sort keys for range queries
    keys.sort();

    // Calculate average depth
    let sample_size = std::cmp::min(100, keys.len());
    let successful_proofs: Vec<_> = keys
        .iter()
        .take(sample_size)
        .filter_map(|k| tree.prove(k).ok().flatten())
        .collect();
    let avg_depth = if successful_proofs.is_empty() {
        0.0
    } else {
        successful_proofs.iter().map(|p| p.path.len()).sum::<usize>() as f64
            / successful_proofs.len() as f64
    };

    // Generate non-existing keys
    let mut non_existing_keys = Vec::with_capacity(PROOF_SAMPLE_SIZE);
    let mut attempts = 0;
    while non_existing_keys.len() < PROOF_SAMPLE_SIZE && attempts < keys.len() * 10 {
        let mut key = [0u8; 32];
        rng.fill(&mut key);
        if tree.get(key.to_vec()).is_none() {
            non_existing_keys.push(key);
        }
        attempts += 1;
    }

    Some(HOTSetup {
        tree,
        keys,
        root_id,
        avg_depth,
        non_existing_keys,
    })
}
