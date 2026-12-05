//! LVMT Shadow State for Nurgle Attack Simulation
//!
//! This module provides a shadow state that tracks slot filling in LVMT nodes
//! without actually committing changes. This allows the attack algorithm to
//! predict which nodes are vulnerable and plan attacks efficiently.
//!
//! # LVMT Structure
//!
//! - Each level uses DEPTHS bits to index nodes (default: 8 bits = 256 nodes per tree)
//! - Each node can have up to 5 slots (keys)
//! - When a node is full, new keys go to the next level
//!
//! # Data Structure Design
//!
//! Uses a dual-index structure for efficient queries:
//! - `by_slot`: BTreeMap sorted by (Reverse<slot>, index) for O(1) find_vulnerable
//! - `nodes`: HashMap for O(1) node lookup by index
//!
//! # Example
//!
//! ```ignore
//! use nurgle::lvmt::LvmtShadowState;
//!
//! let mut shadow = LvmtShadowState::new(8); // DEPTHS = 8
//!
//! // Simulate inserting keys
//! let key = [0u8; 32];
//! let level = shadow.simulate_insert(&key);
//!
//! // Find vulnerable nodes (slot < 5, one more insert may cause overflow)
//! if let Some((level, sample_key)) = shadow.find_vulnerable(52) {
//!     println!("Vulnerable node at level {}, sample_key: {:?}", level, &sample_key[..4]);
//! }
//! ```

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

/// Maximum number of levels supported
const MAX_LEVELS: usize = 33;

/// A node in the shadow state, storing slot count and a sample key
#[derive(Debug, Clone)]
pub struct Node {
    /// Number of slots filled in this node (0-5)
    pub slot_count: u8,
    /// A sample key that belongs to this node (used to reconstruct prefix)
    pub sample_key: [u8; 32],
}

impl Node {
    /// Create a new node with initial slot count and sample key
    pub fn new(slot_count: u8, sample_key: [u8; 32]) -> Self {
        Self {
            slot_count,
            sample_key,
        }
    }
}

/// Data for a single level, with dual indexing for efficient queries
#[derive(Debug, Clone)]
pub struct LevelData {
    /// Sorted by (Reverse<slot_count>, index) for finding vulnerable nodes
    /// Using Reverse<u8> makes higher slot counts come first in BTreeMap order
    pub by_slot: BTreeMap<(Reverse<u8>, u16), ()>,
    /// Quick lookup by index
    pub nodes: HashMap<u16, Node>,
}

impl LevelData {
    /// Create an empty LevelData
    pub fn new() -> Self {
        Self {
            by_slot: BTreeMap::new(),
            nodes: HashMap::new(),
        }
    }

    /// Check if this level has any nodes
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Get the number of nodes at this level
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Get a node by index
    pub fn get(&self, index: u16) -> Option<&Node> {
        self.nodes.get(&index)
    }

    /// Update by_slot index when a node's slot count changes
    fn update_by_slot_index(&mut self, index: u16, old_slot: Option<u8>, new_slot: u8) {
        if let Some(old) = old_slot {
            self.by_slot.remove(&(Reverse(old), index));
        }
        self.by_slot.insert((Reverse(new_slot), index), ());
    }

    /// Insert or update a node
    ///
    /// If the node exists, updates its slot count and maintains the by_slot index.
    /// If the node doesn't exist, creates it with slot_count=1.
    pub fn insert_or_increment(&mut self, index: u16, sample_key: [u8; 32]) -> u8 {
        if let Some(node) = self.nodes.get_mut(&index) {
            let old_slot = node.slot_count;
            let new_slot = old_slot.saturating_add(1);
            node.slot_count = new_slot;
            self.update_by_slot_index(index, Some(old_slot), new_slot);
            new_slot
        } else {
            self.nodes.insert(index, Node::new(1, sample_key));
            self.update_by_slot_index(index, None, 1);
            1
        }
    }

    /// Set a node with specific slot count (used for from_slot_stats)
    pub fn set_node(&mut self, index: u16, slot_count: u8, sample_key: [u8; 32]) {
        let old_slot = self.nodes.get(&index).map(|n| n.slot_count);
        if let Some(node) = self.nodes.get_mut(&index) {
            node.slot_count = slot_count;
            node.sample_key = sample_key;
        } else {
            self.nodes.insert(index, Node::new(slot_count, sample_key));
        }
        self.update_by_slot_index(index, old_slot, slot_count);
    }

