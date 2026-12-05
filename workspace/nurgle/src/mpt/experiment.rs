//! MPT Dynamic Nurgle Attack Experiment Framework
//!
//! Similar to the HOT experiment framework, runs multi-epoch attacks.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::dynamic_attack::{
    MptAttackTarget, MptAttackType, MptDepthCollector,
    construct_attack_key, COST_THRESHOLD,
};
use crate::common::config::{BlockConfig, DEFAULT_BLOCK_GAS_LIMIT};
use crate::common::trace::{ExperimentTask, RealTraceLoader};

/// Experiment configuration
#[derive(Debug, Clone)]
pub struct MptExperimentConfig {
    /// Number of warmup keys
    pub warmup_keys: usize,
    /// Attack budget per epoch (maximum attack keys)
    /// If None, uses block_gas_limit / 20k as the budget
    pub epoch_budget: Option<usize>,
    /// Number of epochs
    pub num_epochs: usize,
    /// Random seed
    pub seed: u64,
    /// Block gas limit (default: 300M)
    pub block_gas_limit: u64,
}

impl Default for MptExperimentConfig {
    fn default() -> Self {
        Self {
            warmup_keys: 100_000,
            epoch_budget: None, // Will use block-derived budget
            num_epochs: 10,
            seed: 42,
            block_gas_limit: DEFAULT_BLOCK_GAS_LIMIT,
        }
    }
}

impl MptExperimentConfig {
    /// Get the effective epoch budget
    ///
    /// If epoch_budget is set, use it directly.
    /// Otherwise, calculate from block_gas_limit / gas_per_insert.
    pub fn effective_epoch_budget(&self) -> usize {
        match self.epoch_budget {
            Some(budget) => budget,
            None => {
                let block_config = BlockConfig::with_gas_limit(self.block_gas_limit);
                block_config.max_inserts_per_block()
            }
        }
    }

    /// Get the block configuration
    pub fn block_config(&self) -> BlockConfig {
        BlockConfig::with_gas_limit(self.block_gas_limit)
    }
}

/// Depth snapshot
#[derive(Debug, Clone, Default)]
pub struct MptDepthSnapshot {
    pub leaf_depths: HashMap<[u8; 32], usize>,
    pub total_depth: u64,
    pub leaf_count: usize,
}

impl MptDepthSnapshot {
    pub fn from_depths(depths: HashMap<[u8; 32], usize>) -> Self {
        let total_depth: u64 = depths.values().map(|&d| d as u64).sum();
        let leaf_count = depths.len();
        Self {
            leaf_depths: depths,
            total_depth,
            leaf_count,
        }
    }

    pub fn avg_depth(&self) -> f64 {
        if self.leaf_count == 0 {
            0.0
        } else {
            self.total_depth as f64 / self.leaf_count as f64
        }
    }

    pub fn max_depth(&self) -> usize {
        self.leaf_depths.values().copied().max().unwrap_or(0)
    }
}

/// Epoch statistics
#[derive(Debug, Clone, Default)]
pub struct MptEpochStats {
    pub epoch: usize,
    pub key_construction_time_ms: u64,
    pub insertion_time_ms: u64,
    pub keys_inserted: usize,
    pub s1_attacks: usize,
    pub s2_attacks: usize,
    pub s3_attacks: usize,
    pub total_depth_before: u64,
    pub total_depth_after: u64,
    pub total_depth_delta: i64,
    pub leaves_depth_increased: usize,

    // Interleaved mode: real-trace transaction statistics
    pub real_trace_writes: usize,
    pub real_trace_time_ms: u64,
    pub real_trace_write_amplification: f64,
}

/// Experiment result
#[derive(Debug, Clone, Default)]
pub struct MptExperimentResult {
    pub initial_snapshot: Option<MptDepthSnapshot>,
    pub final_snapshot: Option<MptDepthSnapshot>,
    pub epoch_stats: Vec<MptEpochStats>,
    pub total_attack_keys: usize,
    pub total_s1: usize,
    pub total_s2: usize,
    pub total_s3: usize,
}

