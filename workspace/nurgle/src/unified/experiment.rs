//! Unified experiment framework for Nurgle attacks
//!
//! This module provides a unified experiment framework that allows
//! HOT, MPT, and LVMT to share the same attack testing logic.
//!
//! ## Usage
//!
//! ```ignore
//! use nurgle::unified::{UnifiedNurgleConfig, run_attack_on_target, print_results};
//! use nurgle::hot::HotWrapper;
//!
//! let config = UnifiedNurgleConfig::default();
//! let mut hot_wrapper = HotWrapper::new(tree);
//!
//! let results = run_attack_on_target(&mut hot_wrapper, &config);
//! print_results(&results);
//! ```

use std::time::Instant;

use rand::seq::SliceRandom;
use rand::{Rng, RngCore, SeedableRng};

use super::NurgleTarget;

// ============================================================================
// Configuration
// ============================================================================

/// Configuration for unified Nurgle attack experiments
#[derive(Clone, Debug)]
pub struct UnifiedNurgleConfig {
    /// Number of prefix bits to match in attack keys (default: 52)
    pub prefix_bits: usize,
    /// Maximum number of attempts per leaf before giving up.
    /// Note: This is the number of loop iterations, not the number of successful insertions.
    /// Some iterations may be skipped (e.g., when the generated key already exists),
    /// so the actual number of insertions may be lower than this value.
    /// Can be calculated from block_gas_limit / 20000.
    pub max_insertions: usize,
    /// Number of leaves to sample for attack testing
    pub sample_size: usize,
    /// Random seed for reproducibility
    pub seed: u64,
}

impl Default for UnifiedNurgleConfig {
    fn default() -> Self {
        Self {
            prefix_bits: 52,
            max_insertions: 1500, // 30M gas / 20k per insert
            sample_size: 100,
            seed: 42,
        }
    }
}

impl UnifiedNurgleConfig {
    /// Create a new config with specified parameters
    pub fn new(
        prefix_bits: usize,
        max_insertions: usize,
        sample_size: usize,
        seed: u64,
    ) -> Self {
        Self {
            prefix_bits,
            max_insertions,
            sample_size,
            seed,
        }
    }

    /// Create config with max_insertions calculated from block gas limit
    pub fn with_gas_limit(
        prefix_bits: usize,
        block_gas_limit: u64,
        sample_size: usize,
        seed: u64,
    ) -> Self {
        const GAS_PER_INSERT: u64 = 20_000;
        let max_insertions = (block_gas_limit / GAS_PER_INSERT) as usize;
        Self {
            prefix_bits,
            max_insertions,
            sample_size,
            seed,
        }
    }
}

// ============================================================================
// Results
// ============================================================================

/// Result for a single leaf attack
#[derive(Clone, Debug)]
pub struct AttackResult {
    /// Original depth of the target leaf
    pub original_depth: usize,
    /// Number of insertions required to increase depth
    /// None if max_insertions was reached without success
    pub insertions_to_increase: Option<usize>,
    /// Average depth of all keys before attack
    pub avg_depth_before: f64,
    /// Average depth of all keys after attack (before restore)
    pub avg_depth_after: f64,
    /// Tree height (max depth) before attack
    pub tree_height_before: usize,
    /// Tree height (max depth) after attack (before restore)
    pub tree_height_after: usize,
}

impl AttackResult {
    /// Returns true if the attack was successful
    pub fn is_success(&self) -> bool {
        self.insertions_to_increase.is_some()
    }

    /// Returns the change in average depth
    pub fn avg_depth_delta(&self) -> f64 {
        self.avg_depth_after - self.avg_depth_before
    }

    /// Returns the change in tree height
    pub fn tree_height_delta(&self) -> i32 {
        self.tree_height_after as i32 - self.tree_height_before as i32
    }
}

/// Results for a single data structure
#[derive(Clone, Debug)]
pub struct StructureResults {
    /// Name of the data structure (e.g., "HOT", "MPT", "LVMT")
    pub name: String,
    /// Attack results for each sampled leaf
    pub results: Vec<AttackResult>,
    /// Time taken for all attacks (in seconds)
    pub elapsed_seconds: f64,
}