    /// Find the first node with highest slot count
    ///
    /// Returns (index, slot_count) of the node with highest slot count.
    /// Due to Reverse ordering, first() gives us the highest slot.
    pub fn find_highest_slot(&self) -> Option<(u16, u8)> {
        self.by_slot
            .first_key_value()
            .map(|((Reverse(slot), index), _)| (*index, *slot))
    }

    /// Find nodes with exactly the given slot count
    pub fn find_with_slot(&self, target_slot: u8) -> impl Iterator<Item = u16> + '_ {
        // Range from (Reverse(target_slot), 0) to (Reverse(target_slot), u16::MAX)
        self.by_slot
            .range((Reverse(target_slot), 0)..=(Reverse(target_slot), u16::MAX))
            .map(|((_, index), _)| *index)
    }
}

impl Default for LevelData {
    fn default() -> Self {
        Self::new()
    }
}

/// Shadow state for tracking LVMT node slot filling
///
/// This structure mirrors the LVMT's internal slot allocation logic,
/// allowing attack simulation without actual database commits.
///
/// Uses dual-index structure for O(1) vulnerable node queries.
pub struct LvmtShadowState {
    /// Bits per level (DEPTHS constant from lvmt-db)
    depths: usize,

    /// Data for each level (0 to MAX_LEVELS-1)
    levels: Vec<LevelData>,

    /// Highest level with any allocated slots (cached for performance)
    max_active_level: u8,
}

impl LvmtShadowState {
    /// Create a new empty shadow state
    ///
    /// # Arguments
    ///
    /// * `depths` - Number of bits per level (get from `LvmtDB::depths()`)
    pub fn new(depths: usize) -> Self {
        let levels = (0..MAX_LEVELS).map(|_| LevelData::new()).collect();
        Self {
            depths,
            levels,
            max_active_level: 0,
        }
    }

    /// Initialize shadow state from existing slot statistics
    ///
    /// # Arguments
    ///
    /// * `depths` - Number of bits per level
    /// * `slot_stats` - Slot statistics from `LvmtDB::collect_node_slot_stats()`
    ///
    /// Note: The old format used HashMap<Vec<u8>, u8> for prefix -> slot_count.
    /// This function adapts to the new structure by extracting the index from prefix.
    pub fn from_slot_stats(depths: usize, slot_stats: Vec<HashMap<Vec<u8>, u8>>) -> Self {
        let mut state = Self::new(depths);

        for (level, slots) in slot_stats.into_iter().enumerate() {
            if level >= MAX_LEVELS {
                break;
            }

            for (prefix, slot_count) in slots {
                // Extract index from prefix
                let index = Self::extract_index_from_prefix(&prefix, level, depths);

                // Create a sample key from prefix (pad with zeros)
                let mut sample_key = [0u8; 32];
                let copy_len = prefix.len().min(32);
                sample_key[..copy_len].copy_from_slice(&prefix[..copy_len]);

                state.levels[level].set_node(index, slot_count, sample_key);

                if level as u8 > state.max_active_level && slot_count > 0 {
                    state.max_active_level = level as u8;
                }
            }
        }

        state
    }

    /// Extract the index (last DEPTHS bits of prefix) for a given level
    ///
    /// For level L with DEPTHS bits, the index is the bits at position L*DEPTHS to (L+1)*DEPTHS-1
    fn extract_index_from_prefix(prefix: &[u8], level: usize, depths: usize) -> u16 {
        // The prefix contains (level+1) * depths bits
        // The index for this level is the last 'depths' bits of the prefix
        let start_bit = level * depths;
        let byte_offset = start_bit / 8;
        let bit_offset = start_bit % 8;

        if depths == 8 {
            // Simple case: index is just one byte
            if byte_offset < prefix.len() {
                prefix[byte_offset] as u16
            } else {
                0
            }
        } else if depths == 16 {
            // Index is two bytes
            if byte_offset + 1 < prefix.len() {
                ((prefix[byte_offset] as u16) << 8) | (prefix[byte_offset + 1] as u16)
            } else if byte_offset < prefix.len() {
                (prefix[byte_offset] as u16) << 8
            } else {
                0
            }
        } else {
            // General case: extract 'depths' bits starting at start_bit
            // This is a simplified version; for production, handle bit-level extraction
            if byte_offset < prefix.len() {
                let value = if bit_offset == 0 {
                    prefix[byte_offset] as u16
                } else {
                    // Cross byte boundary
                    let high = (prefix[byte_offset] as u16) << bit_offset;
                    let low = if byte_offset + 1 < prefix.len() {
                        (prefix[byte_offset + 1] >> (8 - bit_offset)) as u16
                    } else {
                        0
                    };
                    (high | low) & ((1 << depths) - 1) as u16
                };
                value
            } else {
                0
            }
        }
    }