impl MptExperimentResult {
    pub fn summary(&self) -> String {
        let initial_avg = self.initial_snapshot.as_ref().map(|s| s.avg_depth()).unwrap_or(0.0);
        let final_avg = self.final_snapshot.as_ref().map(|s| s.avg_depth()).unwrap_or(0.0);
        let total_delta: i64 = self.epoch_stats.iter().map(|s| s.total_depth_delta).sum();

        format!(
            "=== MPT Experiment Summary ===\n\
             Epochs: {}\n\
             Total attack keys: {}\n\
             Total S1 attacks: {}\n\
             Total S2 attacks: {}\n\
             Total S3 attacks: {}\n\
             Total depth delta: {}\n\
             Initial avg depth: {:.2}\n\
             Final avg depth: {:.2}",
            self.epoch_stats.len(),
            self.total_attack_keys,
            self.total_s1,
            self.total_s2,
            self.total_s3,
            total_delta,
            initial_avg,
            final_avg,
        )
    }
}

/// Attack context (tracking attacked keys)
pub struct MptAttackContext {
    warmup_keys: HashSet<[u8; 32]>,
    attack_keys: HashSet<[u8; 32]>,
}

impl MptAttackContext {
    pub fn from_warmup_keys<I: Iterator<Item = [u8; 32]>>(keys: I) -> Self {
        Self {
            warmup_keys: keys.collect(),
            attack_keys: HashSet::new(),
        }
    }

    pub fn is_valid_target(&self, key: &[u8; 32]) -> bool {
        self.warmup_keys.contains(key) && !self.attack_keys.contains(key)
    }

    pub fn register_attack_key(&mut self, key: [u8; 32]) {
        self.attack_keys.insert(key);
    }

    /// Add a new key to the target pool (for interleaved mode)
    pub fn add_target_key(&mut self, key: [u8; 32]) {
        self.warmup_keys.insert(key);
    }

    /// Get the current size of the target pool
    pub fn target_pool_size(&self) -> usize {
        self.warmup_keys.len()
    }
}

/// Attack candidate
struct AttackCandidate {
    _victim_key: [u8; 32],
    target: MptAttackTarget,
    cost: usize,
}

/// Run MPT dynamic attack experiment
pub fn run_mpt_experiment<T: MptDepthCollector>(
    tree: &mut T,
    warmup_keys: &[[u8; 32]],
    config: &MptExperimentConfig,
) -> MptExperimentResult {
    let mut result = MptExperimentResult::default();
    let mut ctx = MptAttackContext::from_warmup_keys(warmup_keys.iter().cloned());

    // Show block configuration
    let effective_budget = config.effective_epoch_budget();
    println!("Block configuration:");
    println!("  Block gas limit: {} ({:.1}M)", config.block_gas_limit, config.block_gas_limit as f64 / 1_000_000.0);
    println!("  Max inserts per block: {}", effective_budget);

    // Collect initial depth snapshot
    println!("\nCollecting initial depth snapshot...");
    let initial_depths = tree.collect_depths(warmup_keys);
    let initial_snapshot = MptDepthSnapshot::from_depths(initial_depths);
    println!(
        "  Initial: {} keys, avg depth {:.2}, max depth {}",
        initial_snapshot.leaf_count,
        initial_snapshot.avg_depth(),
        initial_snapshot.max_depth()
    );
    result.initial_snapshot = Some(initial_snapshot.clone());

    // Run multiple epochs
    let mut prev_snapshot = initial_snapshot;

    for epoch in 0..config.num_epochs {
        println!("\n=== Epoch {} ===", epoch + 1);

        let epoch_stats = run_mpt_single_epoch(
            tree,
            &mut ctx,
            warmup_keys,
            &prev_snapshot,
            config,
            epoch,
        );

        // Collect depth snapshot after this epoch
        let current_depths = tree.collect_depths(warmup_keys);
        let current_snapshot = MptDepthSnapshot::from_depths(current_depths);

        // Compute depth changes
        let depth_delta = current_snapshot.total_depth as i64 - prev_snapshot.total_depth as i64;
        let mut increased_count = 0;
        for (key, &old_depth) in &prev_snapshot.leaf_depths {
            if let Some(&new_depth) = current_snapshot.leaf_depths.get(key) {
                if new_depth > old_depth {
                    increased_count += 1;
                }
            }
        }

        // Update statistics
        let mut stats = epoch_stats;
        stats.total_depth_before = prev_snapshot.total_depth;
        stats.total_depth_after = current_snapshot.total_depth;
        stats.total_depth_delta = depth_delta;
        stats.leaves_depth_increased = increased_count;

        println!(
            "  Depth: {} -> {} (delta: {})",
            stats.total_depth_before,
            stats.total_depth_after,
            stats.total_depth_delta
        );
        println!(
            "  Leaves increased: {}, S1: {}, S2: {}, S3: {}",
            stats.leaves_depth_increased,
            stats.s1_attacks,
            stats.s2_attacks,
            stats.s3_attacks
        );

        result.total_attack_keys += stats.keys_inserted;
        result.total_s1 += stats.s1_attacks;
        result.total_s2 += stats.s2_attacks;
        result.total_s3 += stats.s3_attacks;
        result.epoch_stats.push(stats);

        prev_snapshot = current_snapshot;
    }

    result.final_snapshot = Some(prev_snapshot);
    result
}