impl StructureResults {
    /// Calculate success rate as a percentage
    pub fn success_rate(&self) -> f64 {
        if self.results.is_empty() {
            return 0.0;
        }
        let successes = self.results.iter().filter(|r| r.is_success()).count();
        100.0 * successes as f64 / self.results.len() as f64
    }

    /// Get insertion counts for successful attacks
    pub fn successful_insertions(&self) -> Vec<usize> {
        self.results
            .iter()
            .filter_map(|r| r.insertions_to_increase)
            .collect()
    }

    /// Calculate statistics for successful attacks
    pub fn stats(&self) -> Option<InsertionStats> {
        let mut sorted = self.successful_insertions();
        if sorted.is_empty() {
            return None;
        }

        sorted.sort();

        let len = sorted.len();
        let min = sorted[0];
        let max = sorted[len - 1];
        let sum: usize = sorted.iter().sum();
        let avg = sum as f64 / len as f64;
        let median = if len % 2 == 0 {
            (sorted[len / 2 - 1] + sorted[len / 2]) / 2
        } else {
            sorted[len / 2]
        };
        let p90 = sorted[((len as f64 * 0.9) as usize).min(len - 1)];
        let p99 = sorted[((len as f64 * 0.99) as usize).min(len - 1)];

        Some(InsertionStats {
            min,
            max,
            avg,
            median,
            p90,
            p99,
        })
    }

    /// Calculate depth statistics (for LVMT which doesn't use attack metrics)
    pub fn depth_stats(&self) -> Option<DepthStats> {
        if self.results.is_empty() {
            return None;
        }

        let mut depths: Vec<usize> = self.results.iter().map(|r| r.original_depth).collect();
        depths.sort();

        let len = depths.len();
        let min = depths[0];
        let max = depths[len - 1];
        let sum: usize = depths.iter().sum();
        let avg = sum as f64 / len as f64;

        Some(DepthStats { min, max, avg })
    }
}

/// Statistics for insertion counts
#[derive(Clone, Debug)]
pub struct InsertionStats {
    pub min: usize,
    pub max: usize,
    pub avg: f64,
    pub median: usize,
    pub p90: usize,
    pub p99: usize,
}

/// Depth statistics for LVMT (which doesn't use attack metrics)
#[derive(Clone, Debug)]
pub struct DepthStats {
    pub min: usize,
    pub max: usize,
    pub avg: f64,
}

/// Combined results for multiple data structures
#[derive(Clone, Debug)]
pub struct UnifiedNurgleResults {
    /// Results for each data structure
    pub structure_results: Vec<StructureResults>,
    /// Configuration used for the experiment
    pub config: UnifiedNurgleConfig,
}

// ============================================================================
// Core Attack Logic
// ============================================================================

/// Collect depth statistics (avg_depth, max_depth) from all keys in a NurgleTarget
///
/// Returns (avg_depth, max_depth/tree_height)
pub fn collect_depth_stats<T: NurgleTarget>(target: &T) -> (f64, usize) {
    let keys = target.collect_leaf_keys();
    if keys.is_empty() {
        return (0.0, 0);
    }

    let mut sum: usize = 0;
    let mut max_depth: usize = 0;
    let mut count: usize = 0;

    for key in &keys {
        if let Some(depth) = target.get_leaf_depth(key) {
            sum += depth;
            max_depth = max_depth.max(depth);
            count += 1;
        }
    }

    if count == 0 {
        return (0.0, 0);
    }

    let avg = sum as f64 / count as f64;
    (avg, max_depth)
}