    /// Get the index for a key at a given level
    ///
    /// The index is the DEPTHS bits at position level*DEPTHS in the key.
    fn get_index_for_level(&self, key: &[u8; 32], level: u8) -> u16 {
        let start_bit = level as usize * self.depths;
        let byte_offset = start_bit / 8;
        let bit_offset = start_bit % 8;

        if self.depths == 8 {
            // Simple case: index is just one byte
            key[byte_offset] as u16
        } else if self.depths == 16 {
            // Index is two bytes
            ((key[byte_offset] as u16) << 8) | (key[byte_offset + 1] as u16)
        } else {
            // General case
            if bit_offset == 0 && self.depths <= 8 {
                (key[byte_offset] >> (8 - self.depths)) as u16
            } else {
                // Cross byte boundary or non-aligned
                let high_bits = (key[byte_offset] as u16) << 8;
                let low_bits = if byte_offset + 1 < 32 {
                    key[byte_offset + 1] as u16
                } else {
                    0
                };
                let combined = high_bits | low_bits;
                ((combined >> (16 - self.depths - bit_offset)) & ((1 << self.depths) - 1)) as u16
            }
        }
    }

    /// Calculate the prefix for a key at a given level
    ///
    /// The prefix consists of the first (level+1) * DEPTHS bits of the key,
    /// stored as bytes (rounded up).
    ///
    /// # Arguments
    ///
    /// * `key` - The 32-byte key
    /// * `level` - The tree level (0 = root level)
    ///
    /// # Returns
    ///
    /// The prefix bytes for the given level
    pub fn get_prefix_for_level(&self, key: &[u8; 32], level: u8) -> Vec<u8> {
        let prefix_bits = (level as usize + 1) * self.depths;
        let prefix_bytes = (prefix_bits + 7) / 8;
        key[..prefix_bytes.min(32)].to_vec()
    }

    /// Get the slot count for a specific node
    ///
    /// # Arguments
    ///
    /// * `level` - The tree level (0 = root level)
    /// * `prefix` - The node prefix (key bits for levels 0..=level)
    pub fn get_slot_count(&self, level: u8, prefix: &[u8]) -> u8 {
        let index = Self::extract_index_from_prefix(prefix, level as usize, self.depths);
        self.levels
            .get(level as usize)
            .and_then(|ld| ld.get(index))
            .map(|n| n.slot_count)
            .unwrap_or(0)
    }

    /// Get the slot count for a node by index
    pub fn get_slot_count_by_index(&self, level: u8, index: u16) -> u8 {
        self.levels
            .get(level as usize)
            .and_then(|ld| ld.get(index))
            .map(|n| n.slot_count)
            .unwrap_or(0)
    }

    /// Simulate inserting a key and return the level it lands on
    ///
    /// This replicates the logic of `VersionTree::allocate_vacant_slot()`:
    /// - Start at level 0
    /// - If node has < 5 slots, allocate there
    /// - Otherwise, try the next level
    ///
    /// # Arguments
    ///
    /// * `key` - The 32-byte key to insert
    ///
    /// # Returns
    ///
    /// The level where the key was allocated (0-31)
    ///
    /// # Panics
    ///
    /// Panics if all levels are full (should never happen in practice)
    pub fn simulate_insert(&mut self, key: &[u8; 32]) -> u8 {
        for level in 0..32u8 {
            let index = self.get_index_for_level(key, level);
            let slot_count = self.get_slot_count_by_index(level, index);

            if slot_count < 5 {
                self.levels[level as usize].insert_or_increment(index, *key);

                if level > self.max_active_level {
                    self.max_active_level = level;
                }

                return level;
            }
        }
        panic!("All levels full - this should never happen");
    }