/// Run a single epoch
fn run_mpt_single_epoch<T: MptDepthCollector>(
    tree: &mut T,
    ctx: &mut MptAttackContext,
    warmup_keys: &[[u8; 32]],
    _prev_snapshot: &MptDepthSnapshot,
    config: &MptExperimentConfig,
    epoch: usize,
) -> MptEpochStats {
    let mut stats = MptEpochStats { epoch, ..Default::default() };

    let construction_start = Instant::now();

    // Phase 1: Scan all warmup keys, collect attack candidates
    let mut candidates: Vec<AttackCandidate> = Vec::new();

    for victim_key in warmup_keys {
        if !ctx.is_valid_target(victim_key) {
            continue;
        }

        // Get leaf info
        let leaf_info = match tree.get_leaf_info(victim_key) {
            Some(info) => info,
            None => continue,
        };

        // Try S1 attack
        if leaf_info.path_length <= COST_THRESHOLD {
            candidates.push(AttackCandidate {
                _victim_key: *victim_key,
                target: MptAttackTarget {
                    victim_key: *victim_key,
                    attack_type: MptAttackType::S1 { collision_cost: leaf_info.path_length },
                    target_node: leaf_info.clone(),
                },
                cost: leaf_info.path_length,
            });
        }

        // Try S2 attack (requires suffix_len > 1)
        if leaf_info.node_path.len() > 1 && leaf_info.path_length + 1 <= COST_THRESHOLD {
            candidates.push(AttackCandidate {
                _victim_key: *victim_key,
                target: MptAttackTarget {
                    victim_key: *victim_key,
                    attack_type: MptAttackType::S2 { collision_cost: leaf_info.path_length + 1 },
                    target_node: leaf_info.clone(),
                },
                cost: leaf_info.path_length + 1,
            });
        }
    }

    // Phase 2: Sort by collision_cost ascending
    candidates.sort_by_key(|c| c.cost);

    // Phase 3: Greedy attack execution
    let mut attack_keys = Vec::new();

    let effective_budget = config.effective_epoch_budget();
    for candidate in candidates {
        if attack_keys.len() >= effective_budget {
            break;
        }

        if let Some(attack_key) = construct_attack_key(&candidate.target) {
            attack_keys.push(attack_key);
            ctx.register_attack_key(attack_key);

            match candidate.target.attack_type {
                MptAttackType::S1 { .. } => stats.s1_attacks += 1,
                MptAttackType::S2 { .. } => stats.s2_attacks += 1,
                MptAttackType::S3 { .. } => stats.s3_attacks += 1,
            }
        }
    }

    stats.key_construction_time_ms = construction_start.elapsed().as_millis() as u64;

    // Execute insertion
    let insertion_start = Instant::now();
    let value = vec![0u8; 32];

    for attack_key in &attack_keys {
        tree.insert_key(attack_key, value.clone());
    }
    tree.commit();

    stats.insertion_time_ms = insertion_start.elapsed().as_millis() as u64;
    stats.keys_inserted = attack_keys.len();

    println!(
        "  Constructed {} attack keys in {}ms",
        attack_keys.len(),
        stats.key_construction_time_ms
    );
    println!(
        "  Inserted in {}ms",
        stats.insertion_time_ms
    );

    stats
}

