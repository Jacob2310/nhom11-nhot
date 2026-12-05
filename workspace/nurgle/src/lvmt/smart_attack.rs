//! LVMT Smart Nurgle Attack Implementation
//!
//! This module implements a smart attack strategy for LVMT that uses shadow state
//! to simulate insertions and intelligently target vulnerable nodes.
//!
//! # Attack Strategy
//!
//! 1. **Shadow State Simulation**: Track slot filling without committing
//! 2. **Precise Targeting**: Attack vulnerable nodes (slot=4) at low levels
//! 3. **Random Collision**: Fall back to random prefix collision when no precise target
//! 4. **One-time Commit**: Verify shadow state accuracy at the end
//!
//! # Example
//!
//! ```ignore
//! use nurgle::lvmt::{LvmtWrapper, run_lvmt_smart_attack, LvmtSmartAttackConfig};
//!
//! let config = LvmtSmartAttackConfig::default();
//! let result = run_lvmt_smart_attack(&mut lvmt_wrapper, &config);
//!
//! println!("Height delta: {}", result.height_delta);
//! println!("Avg level delta: {:.2}", result.avg_level_delta);
//! ```

use rand::{RngCore, SeedableRng};

use super::shadow_state::LvmtShadowState;
use super::LvmtWrapper;
use crate::unified::NurgleTarget;
use lvmt_db::LvmtDB;

/// Configuration for LVMT smart attack
#[derive(Clone, Debug)]
pub struct LvmtSmartAttackConfig {
    /// Maximum number of attack insertions
    pub max_insertions: usize,
    /// Number of prefix bits available for collision (default: 52)
    pub prefix_bits: usize,
    /// Random seed for reproducibility
    pub seed: u64,
    /// Whether to actually commit changes (for verification)
    pub commit: bool,
}

impl Default for LvmtSmartAttackConfig {
    fn default() -> Self {
        Self {
            max_insertions: 5000,
            prefix_bits: 52,
            seed: 42,
            commit: true,
        }
    }
}

/// Result of LVMT smart attack
#[derive(Clone, Debug)]
pub struct LvmtSmartAttackResult {
    /// Number of keys inserted
    pub insertions: usize,
    /// Tree height (max level) before attack
    pub height_before: u8,
    /// Tree height after attack
    pub height_after: u8,
    /// Change in tree height
    pub height_delta: i32,
    /// Average level before attack (all keys)
    pub avg_level_before: f64,
    /// Average level after attack (all keys)
    pub avg_level_after: f64,
    /// Change in average level
    pub avg_level_delta: f64,
    /// Number of precise attacks (targeted vulnerable nodes)
    pub precise_attacks: usize,
    /// Number of random collision attacks
    pub random_attacks: usize,
    /// Vulnerable nodes found during attack
    pub vulnerable_nodes_targeted: Vec<(u8, usize)>, // (level, count)
    /// Distribution of attack keys by level: (level, count)
    /// This shows how deep the attack keys were inserted
    pub attack_level_distribution: Vec<(u8, usize)>,
    /// Distribution of original keys by level (before attack)
    pub original_level_distribution: Vec<(u8, usize)>,
}

/// Generate a key with exact prefix for targeting a specific node
///
/// # Arguments
///
/// * `prefix` - The exact prefix bytes to use
/// * `rng` - Random number generator for suffix
///
/// # Returns
///
/// A 32-byte key with the specified prefix and random suffix
fn generate_key_with_exact_prefix(prefix: &[u8], rng: &mut rand::rngs::StdRng) -> [u8; 32] {
    let mut key = [0u8; 32];

    // Copy exact prefix
    let prefix_len = prefix.len().min(32);
    key[..prefix_len].copy_from_slice(&prefix[..prefix_len]);

    // Fill remaining bytes with random data
    if prefix_len < 32 {
        rng.fill_bytes(&mut key[prefix_len..]);
    }

    key
}

/// Generate a random key for collision attack
///
/// Generates a fully random 32-byte key. In a real attack scenario, the attacker
/// would choose the prefix strategically (up to `prefix_bits`) and the suffix
/// would be determined by hash collision. Here we generate fully random keys
/// since we're measuring the impact on tree structure without precise targeting.
///
/// # Arguments
///
/// * `rng` - Random number generator
fn generate_random_key(rng: &mut rand::rngs::StdRng) -> [u8; 32] {
    let mut key = [0u8; 32];
    rng.fill_bytes(&mut key);
    key
}

