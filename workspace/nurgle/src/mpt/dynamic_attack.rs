//! MPT Dynamic Nurgle Attack Implementation
//!
//! Implements S1/S2/S3 attack key construction algorithms for MPT.
//!
//! ## Attack Strategies
//!
//! - S1: Leaf Pushdown (depth+1) - Route to Leaf, diverge at remaining_nibbles boundary
//! - S2: Leaf Internal Split (depth+2) - Share partial remaining_nibbles then diverge
//! - S3: Extension Split (depth+1) - Diverge in the middle of Extension path

use std::collections::HashMap;

/// MPT path node information
#[derive(Debug, Clone)]
pub struct MptPathNode {
    /// Node type
    pub node_type: MptNodeType,
    /// Nibble path length from root to this node
    pub path_length: usize,
    /// Node's own nibble path (Leaf/Extension path)
    pub node_path: Vec<u8>,
    /// Number of nodes traversed from root (for Nurgle attack depth measurement)
    pub node_count: usize,
}

/// MPT node type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MptNodeType {
    Leaf,
    Extension,
    Branch,
}

/// Attack type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MptAttackType {
    /// S1: Leaf Pushdown, depth +1
    S1 { collision_cost: usize },
    /// S2: Leaf Internal Split, depth +2
    S2 { collision_cost: usize },
    /// S3: Extension Split, depth +1
    S3 { collision_cost: usize },
}

impl MptAttackType {
    pub fn cost(&self) -> usize {
        match self {
            MptAttackType::S1 { collision_cost }
            | MptAttackType::S2 { collision_cost }
            | MptAttackType::S3 { collision_cost } => *collision_cost,
        }
    }

    pub fn depth_increase(&self) -> usize {
        match self {
            MptAttackType::S2 { .. } => 2,
            MptAttackType::S1 { .. } | MptAttackType::S3 { .. } => 1,
        }
    }
}

/// Attack target
#[derive(Debug, Clone)]
pub struct MptAttackTarget {
    /// Victim key (used to route to target node)
    pub victim_key: [u8; 32],
    /// Attack type
    pub attack_type: MptAttackType,
    /// Target node path information
    pub target_node: MptPathNode,
}

/// Collision cost threshold (nibbles)
pub const COST_THRESHOLD: usize = 13;

// ============================================================================
// Nibble Operations
// ============================================================================

/// Get the nibble at position pos in the key
pub fn get_nibble(key: &[u8; 32], pos: usize) -> u8 {
    let byte_idx = pos / 2;
    if pos % 2 == 0 {
        key[byte_idx] >> 4
    } else {
        key[byte_idx] & 0x0F
    }
}

/// Set the nibble at position pos in the key
pub fn set_nibble(key: &mut [u8; 32], pos: usize, value: u8) {
    let byte_idx = pos / 2;
    if pos % 2 == 0 {
        key[byte_idx] = (key[byte_idx] & 0x0F) | ((value & 0x0F) << 4);
    } else {
        key[byte_idx] = (key[byte_idx] & 0xF0) | (value & 0x0F);
    }
}

/// Convert nibble sequence to key prefix
pub fn nibbles_to_key_prefix(nibbles: &[u8], key: &mut [u8; 32]) {
    for (i, &nibble) in nibbles.iter().enumerate() {
        set_nibble(key, i, nibble);
    }
}

// ============================================================================
// Attack Key Construction
// ============================================================================

/// Construct S1 attack key (Leaf Pushdown)
///
/// Route to Leaf parent node, then diverge at remaining_nibbles boundary
pub fn construct_s1_key(victim_key: &[u8; 32], target: &MptPathNode) -> Option<[u8; 32]> {
    if target.node_type != MptNodeType::Leaf {
        return None;
    }

    // S1 requires reaching the Leaf boundary, then diverge
    // collision_cost = path_length (number of nibbles to match)
    let path_length = target.path_length;

    if path_length > COST_THRESHOLD {
        return None;
    }

    let mut attack_key = *victim_key;

    // Keep first path_length nibbles unchanged (route to Leaf parent node)
    // Use different value at path_length position (first nibble of Leaf remaining_nibbles)
    let victim_nibble = get_nibble(victim_key, path_length);
    let attack_nibble = (victim_nibble + 1) % 16;
    set_nibble(&mut attack_key, path_length, attack_nibble);

    Some(attack_key)
}