/// Generate a random key that matches the first `prefix_bits` of the original key
///
/// This is the key function for Nurgle attacks: generating keys that share
/// a common prefix with the target leaf, causing them to collide in the
/// data structure and potentially increasing the target's depth.
pub fn generate_prefix_matching_key(
    original: &[u8; 32],
    prefix_bits: usize,
    rng: &mut rand::rngs::StdRng,
) -> [u8; 32] {
    // Validate prefix_bits to prevent panic (32 bytes * 8 bits = 256 max)
    assert!(
        prefix_bits <= 256,
        "prefix_bits must be <= 256, got {}",
        prefix_bits
    );

    let mut new_key = [0u8; 32];
    let full_bytes = prefix_bits / 8;
    let remaining_bits = prefix_bits % 8;

    // Copy complete bytes
    new_key[..full_bytes].copy_from_slice(&original[..full_bytes]);

    // Handle partial byte
    if remaining_bits > 0 && full_bytes < 32 {
        let mask = 0xFF << (8 - remaining_bits);
        let random_byte: u8 = rng.gen();
        new_key[full_bytes] = (original[full_bytes] & mask) | (random_byte & !mask);
    }

    // Fill remaining bytes with random data
    let start = if remaining_bits > 0 {
        full_bytes + 1
    } else {
        full_bytes
    };
    rng.fill_bytes(&mut new_key[start..]);

    new_key
}

/// Run attack testing on a single NurgleTarget implementation
///
/// This function:
/// 1. Collects all leaf keys from the target
/// 2. Samples `config.sample_size` leaves
/// 3. For each sampled leaf:
///    - Saves the current state
///    - Inserts attack keys until depth increases or max_insertions is reached
///    - Records the result
///    - Restores the state
///
/// # Arguments
///
/// * `target` - The data structure to attack
/// * `config` - Attack configuration
///
/// # Returns
///
/// `StructureResults` containing attack results for each sampled leaf
pub fn run_attack_on_target<T: NurgleTarget>(
    target: &mut T,
    config: &UnifiedNurgleConfig,
) -> StructureResults {
    let name = target.name().to_string();
    let start = Instant::now();

    // Collect all leaf keys
    let leaf_keys = target.collect_leaf_keys();

    if leaf_keys.is_empty() {
        return StructureResults {
            name,
            results: vec![],
            elapsed_seconds: start.elapsed().as_secs_f64(),
        };
    }

    // LVMT: use all keys for depth statistics (no attack needed)
    // HOT/MPT: sample leaves for attack testing
    let is_lvmt = name == "LVMT";

    let mut rng = rand::rngs::StdRng::seed_from_u64(config.seed);
    let target_leaves: Vec<[u8; 32]> = if is_lvmt {
        // LVMT: use all keys for complete depth distribution
        leaf_keys
    } else if config.sample_size > 0 && config.sample_size < leaf_keys.len() {
        // HOT/MPT: sample for attack testing
        leaf_keys
            .choose_multiple(&mut rng, config.sample_size)
            .cloned()
            .collect()
    } else {
        leaf_keys
    };

    let mut results = Vec::with_capacity(target_leaves.len());

    // Collect depth stats ONCE before all attacks (not per-leaf!)
    // This is expensive O(n) operation, so we only do it once
    let (avg_depth_before, tree_height_before) = collect_depth_stats(target);

    // LVMT special handling: skip attack, just collect depth statistics
    // LVMT's depth doesn't increase when new keys are inserted (level is fixed at insert time)

    for (leaf_idx, leaf_key) in target_leaves.iter().enumerate() {
        // Get original depth
        let original_depth = match target.get_leaf_depth(leaf_key) {
            Some(d) => d,
            None => {
                eprintln!(
                    "[{}] Warning: leaf key not found at index {}, skipping",
                    name, leaf_idx
                );
                continue;
            }
        };

        // For LVMT: just record depth, no attack needed
        if is_lvmt {
            // LVMT: use pre-collected stats (no attack, so before = after)
            results.push(AttackResult {
                original_depth,
                insertions_to_increase: None, // N/A for LVMT
                avg_depth_before,
                avg_depth_after: avg_depth_before, // No change for LVMT
                tree_height_before,
                tree_height_after: tree_height_before, // No change for LVMT
            });
        } else {
            // For HOT/MPT: run the attack loop
            let checkpoint = target.save_state();

            let mut insertions = 0;
            let mut success = false;

            for _ in 0..config.max_insertions {
                // Generate attack key
                let attack_key =
                    generate_prefix_matching_key(leaf_key, config.prefix_bits, &mut rng);

                // Skip if key already exists
                if target.contains(&attack_key) {
                    continue;
                }

                // Insert attack key
                if target.insert(&attack_key, b"v".to_vec()).is_err() {
                    continue;
                }
                insertions += 1;

                // Check if depth increased (HOT/MPT can read pending data directly)
                match target.get_leaf_depth(leaf_key) {
                    Some(new_depth) if new_depth > original_depth => {
                        success = true;
                        break;
                    }
                    None => {
                        eprintln!(
                            "[{}] Warning: target key disappeared after {} insertions",
                            name, insertions
                        );
                        break;
                    }
                    _ => {}
                }
            }

            // Record result (use pre-collected before stats, after stats collected at end)
            results.push(AttackResult {
                original_depth,
                insertions_to_increase: if success { Some(insertions) } else { None },
                avg_depth_before,
                avg_depth_after: avg_depth_before, // Will be updated at the end
                tree_height_before,
                tree_height_after: tree_height_before, // Will be updated at the end
            });

            // Restore state
            target.restore_state(checkpoint);
        }

        // Progress report every 10 leaves or at the end
        if (leaf_idx + 1) % 10 == 0 || leaf_idx + 1 == target_leaves.len() {
            let elapsed = start.elapsed().as_secs_f64();
            let rate = (leaf_idx + 1) as f64 / elapsed;
            eprintln!(
                "[{}] Progress: {}/{} leaves ({:.1}/s), elapsed: {:.1}s",
                name,
                leaf_idx + 1,
                target_leaves.len(),
                rate,
                elapsed
            );
        }
    }

    StructureResults {
        name,
        results,
        elapsed_seconds: start.elapsed().as_secs_f64(),
    }
}