/// Run the LVMT smart attack
///
/// This function:
/// 1. Initializes shadow state from the current database
/// 2. Records pre-attack metrics
/// 3. Generates attack keys (targeting vulnerable nodes when possible)
/// 4. Updates shadow state with each simulated insertion
/// 5. Records post-attack metrics
/// 6. Optionally commits changes for verification
///
/// # Arguments
///
/// * `wrapper` - Mutable reference to LvmtWrapper
/// * `config` - Attack configuration
///
/// # Returns
///
/// `LvmtSmartAttackResult` with attack metrics
pub fn run_lvmt_smart_attack(
    wrapper: &mut LvmtWrapper,
    config: &LvmtSmartAttackConfig,
) -> LvmtSmartAttackResult {
    let depths = LvmtDB::depths();

    // 1. Initialize shadow state from current database
    let slot_stats = wrapper.inner().collect_node_slot_stats();
    let mut shadow = LvmtShadowState::from_slot_stats(depths, slot_stats);

    // 2. Record pre-attack state
    let height_before = shadow.max_level();
    let avg_level_before = shadow.avg_level();

    // Collect original key distribution by level
    // slot_distribution returns (level, [count_slot1, count_slot2, ..., count_slot5])
    let original_level_distribution: Vec<(u8, usize)> = shadow
        .slot_distribution()
        .iter()
        .map(|(level, slots)| {
            // Total keys at this level = sum(slot_i * count_i)
            let total_keys: usize = slots.iter().enumerate()
                .map(|(i, &count)| (i + 1) * count as usize)
                .sum();
            (*level, total_keys)
        })
        .filter(|(_, count)| *count > 0)
        .collect();

    // 3. Generate attack keys
    let mut rng = rand::rngs::StdRng::seed_from_u64(config.seed);
    let mut pending_keys: Vec<[u8; 32]> = Vec::with_capacity(config.max_insertions);
    let mut precise_attacks = 0usize;
    let mut random_attacks = 0usize;
    let mut vulnerable_by_level: std::collections::HashMap<u8, usize> =
        std::collections::HashMap::new();
    // Track the actual level each attack key lands on
    let mut attack_levels: std::collections::HashMap<u8, usize> =
        std::collections::HashMap::new();

    for _ in 0..config.max_insertions {
        let key = if let Some((level, sample_key)) = shadow.find_vulnerable(config.prefix_bits) {
            // Precise attack on vulnerable node
            *vulnerable_by_level.entry(level).or_insert(0) += 1;
            precise_attacks += 1;
            // Extract prefix from sample_key for the target level
            let prefix = shadow.get_prefix_for_level(&sample_key, level);
            generate_key_with_exact_prefix(&prefix, &mut rng)
        } else {
            // Random attack (no precise target available)
            random_attacks += 1;
            generate_random_key(&mut rng)
        };

        // Simulate insertion in shadow state and record the actual level
        let actual_level = shadow.simulate_insert(&key);
        *attack_levels.entry(actual_level).or_insert(0) += 1;
        pending_keys.push(key);
    }

    // 4. Record post-attack state (from shadow)
    let height_after = shadow.max_level();
    let avg_level_after = shadow.avg_level();

    // 5. Commit if requested (for verification)
    if config.commit {
        for key in &pending_keys {
            let _ = wrapper.insert(key, b"v".to_vec());
        }
        wrapper.commit();
    }

    // 6. Collect statistics
    let mut vulnerable_nodes_targeted: Vec<(u8, usize)> =
        vulnerable_by_level.into_iter().collect();
    vulnerable_nodes_targeted.sort_by_key(|(level, _)| *level);

    let mut attack_level_distribution: Vec<(u8, usize)> =
        attack_levels.into_iter().collect();
    attack_level_distribution.sort_by_key(|(level, _)| *level);

    LvmtSmartAttackResult {
        insertions: pending_keys.len(),
        height_before,
        height_after,
        height_delta: height_after as i32 - height_before as i32,
        avg_level_before,
        avg_level_after,
        avg_level_delta: avg_level_after - avg_level_before,
        precise_attacks,
        random_attacks,
        vulnerable_nodes_targeted,
        attack_level_distribution,
        original_level_distribution,
    }
}