/// Construct S2 attack key (Leaf Internal Split)
///
/// Share partial remaining_nibbles, then diverge (depth +2)
pub fn construct_s2_key(victim_key: &[u8; 32], target: &MptPathNode) -> Option<[u8; 32]> {
    if target.node_type != MptNodeType::Leaf {
        return None;
    }

    let suffix_len = target.node_path.len();
    if suffix_len <= 1 {
        return None; // S2 requires suffix_len > 1
    }

    let path_length = target.path_length;
    // S2 collision_cost = path_length + 1
    if path_length + 1 > COST_THRESHOLD {
        return None;
    }

    let mut attack_key = *victim_key;

    // Share first path_length + 1 nibbles (enter Leaf's remaining_nibbles)
    // Diverge at path_length + 1 position
    let split_pos = path_length + 1;
    let victim_nibble = get_nibble(victim_key, split_pos);
    let attack_nibble = (victim_nibble + 1) % 16;
    set_nibble(&mut attack_key, split_pos, attack_nibble);

    Some(attack_key)
}

/// Construct S3 attack key (Extension Split)
///
/// Diverge in the middle of Extension path (depth +1)
pub fn construct_s3_key(victim_key: &[u8; 32], target: &MptPathNode) -> Option<[u8; 32]> {
    if target.node_type != MptNodeType::Extension {
        return None;
    }

    let ext_path_len = target.node_path.len();
    if ext_path_len <= 1 {
        return None; // S3 requires ext_path_len > 1
    }

    let path_length = target.path_length;
    // S3 collision_cost = path_length + 1
    if path_length + 1 > COST_THRESHOLD {
        return None;
    }

    let mut attack_key = *victim_key;

    // Share first path_length + 1 nibbles (enter Extension path)
    // Diverge at path_length + 1 position
    let split_pos = path_length + 1;
    let victim_nibble = get_nibble(victim_key, split_pos);
    let attack_nibble = (victim_nibble + 1) % 16;
    set_nibble(&mut attack_key, split_pos, attack_nibble);

    Some(attack_key)
}

/// Construct attack key based on attack type
pub fn construct_attack_key(target: &MptAttackTarget) -> Option<[u8; 32]> {
    match target.attack_type {
        MptAttackType::S1 { .. } => construct_s1_key(&target.victim_key, &target.target_node),
        MptAttackType::S2 { .. } => construct_s2_key(&target.victim_key, &target.target_node),
        MptAttackType::S3 { .. } => construct_s3_key(&target.victim_key, &target.target_node),
    }
}

// ============================================================================
// Depth Collection
// ============================================================================

/// MPT depth collector trait
pub trait MptDepthCollector {
    /// Collect depths of specified keys
    fn collect_depths(&self, keys: &[[u8; 32]]) -> HashMap<[u8; 32], usize>;

    /// Get path-to-leaf info for key (returns last node on path)
    fn get_leaf_info(&self, key: &[u8; 32]) -> Option<MptPathNode>;

    /// Insert key
    fn insert_key(&mut self, key: &[u8; 32], value: Vec<u8>);

    /// Commit changes
    fn commit(&mut self);

    /// Reset IO statistics (call before measurement starts)
    /// Default implementation does nothing (for backends that don't support IO stats)
    fn reset_io_stats(&self) {}

    /// Get write count since last reset
    /// Returns None if IO stats are not supported
    fn get_write_count(&self) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nibble_ops() {
        let mut key = [0u8; 32];

        // Set nibble 0 (high 4 bits)
        set_nibble(&mut key, 0, 0xA);
        assert_eq!(get_nibble(&key, 0), 0xA);
        assert_eq!(key[0], 0xA0);

        // Set nibble 1 (low 4 bits)
        set_nibble(&mut key, 1, 0x5);
        assert_eq!(get_nibble(&key, 1), 0x5);
        assert_eq!(key[0], 0xA5);
    }
}