    /// Find the most vulnerable node for attack
    ///
    /// Vulnerable nodes have fewer available slots (higher slot count < 5).
    /// One more insert on a slot=4 node will cause subsequent keys to go to a higher level.
    ///
    /// Strategy:
    /// 1. **Deepest level first**: Iterate from max_active_level down to 0
    ///    (deeper levels are harder to fill, attacking them is more impactful)
    /// 2. **Minimum headroom first**: At each level, pick the node with highest slot count
    ///    (via `by_slot.first_key_value()` which is sorted by Reverse<slot>)
    /// 3. Only returns nodes at levels that can be precisely targeted
    ///    with the available prefix bits
    ///
    /// # Arguments
    ///
    /// * `max_prefix_bits` - Maximum prefix bits available for targeting
    ///                       (e.g., 52 for 52-bit prefix attack)
    ///
    /// # Returns
    ///
    /// `Some((level, sample_key))` if a vulnerable node is found, `None` otherwise.
    /// The sample_key can be used to reconstruct the prefix for that level.
    pub fn find_vulnerable(&self, max_prefix_bits: usize) -> Option<(u8, [u8; 32])> {
        // To target level L, we need (L+1) * depths bits
        // So max_level = max_prefix_bits / depths - 1
        if self.depths == 0 || max_prefix_bits < self.depths {
            return None;
        }
        let max_level = (max_prefix_bits / self.depths - 1) as u8;

        // Search from deepest to shallowest level (deepest = harder to fill, more impactful)
        for level in (0..=self.max_active_level.min(max_level)).rev() {
            let data = &self.levels[level as usize];

            // Return the node with highest slot count (by_slot is sorted by Reverse<slot>)
            // Priority: slot=5 (immediate overflow) > slot=4 (one insert to overflow) > ...
            // slot=5 means the node is full, next insert will overflow to deeper level
            if let Some((&(Reverse(_slot), index), _)) = data.by_slot.first_key_value() {
                let node = data.nodes.get(&index).unwrap();
                return Some((level, node.sample_key));
            }
        }
        None
    }

    /// Get the current maximum level with any allocated slots
    ///
    /// This represents the "height" of the tree in LVMT terms.
    pub fn max_level(&self) -> u8 {
        self.max_active_level
    }

    /// Get the average level across all allocated slots
    ///
    /// This measures the "depth" distribution of keys.
    pub fn avg_level(&self) -> f64 {
        let mut total_level_sum: u64 = 0;
        let mut total_keys: u64 = 0;

        for (level, level_data) in self.levels.iter().enumerate() {
            for node in level_data.nodes.values() {
                total_level_sum += level as u64 * node.slot_count as u64;
                total_keys += node.slot_count as u64;
            }
        }

        if total_keys == 0 {
            0.0
        } else {
            total_level_sum as f64 / total_keys as f64
        }
    }

    /// Get total number of keys tracked
    pub fn total_keys(&self) -> usize {
        self.levels
            .iter()
            .flat_map(|ld| ld.nodes.values())
            .map(|n| n.slot_count as usize)
            .sum()
    }

    /// Get slot distribution statistics
    ///
    /// Returns (level, nodes_with_1_slot, nodes_with_2_slots, ..., nodes_with_5_slots)
    pub fn slot_distribution(&self) -> Vec<(u8, [u32; 5])> {
        self.levels
            .iter()
            .enumerate()
            .filter(|(_, ld)| !ld.is_empty())
            .map(|(level, ld)| {
                let mut dist = [0u32; 5];
                for node in ld.nodes.values() {
                    let count = node.slot_count;
                    if count > 0 && count <= 5 {
                        dist[count as usize - 1] += 1;
                    }
                }
                (level as u8, dist)
            })
            .collect()
    }