// ============================================================================
// Output Functions
// ============================================================================

/// Print results to console in a formatted table
pub fn print_results(results: &UnifiedNurgleResults) {
    println!("\n=== Unified Nurgle Attack Results ===\n");

    // Print configuration
    println!("Configuration:");
    println!("  Prefix bits: {}", results.config.prefix_bits);
    println!(
        "  Max insertions per leaf: {}",
        results.config.max_insertions
    );
    println!("  Sample size: {}", results.config.sample_size);
    println!("  Seed: {}", results.config.seed);
    println!();

    // Print attack results table header (for HOT/MPT)
    println!("Attack Results (HOT/MPT):");
    println!(
        "{:<10} | {:>12} | {:>6} | {:>8} | {:>8} | {:>6} | {:>6} | {:>6}",
        "Structure", "Success Rate", "Min", "Avg", "Median", "P90", "P99", "Max"
    );
    println!("{}", "-".repeat(80));

    // Print each structure's results (except LVMT)
    for sr in &results.structure_results {
        if sr.name == "LVMT" {
            continue; // Skip LVMT, will print separately
        }

        let success_rate = format!("{:.1}%", sr.success_rate());

        if let Some(stats) = sr.stats() {
            println!(
                "{:<10} | {:>12} | {:>6} | {:>8.1} | {:>8} | {:>6} | {:>6} | {:>6}",
                sr.name,
                success_rate,
                stats.min,
                stats.avg,
                stats.median,
                stats.p90,
                stats.p99,
                stats.max
            );
        } else {
            println!(
                "{:<10} | {:>12} | {:>6} | {:>8} | {:>8} | {:>6} | {:>6} | {:>6}",
                sr.name, success_rate, "-", "-", "-", "-", "-", "-"
            );
        }
    }

    println!();

    // Print interpretation for attack results
    println!("Attack Interpretation:");
    println!("  - Lower values = easier to attack = worse security");
    println!("  - Higher success rate = more vulnerable");

    // Print LVMT depth statistics separately
    for sr in &results.structure_results {
        if sr.name != "LVMT" {
            continue;
        }

        println!();
        println!("LVMT Depth Statistics (no attack, depth is fixed at insert time):");
        if let Some(depth_stats) = sr.depth_stats() {
            println!(
                "  Min depth: {}, Max depth: {}, Avg depth: {:.2}",
                depth_stats.min, depth_stats.max, depth_stats.avg
            );
            println!("  Sampled {} keys", sr.results.len());
        } else {
            println!("  No data available");
        }
    }
    println!();

    // Print time taken
    println!("Time taken:");
    for sr in &results.structure_results {
        println!("  {}: {:.2}s", sr.name, sr.elapsed_seconds);
    }
}