/// Print smart attack results to console (simplified output)
pub fn print_smart_attack_results(result: &LvmtSmartAttackResult, config: &LvmtSmartAttackConfig) {
    println!("\n=== LVMT Smart Attack Results ===\n");

    // Original key distribution (before attack)
    if !result.original_level_distribution.is_empty() {
        println!("  Original keys depth distribution:");
        let total: usize = result.original_level_distribution.iter().map(|(_, c)| *c).sum();
        let mut sum_level: usize = 0;
        for (level, count) in &result.original_level_distribution {
            let pct = 100.0 * *count as f64 / total as f64;
            println!("    Level {}: {:>8} keys ({:>5.1}%)", level, count, pct);
            sum_level += *level as usize * count;
        }
        let avg_orig_depth = sum_level as f64 / total as f64;
        println!("  Original keys avg depth: {:.2} (total: {})\n", avg_orig_depth, total);
    }

    println!(
        "  Insertions: {}  (precise: {}, random: {})",
        result.insertions, result.precise_attacks, result.random_attacks
    );
    println!(
        "  Tree max depth: {} -> {} (delta: {:+})",
        result.height_before, result.height_after, result.height_delta
    );

    // Attack keys depth distribution - this shows how deep the attack pushed the tree
    if !result.attack_level_distribution.is_empty() {
        println!("\n  Attack keys depth distribution:");
        let total: usize = result.attack_level_distribution.iter().map(|(_, c)| *c).sum();
        let mut sum_level: usize = 0;
        for (level, count) in &result.attack_level_distribution {
            let pct = 100.0 * *count as f64 / total as f64;
            println!("    Level {}: {:>8} keys ({:>5.1}%)", level, count, pct);
            sum_level += *level as usize * count;
        }
        let avg_attack_depth = sum_level as f64 / total as f64;
        println!("  Attack keys avg depth: {:.2}", avg_attack_depth);
    }

    // Calculate attack effectiveness
    let orig_total: usize = result.original_level_distribution.iter().map(|(_, c)| *c).sum();
    let orig_avg = if orig_total > 0 {
        result.original_level_distribution.iter()
            .map(|(l, c)| *l as usize * c)
            .sum::<usize>() as f64 / orig_total as f64
    } else { 0.0 };

    let attack_total: usize = result.attack_level_distribution.iter().map(|(_, c)| *c).sum();
    let attack_avg = if attack_total > 0 {
        result.attack_level_distribution.iter()
            .map(|(l, c)| *l as usize * c)
            .sum::<usize>() as f64 / attack_total as f64
    } else { 0.0 };

    println!("\n  === Attack Effectiveness ===");
    println!("  Normal key avg depth:  {:.2}", orig_avg);
    println!("  Attack key avg depth:  {:.2}", attack_avg);
    println!("  Depth increase:        {:.2}x ({:+.2} levels)",
             if orig_avg > 0.0 { attack_avg / orig_avg } else { 0.0 },
             attack_avg - orig_avg);

    // Explain prefix limitation
    let max_attackable_level = config.prefix_bits / 16 - 1;
    println!("\n  Note: {} bit prefix can only target up to level {} precisely",
             config.prefix_bits, max_attackable_level);
    println!("        To push deeper, need {} bit prefix for level {}",
             (max_attackable_level + 2) * 16, max_attackable_level + 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_key_with_exact_prefix() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        let prefix = vec![0xAB, 0xCD, 0xEF];

        let key = generate_key_with_exact_prefix(&prefix, &mut rng);

        // Prefix should match exactly
        assert_eq!(&key[..3], &prefix[..]);
        // Rest should be filled (not all zeros with high probability)
        assert!(key[3..].iter().any(|&b| b != 0));
    }

    #[test]
    fn test_generate_random_key() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);

        let key1 = generate_random_key(&mut rng);
        let key2 = generate_random_key(&mut rng);

        // Keys should be different
        assert_ne!(key1, key2);
    }

    #[test]
    fn test_config_default() {
        let config = LvmtSmartAttackConfig::default();
        assert_eq!(config.max_insertions, 5000);
        assert_eq!(config.prefix_bits, 52);
        assert_eq!(config.seed, 42);
        assert!(config.commit);
    }
}