    /// Count vulnerable nodes (slot = 4) at each level
    pub fn count_vulnerable(&self) -> Vec<(u8, usize)> {
        self.levels
            .iter()
            .enumerate()
            .filter_map(|(level, ld)| {
                let count = ld.find_with_slot(4).count();
                if count > 0 {
                    Some((level as u8, count))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Get the depths (bits per level)
    pub fn depths(&self) -> usize {
        self.depths
    }

    /// Get reference to level data
    pub fn get_level(&self, level: u8) -> Option<&LevelData> {
        self.levels.get(level as usize)
    }

    /// Get mutable reference to level data
    pub fn get_level_mut(&mut self, level: u8) -> Option<&mut LevelData> {
        self.levels.get_mut(level as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_shadow_state() {
        let shadow = LvmtShadowState::new(8);
        assert_eq!(shadow.max_level(), 0);
        assert_eq!(shadow.total_keys(), 0);
    }

    #[test]
    fn test_simulate_insert_level_0() {
        let mut shadow = LvmtShadowState::new(8);

        // First 5 keys with same prefix go to level 0
        let key = [0u8; 32];
        for i in 0..5 {
            let mut k = key;
            k[31] = i; // Different suffix, same prefix for level 0
            let level = shadow.simulate_insert(&k);
            assert_eq!(level, 0, "Key {} should go to level 0", i);
        }

        assert_eq!(shadow.total_keys(), 5);
        assert_eq!(shadow.max_level(), 0);
    }

    #[test]
    fn test_simulate_insert_overflow_to_level_1() {
        let mut shadow = LvmtShadowState::new(8);

        // Fill level 0 node (same first byte = same level 0 prefix)
        let key = [0u8; 32];
        for i in 0..5 {
            let mut k = key;
            k[31] = i;
            shadow.simulate_insert(&k);
        }

        // 6th key with same prefix should go to level 1
        let mut k6 = key;
        k6[31] = 5;
        let level = shadow.simulate_insert(&k6);
        assert_eq!(level, 1, "6th key should overflow to level 1");
        assert_eq!(shadow.max_level(), 1);
    }

    #[test]
    fn test_find_vulnerable() {
        let mut shadow = LvmtShadowState::new(8);

        // Insert 4 keys (makes node vulnerable)
        let key = [0u8; 32];
        for i in 0..4 {
            let mut k = key;
            k[31] = i;
            shadow.simulate_insert(&k);
        }

        // Should find vulnerable node at level 0
        let vulnerable = shadow.find_vulnerable(52);
        assert!(vulnerable.is_some());
        let (level, _sample_key) = vulnerable.unwrap();
        assert_eq!(level, 0);
    }

    #[test]
    fn test_avg_level() {
        let mut shadow = LvmtShadowState::new(8);

        // Insert keys at different levels
        // 5 keys at level 0, 1 key at level 1
        let key = [0u8; 32];
        for i in 0..6 {
            let mut k = key;
            k[31] = i;
            shadow.simulate_insert(&k);
        }

        // avg = (0*5 + 1*1) / 6 = 1/6 ≈ 0.167
        let avg = shadow.avg_level();
        assert!((avg - 1.0 / 6.0).abs() < 0.001);
    }

    #[test]
    fn test_prefix_calculation_8bit() {
        let shadow = LvmtShadowState::new(8);

        // Level 0: first 8 bits = 1 byte
        let mut key = [0u8; 32];
        key[0] = 0xAB;
        let prefix0 = shadow.get_prefix_for_level(&key, 0);
        assert_eq!(prefix0.len(), 1);
        assert_eq!(prefix0[0], 0xAB);

        // Level 1: first 16 bits = 2 bytes
        key[1] = 0xCD;
        let prefix1 = shadow.get_prefix_for_level(&key, 1);
        assert_eq!(prefix1.len(), 2);
        assert_eq!(prefix1, vec![0xAB, 0xCD]);

        // Level 2: first 24 bits = 3 bytes
        key[2] = 0xEF;
        let prefix2 = shadow.get_prefix_for_level(&key, 2);
        assert_eq!(prefix2.len(), 3);
    }

    #[test]
    fn test_prefix_calculation_16bit() {
        let shadow = LvmtShadowState::new(16);

        let mut key = [0u8; 32];
        key[0] = 0xAB;
        key[1] = 0xCD;

        // Level 0: first 16 bits = 2 bytes
        let prefix0 = shadow.get_prefix_for_level(&key, 0);
        assert_eq!(prefix0.len(), 2);
        assert_eq!(prefix0, vec![0xAB, 0xCD]);

        // Level 1: first 32 bits = 4 bytes
        key[2] = 0xEF;
        key[3] = 0x12;
        let prefix1 = shadow.get_prefix_for_level(&key, 1);
        assert_eq!(prefix1.len(), 4);
        assert_eq!(prefix1, vec![0xAB, 0xCD, 0xEF, 0x12]);
    }

    #[test]
    fn test_16bit_depths_overflow() {
        let mut shadow = LvmtShadowState::new(16);

        // With 16-bit DEPTHS, same first 2 bytes = same level 0 node
        // Fill level 0 node with 5 keys (same first 2 bytes, different rest)
        for i in 0..5 {
            let mut key = [0u8; 32];
            key[0] = 0xAB;
            key[1] = 0xCD;
            key[31] = i;
            let level = shadow.simulate_insert(&key);
            assert_eq!(level, 0, "Key {} should go to level 0", i);
        }

        // 6th key should overflow to level 1
        let mut key6 = [0u8; 32];
        key6[0] = 0xAB;
        key6[1] = 0xCD;
        key6[31] = 5;
        let level = shadow.simulate_insert(&key6);
        assert_eq!(level, 1, "6th key should overflow to level 1");
    }

    #[test]
    fn test_find_vulnerable_respects_max_prefix_bits() {
        let mut shadow = LvmtShadowState::new(16);

        // Insert 4 keys at level 0 (needs 16 bits to target)
        for i in 0..4 {
            let mut key = [0u8; 32];
            key[0] = 0xAB;
            key[1] = 0xCD;
            key[31] = i;
            shadow.simulate_insert(&key);
        }

        // With 16+ prefix bits, should find vulnerable node at level 0
        assert!(shadow.find_vulnerable(16).is_some());
        let (level, _) = shadow.find_vulnerable(16).unwrap();
        assert_eq!(level, 0);

        // With only 8 prefix bits, can't target level 0 (needs 16 bits)
        // So should return None
        assert!(shadow.find_vulnerable(8).is_none());
    }

    #[test]
    fn test_level_data_by_slot_ordering() {
        let mut ld = LevelData::new();

        // Insert nodes with different slot counts
        ld.set_node(1, 2, [0u8; 32]);
        ld.set_node(2, 4, [0u8; 32]);
        ld.set_node(3, 1, [0u8; 32]);
        ld.set_node(4, 4, [0u8; 32]);

        // find_highest_slot should return the one with slot=4
        let (index, slot) = ld.find_highest_slot().unwrap();
        assert_eq!(slot, 4);
        assert!(index == 2 || index == 4); // Either one with slot=4

        // find_with_slot(4) should return both nodes with slot=4
        let slot4_nodes: Vec<_> = ld.find_with_slot(4).collect();
        assert_eq!(slot4_nodes.len(), 2);
        assert!(slot4_nodes.contains(&2));
        assert!(slot4_nodes.contains(&4));
    }

    #[test]
    fn test_level_data_insert_or_increment() {
        let mut ld = LevelData::new();
        let sample_key = [0u8; 32];

        // First insert creates with slot_count=1
        let slot = ld.insert_or_increment(5, sample_key);
        assert_eq!(slot, 1);
        assert_eq!(ld.get(5).unwrap().slot_count, 1);

        // Second insert increments to 2
        let slot = ld.insert_or_increment(5, sample_key);
        assert_eq!(slot, 2);
        assert_eq!(ld.get(5).unwrap().slot_count, 2);

        // Verify by_slot is updated correctly
        let nodes_with_2: Vec<_> = ld.find_with_slot(2).collect();
        assert_eq!(nodes_with_2, vec![5]);

        let nodes_with_1: Vec<_> = ld.find_with_slot(1).collect();
        assert!(nodes_with_1.is_empty());
    }

    /// Test: Deepest level first strategy
    ///
    /// When multiple levels have vulnerable nodes (slot < 5),
    /// find_vulnerable should return the deepest level first.
    #[test]
    fn test_deep_first_attack() {
        let mut shadow = LvmtShadowState::new(8);

        // Create vulnerable node at level 0 (slot=4)
        // First byte 0x00 = level 0 index 0
        for i in 0..4 {
            let mut key = [0u8; 32];
            key[0] = 0x00; // level 0 index
            key[31] = i;   // unique suffix
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x00), 4);

        // Create vulnerable node at level 2 (slot=4)
        // To get to level 2, we need to fill level 0 and level 1 nodes first
        // Use different prefix: first byte 0x10, second byte 0x20, third byte 0x30
        //
        // Step 1: Fill level 0 node at index 0x10 (5 keys)
        for i in 0..5 {
            let mut key = [0u8; 32];
            key[0] = 0x10; // level 0 index
            key[1] = 0x20; // level 1 index
            key[2] = 0x30; // level 2 index
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x10), 5); // level 0 full

        // Step 2: Fill level 1 node at index 0x20 (5 keys, overflow from level 0)
        for i in 5..10 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[1] = 0x20;
            key[2] = 0x30;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(1, 0x20), 5); // level 1 full

        // Step 3: Create vulnerable node at level 2 (slot=4)
        for i in 10..14 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[1] = 0x20;
            key[2] = 0x30;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(2, 0x30), 4); // level 2 vulnerable

        // Now both level 0 (index 0x00, slot=4) and level 2 (index 0x30, slot=4) are vulnerable
        // find_vulnerable should return level 2 (deeper level)
        let vulnerable = shadow.find_vulnerable(52);
        assert!(vulnerable.is_some(), "Should find a vulnerable node");
        let (level, _sample_key) = vulnerable.unwrap();
        assert_eq!(level, 2, "Should return the deepest vulnerable level (2), not level 0");
    }

    /// Test: Most filled (minimum headroom) priority within same level
    ///
    /// When multiple nodes at the same level have different slot counts,
    /// find_vulnerable should return the one with highest slot count.
    #[test]
    fn test_most_filled_priority() {
        let mut shadow = LvmtShadowState::new(8);

        // Create node at level 0, index 0x00 with slot=2
        for i in 0..2 {
            let mut key = [0u8; 32];
            key[0] = 0x00;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x00), 2);

        // Create node at level 0, index 0x10 with slot=4
        for i in 0..4 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x10), 4);