/// Print detailed results for a single structure
pub fn print_structure_results(results: &StructureResults, max_insertions: usize) {
    println!("\n=== {} Attack Results ===\n", results.name);

    let successful: Vec<_> = results.results.iter().filter(|r| r.is_success()).collect();
    let failed: Vec<_> = results.results.iter().filter(|r| !r.is_success()).collect();

    println!(
        "Successful depth increases: {} / {} ({:.1}%)",
        successful.len(),
        results.results.len(),
        results.success_rate()
    );
    println!(
        "Failed (hit max_insertions={}): {}\n",
        max_insertions,
        failed.len()
    );

    if let Some(stats) = results.stats() {
        println!("Insertions to increase depth:");
        println!("  Min: {}", stats.min);
        println!("  Max: {}", stats.max);
        println!("  Avg: {:.2}", stats.avg);
        println!("  Median: {}", stats.median);
        println!("  P90: {}", stats.p90);
        println!("  P99: {}", stats.p99);
    }

    // Distribution by original depth
    if !successful.is_empty() {
        println!("\nBy original depth:");
        let mut depth_groups: std::collections::HashMap<usize, Vec<usize>> =
            std::collections::HashMap::new();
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
            println!(
                "  depth={}: {} leaves, avg={:.1} insertions",
                depth,
                ins_list.len(),
                avg_ins
            );
        }
    }
}

/// Write results to CSV file
///
/// CSV format:
/// ```csv
/// structure,leaf_index,original_depth,insertions_to_increase,success
/// HOT,0,5,234,true
/// HOT,1,6,456,true
/// MPT,0,12,89,true
/// ...
/// ```
pub fn write_csv(
    results: &UnifiedNurgleResults,
    path: &str,
) -> std::io::Result<()> {
    use std::io::Write;

    let mut file = std::fs::File::create(path)?;

    // Write header
    writeln!(
        file,
        "structure,leaf_index,original_depth,insertions_to_increase,success"
    )?;

    // Write data
    for sr in &results.structure_results {
        for (idx, result) in sr.results.iter().enumerate() {
            let insertions = result
                .insertions_to_increase
                .map(|i| i.to_string())
                .unwrap_or_else(|| results.config.max_insertions.to_string());
            let success = result.is_success();

            writeln!(
                file,
                "{},{},{},{},{}",
                sr.name, idx, result.original_depth, insertions, success
            )?;
        }
    }

    println!("Results exported to: {}", path);
    Ok(())
}

/// Write single structure results to CSV file
pub fn write_structure_csv(
    results: &StructureResults,
    max_insertions: usize,
    path: &str,
) -> std::io::Result<()> {
    use std::io::Write;

    let mut file = std::fs::File::create(path)?;

    // Write header
    writeln!(
        file,
        "leaf_index,original_depth,insertions_to_increase,success"
    )?;

    // Write data
    for (idx, result) in results.results.iter().enumerate() {
        let insertions = result
            .insertions_to_increase
            .map(|i| i.to_string())
            .unwrap_or_else(|| max_insertions.to_string());
        let success = result.is_success();

        writeln!(
            file,
            "{},{},{},{}",
            idx, result.original_depth, insertions, success
        )?;
    }

    println!("{} results exported to: {}", results.name, path);
    Ok(())
}

// ============================================================================
// MPT Round-Robin Attack
// ============================================================================