// ============================================================================
// Real-Trace Based Experiment
// ============================================================================

/// Real-trace based experiment configuration
#[derive(Debug, Clone)]
pub struct MptRealTraceExperimentConfig {
    /// Number of warmup epochs (use first N epochs as warmup)
    pub warmup_epochs: usize,
    /// Attack budget per epoch (maximum attack keys)
    /// If None, uses block_gas_limit / 20k as the budget
    pub epoch_budget: Option<usize>,
    /// Number of attack epochs
    pub num_epochs: usize,
    /// Block gas limit (default: 300M)
    pub block_gas_limit: u64,
}

impl Default for MptRealTraceExperimentConfig {
    fn default() -> Self {
        Self {
            warmup_epochs: 1,
            epoch_budget: None,
            num_epochs: 10,
            block_gas_limit: DEFAULT_BLOCK_GAS_LIMIT,
        }
    }
}

impl MptRealTraceExperimentConfig {
    /// Get the effective epoch budget
    pub fn effective_epoch_budget(&self) -> usize {
        match self.epoch_budget {
            Some(budget) => budget,
            None => {
                let block_config = BlockConfig::with_gas_limit(self.block_gas_limit);
                block_config.max_inserts_per_block()
            }
        }
    }

    /// Convert to MptExperimentConfig for internal use
    fn to_experiment_config(&self) -> MptExperimentConfig {
        MptExperimentConfig {
            warmup_keys: 0, // Not used for real-trace
            epoch_budget: self.epoch_budget,
            num_epochs: self.num_epochs,
            seed: 0, // Not used for real-trace
            block_gas_limit: self.block_gas_limit,
        }
    }
}