        // Create node at level 0, index 0x20 with slot=3
        for i in 0..3 {
            let mut key = [0u8; 32];
            key[0] = 0x20;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x20), 3);

        // find_vulnerable should return the node with slot=4 (highest)
        let vulnerable = shadow.find_vulnerable(52);
        assert!(vulnerable.is_some());
        let (level, sample_key) = vulnerable.unwrap();
        assert_eq!(level, 0);
        // The sample key's first byte should be 0x10 (the node with slot=4)
        assert_eq!(sample_key[0], 0x10, "Should return the node with highest slot count (0x10 with slot=4)");
    }

    /// Test: Deterministic results
    ///
    /// Same input sequence should always produce the same find_vulnerable result.
    /// This verifies BTreeMap's deterministic iteration order.
    #[test]
    fn test_deterministic_results() {
        // Run the same scenario multiple times and verify same result
        let mut results = Vec::new();

        for _ in 0..10 {
            let mut shadow = LvmtShadowState::new(8);

            // Insert keys in a specific order
            for prefix in [0x05u8, 0x10, 0x15, 0x20] {
                for i in 0..4 {
                    let mut key = [0u8; 32];
                    key[0] = prefix;
                    key[31] = i;
                    shadow.simulate_insert(&key);
                }
            }

            // Record result
            let vulnerable = shadow.find_vulnerable(52);
            results.push(vulnerable);
        }

        // All results should be identical
        let first = &results[0];
        for (i, result) in results.iter().enumerate() {
            assert_eq!(
                result, first,
                "Run {} produced different result: {:?} vs {:?}",
                i, result, first
            );
        }

        // Also verify we got a valid result
        assert!(first.is_some(), "Should find a vulnerable node");
        let (level, _) = first.as_ref().unwrap();
        assert_eq!(*level, 0, "All nodes are at level 0");
    }

    /// Test: DEPTHS=16 support for find_vulnerable
    ///
    /// Verifies find_vulnerable works correctly with 16-bit depth configuration.
    #[test]
    fn test_depths_16_support() {
        let mut shadow = LvmtShadowState::new(16);

        // With 16-bit DEPTHS, level 0 uses first 2 bytes as index
        // Create vulnerable node at level 0
        for i in 0..4 {
            let mut key = [0u8; 32];
            key[0] = 0xAB;
            key[1] = 0xCD;
            key[31] = i;
            shadow.simulate_insert(&key);
        }

        // Index for level 0 with 16-bit DEPTHS: (0xAB << 8) | 0xCD = 0xABCD
        let index = 0xABCDu16;
        assert_eq!(shadow.get_slot_count_by_index(0, index), 4);

        // find_vulnerable needs at least 16 bits to target level 0
        let vulnerable = shadow.find_vulnerable(16);
        assert!(vulnerable.is_some());
        let (level, sample_key) = vulnerable.unwrap();
        assert_eq!(level, 0);
        assert_eq!(sample_key[0], 0xAB);
        assert_eq!(sample_key[1], 0xCD);

        // With only 15 bits, can't target any level (need 16 for level 0)
        assert!(shadow.find_vulnerable(15).is_none());
    }

    /// Test: Deep first attack with DEPTHS=16
    ///
    /// Similar to test_deep_first_attack but with 16-bit depth.
    #[test]
    fn test_deep_first_attack_depths_16() {
        let mut shadow = LvmtShadowState::new(16);

        // Create vulnerable node at level 0 (slot=4)
        // Index: 0x0000
        for i in 0..4 {
            let mut key = [0u8; 32];
            key[0] = 0x00;
            key[1] = 0x00;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x0000), 4);

        // Create vulnerable node at level 1
        // First, fill level 0 node at index 0x1020
        for i in 0..5 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[1] = 0x20;
            key[2] = 0x30;
            key[3] = 0x40;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x1020), 5); // level 0 full

        // Now add keys that overflow to level 1 (index 0x3040)
        for i in 5..9 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[1] = 0x20;
            key[2] = 0x30;
            key[3] = 0x40;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(1, 0x3040), 4); // level 1 vulnerable

        // find_vulnerable should return level 1 (deeper) not level 0
        // Need 32 bits to target level 1 with 16-bit DEPTHS
        let vulnerable = shadow.find_vulnerable(32);
        assert!(vulnerable.is_some());
        let (level, _sample_key) = vulnerable.unwrap();
        assert_eq!(level, 1, "Should return the deepest vulnerable level (1), not level 0");
    }

    /// Test: Combination of deep-first and most-filled priorities
    ///
    /// When the deepest level has nodes with different slot counts,
    /// should return the deepest level AND the most filled node within it.
    #[test]
    fn test_combined_deep_and_filled_priority() {
        let mut shadow = LvmtShadowState::new(8);

        // Create vulnerable node at level 0 (slot=4)
        for i in 0..4 {
            let mut key = [0u8; 32];
            key[0] = 0x00;
            key[31] = i;
            shadow.simulate_insert(&key);
        }

        // Create filled level 0 and level 1 nodes to enable level 2 access
        // Use prefix 0x10, 0x20, 0x30
        for i in 0..5 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[1] = 0x20;
            key[2] = 0x30;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        for i in 5..10 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[1] = 0x20;
            key[2] = 0x30;
            key[31] = i;
            shadow.simulate_insert(&key);
        }

        // Create level 2 node with slot=2 (index 0x30)
        for i in 10..12 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[1] = 0x20;
            key[2] = 0x30;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(2, 0x30), 2);

        // Create another level 2 node with slot=4 (index 0x40)
        // Need to fill level 0 and level 1 for different prefix
        for i in 0..5 {
            let mut key = [0u8; 32];
            key[0] = 0x50;
            key[1] = 0x60;
            key[2] = 0x40;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        for i in 5..10 {
            let mut key = [0u8; 32];
            key[0] = 0x50;
            key[1] = 0x60;
            key[2] = 0x40;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        for i in 10..14 {
            let mut key = [0u8; 32];
            key[0] = 0x50;
            key[1] = 0x60;
            key[2] = 0x40;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(2, 0x40), 4);

        // find_vulnerable should:
        // 1. Pick level 2 (deepest with vulnerable nodes)
        // 2. Within level 2, pick slot=4 node (index 0x40) over slot=2 node (index 0x30)
        let vulnerable = shadow.find_vulnerable(52);
        assert!(vulnerable.is_some());
        let (level, sample_key) = vulnerable.unwrap();
        assert_eq!(level, 2, "Should return deepest level");
        assert_eq!(sample_key[2], 0x40, "Should return the most filled node at level 2");
    }

    /// Test: find_vulnerable should skip full nodes (slot=5) and find slot=4 nodes
    ///
    /// This tests the fix for the bug where find_vulnerable would skip an entire
    /// level if the first node (highest slot) was full (slot=5).
    #[test]
    fn test_find_vulnerable_skips_full_nodes() {
        let mut shadow = LvmtShadowState::new(8);

        // Create a full node (slot=5) at level 0, index 0x00
        for i in 0..5 {
            let mut key = [0u8; 32];
            key[0] = 0x00;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x00), 5);

        // Create a vulnerable node (slot=4) at level 0, index 0x10
        for i in 0..4 {
            let mut key = [0u8; 32];
            key[0] = 0x10;
            key[31] = i;
            shadow.simulate_insert(&key);
        }
        assert_eq!(shadow.get_slot_count_by_index(0, 0x10), 4);

        // find_vulnerable should find the slot=4 node, NOT skip level 0
        // because the slot=5 node is first in by_slot ordering
        let vulnerable = shadow.find_vulnerable(52);
        assert!(vulnerable.is_some(), "Should find vulnerable node");
        let (level, sample_key) = vulnerable.unwrap();
        assert_eq!(level, 0, "Should find node at level 0");
        assert_eq!(sample_key[0], 0x10, "Should find the slot=4 node (0x10), not the slot=5 node (0x00)");
    }
}