/// Result of MPT round-robin attack on sample keys
#[derive(Clone, Debug)]
pub struct MptRoundRobinResult {
    /// Total insertions made
    pub total_insertions: usize,
    /// Average depth of sample keys before attack
    pub avg_depth_before: f64,
    /// Average depth of sample keys after attack
    pub avg_depth_after: f64,
    /// Max depth among sample keys before attack
    pub max_depth_before: usize,
    /// Max depth among sample keys after attack
    pub max_depth_after: usize,
    /// Number of sample keys
    pub sample_count: usize,
    /// Time elapsed in seconds
    pub elapsed_seconds: f64,
    /// Depth of each sample key before attack
    pub sample_depths_before: Vec<usize>,
    /// Depth of each sample key after attack
    pub sample_depths_after: Vec<usize>,
}

impl MptRoundRobinResult {
    /// Delta in average depth
    pub fn avg_depth_delta(&self) -> f64 {
        self.avg_depth_after - self.avg_depth_before
    }

    /// Delta in max depth
    pub fn max_depth_delta(&self) -> i32 {
        self.max_depth_after as i32 - self.max_depth_before as i32
    }
}

/// Run MPT round-robin attack on sample keys
///
/// This function:
/// 1. Samples keys from the MPT
/// 2. Records depth of each sample key before attack
/// 3. Round-robin attacks on sample keys until max_insertions is exhausted
/// 4. Records depth of each sample key after attack
///
/// Unlike the per-leaf attack in `run_attack_on_target`, this function:
/// - Does NOT restore state between attacks
/// - Cycles through all sample keys, attacking one at a time
/// - Continues until the total budget is exhausted
pub fn run_mpt_round_robin_attack<T: NurgleTarget>(
    target: &mut T,
    config: &UnifiedNurgleConfig,
) -> MptRoundRobinResult {
    let start = Instant::now();

    // Collect all leaf keys
    let leaf_keys = target.collect_leaf_keys();
    if leaf_keys.is_empty() {
        return MptRoundRobinResult {
            total_insertions: 0,
            avg_depth_before: 0.0,
            avg_depth_after: 0.0,
            max_depth_before: 0,
            max_depth_after: 0,
            sample_count: 0,
            elapsed_seconds: start.elapsed().as_secs_f64(),
            sample_depths_before: vec![],
            sample_depths_after: vec![],
        };
    }

    // Sample keys
    let mut rng = rand::rngs::StdRng::seed_from_u64(config.seed);
    let sample_keys: Vec<[u8; 32]> = if config.sample_size > 0 && config.sample_size < leaf_keys.len() {
        leaf_keys
            .choose_multiple(&mut rng, config.sample_size)
            .cloned()
            .collect()
    } else {
        leaf_keys
    };

    let sample_count = sample_keys.len();

    // Record depths before attack
    let sample_depths_before: Vec<usize> = sample_keys
        .iter()
        .filter_map(|k| target.get_leaf_depth(k))
        .collect();

    if sample_depths_before.is_empty() {
        return MptRoundRobinResult {
            total_insertions: 0,
            avg_depth_before: 0.0,
            avg_depth_after: 0.0,
            max_depth_before: 0,
            max_depth_after: 0,
            sample_count: 0,
            elapsed_seconds: start.elapsed().as_secs_f64(),
            sample_depths_before: vec![],
            sample_depths_after: vec![],
        };
    }

    let avg_depth_before = sample_depths_before.iter().sum::<usize>() as f64
        / sample_depths_before.len() as f64;
    let max_depth_before = *sample_depths_before.iter().max().unwrap();

    // Round-robin attack: insert exactly max_insertions keys
    let mut total_insertions = 0;
    let mut sample_idx = 0;
    let max_retries_per_key = 100; // Avoid infinite loop if prefix is exhausted

    while total_insertions < config.max_insertions {
        let sample_key = &sample_keys[sample_idx % sample_count];
        let mut retries = 0;

        // Try to insert one key for this sample
        loop {
            let attack_key = generate_prefix_matching_key(sample_key, config.prefix_bits, &mut rng);

            // Try to insert (will fail if key exists)
            if !target.contains(&attack_key) {
                if target.insert(&attack_key, b"v".to_vec()).is_ok() {
                    total_insertions += 1;
                    break;
                }
            }

            retries += 1;
            if retries >= max_retries_per_key {
                // This prefix is getting crowded, move to next sample
                break;
            }
        }

        sample_idx += 1;

        // Progress report every 1000 insertions
        if total_insertions % 1000 == 0 && total_insertions > 0 {
            let elapsed = start.elapsed().as_secs_f64();
            eprintln!(
                "[MPT Round-Robin] Progress: {}/{} insertions, {:.1}s",
                total_insertions, config.max_insertions, elapsed
            );
        }
    }

    // Record depths after attack
    let sample_depths_after: Vec<usize> = sample_keys
        .iter()
        .filter_map(|k| target.get_leaf_depth(k))
        .collect();

    let avg_depth_after = if sample_depths_after.is_empty() {
        0.0
    } else {
        sample_depths_after.iter().sum::<usize>() as f64 / sample_depths_after.len() as f64
    };
    let max_depth_after = sample_depths_after.iter().max().copied().unwrap_or(0);

    MptRoundRobinResult {
        total_insertions,
        avg_depth_before,
        avg_depth_after,
        max_depth_before,
        max_depth_after,
        sample_count,
        elapsed_seconds: start.elapsed().as_secs_f64(),
        sample_depths_before,
        sample_depths_after,
    }
}