/// Run real-trace based dynamic attack experiment
pub fn run_mpt_real_trace_experiment<T: MptDepthCollector>(
    tree: &mut T,
    loader: &RealTraceLoader,
    config: &MptRealTraceExperimentConfig,
) -> MptExperimentResult {
    let mut result = MptExperimentResult::default();

    // ========== Phase 1: Warmup ==========
    println!("\n=== Phase 1: Warmup ===");

    let mut warmup_key_set: HashSet<[u8; 32]> = HashSet::new();

    // 1.1 Load and insert init data
    println!("  Loading init data...");
    let init_data = loader.load_warmup();
    let init_count = init_data.len();

    for (key, value) in init_data {
        tree.insert_key(&key, value);
        warmup_key_set.insert(key);
    }
    tree.commit();
    println!("  Init: {} keys inserted", init_count);

    // 1.2 Process warmup epochs
    println!("  Processing {} warmup epochs...", config.warmup_epochs);
    let mut block_iter = loader.iter_grouped_blocks();

    for epoch_idx in 0..config.warmup_epochs {
        let mut write_count = 0;

        if let Some(tasks) = block_iter.next() {
            for task in tasks {
                if let ExperimentTask::Write(key, value) = task {
                    tree.insert_key(&key, value);
                    warmup_key_set.insert(key);
                    write_count += 1;
                }
            }
            tree.commit();
        }

        println!("    Warmup epoch {}: {} writes", epoch_idx + 1, write_count);
    }

    // 1.3 Convert to vector (mutable for dynamic expansion)
    let mut target_keys: Vec<[u8; 32]> = warmup_key_set.into_iter().collect();
    println!("  Total warmup keys: {} (deduplicated)", target_keys.len());

    // ========== Phase 2: Interleaved Attack ==========
    println!("\n=== Phase 2: Interleaved Attack (attack first, then real-trace) ===");

    let mut ctx = MptAttackContext::from_warmup_keys(target_keys.iter().cloned());

    // Show block configuration
    let effective_budget = config.effective_epoch_budget();
    println!("Block configuration:");
    println!("  Block gas limit: {} ({:.1}M)", config.block_gas_limit, config.block_gas_limit as f64 / 1_000_000.0);
    println!("  Max inserts per block: {}", effective_budget);

    // Collect initial depth snapshot
    println!("\nCollecting initial depth snapshot...");
    let initial_depths = tree.collect_depths(&target_keys);
    let initial_snapshot = MptDepthSnapshot::from_depths(initial_depths);
    println!(
        "  Initial: {} keys, avg depth {:.2}, max depth {}",
        initial_snapshot.leaf_count,
        initial_snapshot.avg_depth(),
        initial_snapshot.max_depth()
    );
    result.initial_snapshot = Some(initial_snapshot.clone());

    let mut prev_snapshot = initial_snapshot;
    let base_config = config.to_experiment_config();

    for epoch in 0..config.num_epochs {
        println!("\n--- Epoch {} ---", epoch + 1);
        println!("  Target pool: {} keys", ctx.target_pool_size());

        // ===== Step 1: Attack phase (against current target pool) =====
        let mut epoch_stats = run_mpt_single_epoch(
            tree,
            &mut ctx,
            &target_keys,
            &prev_snapshot,
            &base_config,
            epoch,
        );

        // ===== Step 2: Real-trace writes (normal transactions) =====
        let real_trace_start = Instant::now();
        let mut real_trace_writes = 0;
        let mut new_keys: Vec<[u8; 32]> = Vec::new();

        // Reset IO stats before real-trace writes
        tree.reset_io_stats();

        if let Some(tasks) = block_iter.next() {
            for task in tasks {
                if let ExperimentTask::Write(key, value) = task {
                    tree.insert_key(&key, value);
                    // Add new key to target pool for future epochs
                    ctx.add_target_key(key);
                    new_keys.push(key);
                    real_trace_writes += 1;
                }
            }
            if real_trace_writes > 0 {
                tree.commit();
            }
        }

        // Calculate Write Amplification
        let real_trace_wa = if real_trace_writes > 0 {
            if let Some(write_count) = tree.get_write_count() {
                write_count as f64 / real_trace_writes as f64
            } else {
                0.0
            }
        } else {
            0.0
        };

        epoch_stats.real_trace_writes = real_trace_writes;
        epoch_stats.real_trace_time_ms = real_trace_start.elapsed().as_millis() as u64;
        epoch_stats.real_trace_write_amplification = real_trace_wa;

        // Add new keys to target vector for future depth collection
        target_keys.extend(new_keys);

        if real_trace_writes > 0 {
            println!(
                "  Real-trace: {} writes, {}ms, WA {:.3}",
                real_trace_writes,
                epoch_stats.real_trace_time_ms,
                real_trace_wa
            );
        }

        // ===== Step 3: Collect depth snapshot =====
        let current_depths = tree.collect_depths(&target_keys);
        let current_snapshot = MptDepthSnapshot::from_depths(current_depths);

        // Update stats
        let depth_delta = current_snapshot.total_depth as i64
            - prev_snapshot.total_depth as i64;

        epoch_stats.total_depth_before = prev_snapshot.total_depth;
        epoch_stats.total_depth_after = current_snapshot.total_depth;
        epoch_stats.total_depth_delta = depth_delta;

        // Count leaves with increased depth
        let mut increased_count = 0;
        for (key, &old_depth) in &prev_snapshot.leaf_depths {
            if let Some(&new_depth) = current_snapshot.leaf_depths.get(key) {
                if new_depth > old_depth {
                    increased_count += 1;
                }
            }
        }
        epoch_stats.leaves_depth_increased = increased_count;

        println!(
            "  Depth: {} -> {} (delta: {})",
            epoch_stats.total_depth_before,
            epoch_stats.total_depth_after,
            epoch_stats.total_depth_delta
        );
        println!(
            "  Leaves increased: {}, S1: {}, S2: {}, S3: {}",
            epoch_stats.leaves_depth_increased,
            epoch_stats.s1_attacks,
            epoch_stats.s2_attacks,
            epoch_stats.s3_attacks
        );

        result.total_attack_keys += epoch_stats.keys_inserted;
        result.total_s1 += epoch_stats.s1_attacks;
        result.total_s2 += epoch_stats.s2_attacks;
        result.total_s3 += epoch_stats.s3_attacks;
        result.epoch_stats.push(epoch_stats);

        prev_snapshot = current_snapshot;
    }

    result.final_snapshot = Some(prev_snapshot);
    result
}