/// Print MPT round-robin attack results
pub fn print_mpt_round_robin_results(result: &MptRoundRobinResult) {
    println!("\n=== MPT Round-Robin Attack Results ===\n");

    println!("Attack Summary:");
    println!("  Total insertions: {}", result.total_insertions);
    println!("  Sample keys: {}", result.sample_count);
    println!("  Time: {:.2}s", result.elapsed_seconds);
    println!();

    println!("Sample Keys Depth Changes:");
    println!(
        "  Avg depth: {:.2} -> {:.2} (delta: {:+.2})",
        result.avg_depth_before, result.avg_depth_after, result.avg_depth_delta()
    );
    println!(
        "  Max depth: {} -> {} (delta: {:+})",
        result.max_depth_before, result.max_depth_after, result.max_depth_delta()
    );
    println!();

    // Depth change distribution
    if !result.sample_depths_before.is_empty() && !result.sample_depths_after.is_empty() {
        let mut depth_increases = 0;
        let mut depth_same = 0;
        let mut total_increase = 0i32;

        for (before, after) in result.sample_depths_before.iter()
            .zip(result.sample_depths_after.iter())
        {
            let delta = *after as i32 - *before as i32;
            if delta > 0 {
                depth_increases += 1;
                total_increase += delta;
            } else if delta == 0 {
                depth_same += 1;
            }
        }

        println!("Depth Change Distribution:");
        println!("  Keys with increased depth: {} ({:.1}%)",
            depth_increases,
            100.0 * depth_increases as f64 / result.sample_count as f64);
        println!("  Keys with same depth: {} ({:.1}%)",
            depth_same,
            100.0 * depth_same as f64 / result.sample_count as f64);
        if depth_increases > 0 {
            println!("  Avg increase (among increased): {:.2}",
                total_increase as f64 / depth_increases as f64);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_prefix_matching_key() {
        let original = [0xAB; 32];
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);

        // Test with 52 bits (6.5 bytes)
        let key = generate_prefix_matching_key(&original, 52, &mut rng);

        // First 6 bytes should match exactly
        assert_eq!(&key[..6], &original[..6]);

        // 7th byte: high 4 bits should match (52 - 48 = 4 bits)
        let mask = 0xF0;
        assert_eq!(key[6] & mask, original[6] & mask);

        // Remaining bytes should be different (with high probability)
        // We can't guarantee they're different, but the test ensures
        // the function doesn't crash
    }

    #[test]
    fn test_generate_prefix_matching_key_full_byte_boundary() {
        let original = [0x12; 32];
        let mut rng = rand::rngs::StdRng::seed_from_u64(123);

        // Test with 64 bits (8 bytes exactly)
        let key = generate_prefix_matching_key(&original, 64, &mut rng);

        // First 8 bytes should match exactly
        assert_eq!(&key[..8], &original[..8]);
    }

    #[test]
    fn test_config_with_gas_limit() {
        let config = UnifiedNurgleConfig::with_gas_limit(52, 30_000_000, 100, 42);
        assert_eq!(config.max_insertions, 1500);

        let config2 = UnifiedNurgleConfig::with_gas_limit(52, 60_000_000, 100, 42);
        assert_eq!(config2.max_insertions, 3000);
    }

    #[test]
    fn test_attack_result_is_success() {
        let success = AttackResult {
            original_depth: 5,
            insertions_to_increase: Some(100),
            avg_depth_before: 3.0,
            avg_depth_after: 3.5,
            tree_height_before: 5,
            tree_height_after: 6,
        };
        assert!(success.is_success());

        let failure = AttackResult {
            original_depth: 5,
            insertions_to_increase: None,
            avg_depth_before: 3.0,
            avg_depth_after: 3.0,
            tree_height_before: 5,
            tree_height_after: 5,
        };
        assert!(!failure.is_success());
    }

    // Helper to create AttackResult with default depth fields for testing
    fn make_attack_result(original_depth: usize, insertions: Option<usize>) -> AttackResult {
        AttackResult {
            original_depth,
            insertions_to_increase: insertions,
            avg_depth_before: 3.0,
            avg_depth_after: 3.5,
            tree_height_before: 5,
            tree_height_after: 6,
        }
    }

    #[test]
    fn test_structure_results_stats() {
        let results = StructureResults {
            name: "TEST".to_string(),
            results: vec![
                make_attack_result(5, Some(10)),
                make_attack_result(6, Some(20)),
                make_attack_result(5, Some(30)),
                make_attack_result(7, None),
            ],
            elapsed_seconds: 1.0,
        };

        assert_eq!(results.success_rate(), 75.0);

        let stats = results.stats().unwrap();
        assert_eq!(stats.min, 10);
        assert_eq!(stats.max, 30);
        assert_eq!(stats.median, 20);
    }

    #[test]
    fn test_stats_even_length() {
        // Test median calculation for even-length arrays
        // For [10, 20, 30, 40], the median should be (20 + 30) / 2 = 25
        let results = StructureResults {
            name: "TEST".to_string(),
            results: vec![
                make_attack_result(5, Some(10)),
                make_attack_result(5, Some(20)),
                make_attack_result(5, Some(30)),
                make_attack_result(5, Some(40)),
            ],
            elapsed_seconds: 1.0,
        };

        let stats = results.stats().unwrap();
        assert_eq!(stats.min, 10);
        assert_eq!(stats.max, 40);
        // Median of [10, 20, 30, 40] = (20 + 30) / 2 = 25
        assert_eq!(stats.median, 25);
        // Average = (10 + 20 + 30 + 40) / 4 = 25.0
        assert!((stats.avg - 25.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_stats_two_elements() {
        // Test median calculation for two-element array
        // For [10, 20], the median should be (10 + 20) / 2 = 15
        let results = StructureResults {
            name: "TEST".to_string(),
            results: vec![
                make_attack_result(5, Some(10)),
                make_attack_result(5, Some(20)),
            ],
            elapsed_seconds: 1.0,
        };

        let stats = results.stats().unwrap();
        assert_eq!(stats.median, 15);
    }

    #[test]
    fn test_stats_single_element() {
        // Test median calculation for single-element array (odd length)
        let results = StructureResults {
            name: "TEST".to_string(),
            results: vec![make_attack_result(5, Some(42))],
            elapsed_seconds: 1.0,
        };

        let stats = results.stats().unwrap();
        assert_eq!(stats.median, 42);
        assert_eq!(stats.min, 42);
        assert_eq!(stats.max, 42);
    }
}
