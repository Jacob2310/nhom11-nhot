//! Cost-model counters for MHOT / N-HOT commit instrumentation (C5, K3.1-K3.3).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Node header bytes in Definition 2: M(32) + CMR(32) + hdr(16) = 80 B.
pub const NODE_HDR_BYTES: u64 = 80;
/// Entry bytes in Definition 2: spk(4) + leaf_cnt(4) + child_ref(40) = 48 B.
pub const NODE_ENTRY_BYTES: u64 = 48;
/// Delta record header bytes in costmodel.py: DELTA0 = 48 (base_hash 32 + version/height 16).
pub const DELTA0_BYTES: u64 = 48;
/// Delta record per-entry bytes in costmodel.py: DELTA1 = 52 (index 4 + entry 48).
pub const DELTA1_BYTES: u64 = 52;

/// Payload bytes of a node with `m` entries: `B(m) = 80 + 48m`.
#[inline]
pub const fn payload_node_bytes(m: usize) -> u64 {
    NODE_HDR_BYTES + NODE_ENTRY_BYTES * (m as u64)
}

/// Total payload bytes moved for one dirty MHOT node: clone + serialize + write = `3 * B(m)`.
#[inline]
pub const fn mhot_dirty_node_bytes(m: usize) -> u64 {
    3 * payload_node_bytes(m)
}

/// Total payload bytes moved for one dirty D1 node (arena delta eliminates clone): `2 * B(m)`.
#[inline]
pub const fn d1_dirty_node_bytes(m: usize) -> u64 {
    2 * payload_node_bytes(m)
}

/// Critical-path payload bytes moved for one dirty N-HOT delta node with `e` changed entries: `3 * (48 + 52 * e)`.
#[inline]
pub const fn nhot_delta_commit_bytes(e: usize) -> u64 {
    3 * (DELTA0_BYTES + DELTA1_BYTES * (e as u64))
}

/// Background consolidator payload bytes rewritten in full for a node with `m` entries: `B(m)`.
#[inline]
pub const fn nhot_consolidation_bytes(m: usize) -> u64 {
    payload_node_bytes(m)
}

/// Snapshot of commit cost counters.
#[derive(Debug, Clone, Default)]
pub struct CommitCostSnapshot {
    pub payload_bytes: u64,
    pub keccak_perms: u64,
    pub dirty_nodes_total: u64,
    pub dirty_by_level: [u64; 16],
    pub cs_max: u64,
    pub bg_consolidated_bytes: u64,
    pub consolidated_nodes: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub max_chain_seen: u64,
    pub phase_leaves_ns: u64,
    pub phase_prepare_levels_ns: u64,
    pub phase_merkle_hash_ns: u64,
    pub phase_encode_ns: u64,
    pub phase_db_write_ns: u64,
    pub phase_cache_update_ns: u64,
    pub phase_consolidator_enq_ns: u64,
}

/// Thread-safe commit cost metrics embedded in `HOTTree`.
#[derive(Debug)]
pub struct CommitCostMetrics {
    pub enabled: AtomicBool,
    pub phase_timing_enabled: AtomicBool,
    pub payload_bytes: AtomicU64,
    pub keccak_perms: AtomicU64,
    pub dirty_nodes_total: AtomicU64,
    pub dirty_by_level: [AtomicU64; 16],
    pub cs_max: AtomicU64,
    pub bg_consolidated_bytes: AtomicU64,
    pub consolidated_nodes: AtomicU64,
    pub cache_hits: AtomicU64,
    pub cache_misses: AtomicU64,
    pub max_chain_seen: AtomicU64,
    pub phase_leaves_ns: AtomicU64,
    pub phase_prepare_levels_ns: AtomicU64,
    pub phase_merkle_hash_ns: AtomicU64,
    pub phase_encode_ns: AtomicU64,
    pub phase_db_write_ns: AtomicU64,
    pub phase_cache_update_ns: AtomicU64,
    pub phase_consolidator_enq_ns: AtomicU64,
}

impl Default for CommitCostMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl CommitCostMetrics {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            phase_timing_enabled: AtomicBool::new(false),
            payload_bytes: AtomicU64::new(0),
            keccak_perms: AtomicU64::new(0),
            dirty_nodes_total: AtomicU64::new(0),
            dirty_by_level: std::array::from_fn(|_| AtomicU64::new(0)),
            cs_max: AtomicU64::new(0),
            bg_consolidated_bytes: AtomicU64::new(0),
            consolidated_nodes: AtomicU64::new(0),
            cache_hits: AtomicU64::new(0),
            cache_misses: AtomicU64::new(0),
            max_chain_seen: AtomicU64::new(0),
            phase_leaves_ns: AtomicU64::new(0),
            phase_prepare_levels_ns: AtomicU64::new(0),
            phase_merkle_hash_ns: AtomicU64::new(0),
            phase_encode_ns: AtomicU64::new(0),
            phase_db_write_ns: AtomicU64::new(0),
            phase_cache_update_ns: AtomicU64::new(0),
            phase_consolidator_enq_ns: AtomicU64::new(0),
        }
    }

    pub fn reset(&self) {
        self.payload_bytes.store(0, Ordering::Relaxed);
        self.keccak_perms.store(0, Ordering::Relaxed);
        self.dirty_nodes_total.store(0, Ordering::Relaxed);
        for c in &self.dirty_by_level {
            c.store(0, Ordering::Relaxed);
        }
        self.cs_max.store(0, Ordering::Relaxed);
        self.bg_consolidated_bytes.store(0, Ordering::Relaxed);
        self.consolidated_nodes.store(0, Ordering::Relaxed);
        self.cache_hits.store(0, Ordering::Relaxed);
        self.cache_misses.store(0, Ordering::Relaxed);
        self.max_chain_seen.store(0, Ordering::Relaxed);
        self.phase_leaves_ns.store(0, Ordering::Relaxed);
        self.phase_prepare_levels_ns.store(0, Ordering::Relaxed);
        self.phase_merkle_hash_ns.store(0, Ordering::Relaxed);
        self.phase_encode_ns.store(0, Ordering::Relaxed);
        self.phase_db_write_ns.store(0, Ordering::Relaxed);
        self.phase_cache_update_ns.store(0, Ordering::Relaxed);
        self.phase_consolidator_enq_ns.store(0, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_mhot_dirty_node(&self, height: u8, m: usize) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        self.payload_bytes
            .fetch_add(mhot_dirty_node_bytes(m), Ordering::Relaxed);
        self.dirty_nodes_total.fetch_add(1, Ordering::Relaxed);
        let idx = (height as usize).min(self.dirty_by_level.len() - 1);
        self.dirty_by_level[idx].fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_dirty_node_bytes(&self, height: u8, bytes: u64) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        self.payload_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.dirty_nodes_total.fetch_add(1, Ordering::Relaxed);
        let idx = (height as usize).min(self.dirty_by_level.len() - 1);
        self.dirty_by_level[idx].fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_changed_entries(&self, count: u64) {
        if self.enabled.load(Ordering::Relaxed) && count > 0 {
            self.cs_max.fetch_max(count, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn record_bg_consolidation(&self, m: usize) {
        if self.enabled.load(Ordering::Relaxed) {
            self.bg_consolidated_bytes
                .fetch_add(nhot_consolidation_bytes(m), Ordering::Relaxed);
            self.consolidated_nodes.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn record_cache_hit(&self, hit: bool) {
        if self.enabled.load(Ordering::Relaxed) {
            if hit {
                self.cache_hits.fetch_add(1, Ordering::Relaxed);
            } else {
                self.cache_misses.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    #[inline]
    pub fn record_chain_len(&self, chain_len: u64) {
        if self.enabled.load(Ordering::Relaxed) && chain_len > 0 {
            self.max_chain_seen.fetch_max(chain_len, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn add_keccak_perms(&self, perms: u64) {
        if self.enabled.load(Ordering::Relaxed) && perms > 0 {
            self.keccak_perms.fetch_add(perms, Ordering::Relaxed);
        }
    }

    pub fn snapshot(&self) -> CommitCostSnapshot {
        let mut by_lvl = [0u64; 16];
        for (i, c) in self.dirty_by_level.iter().enumerate() {
            by_lvl[i] = c.load(Ordering::Relaxed);
        }
        CommitCostSnapshot {
            payload_bytes: self.payload_bytes.load(Ordering::Relaxed),
            keccak_perms: self.keccak_perms.load(Ordering::Relaxed),
            dirty_nodes_total: self.dirty_nodes_total.load(Ordering::Relaxed),
            dirty_by_level: by_lvl,
            cs_max: self.cs_max.load(Ordering::Relaxed),
            bg_consolidated_bytes: self.bg_consolidated_bytes.load(Ordering::Relaxed),
            consolidated_nodes: self.consolidated_nodes.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            cache_misses: self.cache_misses.load(Ordering::Relaxed),
            max_chain_seen: self.max_chain_seen.load(Ordering::Relaxed),
            phase_leaves_ns: self.phase_leaves_ns.load(Ordering::Relaxed),
            phase_prepare_levels_ns: self.phase_prepare_levels_ns.load(Ordering::Relaxed),
            phase_merkle_hash_ns: self.phase_merkle_hash_ns.load(Ordering::Relaxed),
            phase_encode_ns: self.phase_encode_ns.load(Ordering::Relaxed),
            phase_db_write_ns: self.phase_db_write_ns.load(Ordering::Relaxed),
            phase_cache_update_ns: self.phase_cache_update_ns.load(Ordering::Relaxed),
            phase_consolidator_enq_ns: self.phase_consolidator_enq_ns.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::{
        keccak_perms_for_len, reset_keccak_perms, set_keccak_perm_counting, take_keccak_perms,
        Keccak256Hasher,
    };
    use crate::node::{NodeId, NodeRef, PartialKey, PersistentHOTNode, MAX_FANOUT};

    use std::sync::Mutex;
    static PERM_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn test_full_node_cost_matches_costmodel() {
        let _g = PERM_TEST_LOCK.lock().unwrap();
        let mut node = PersistentHOTNode::empty(1);
        for i in 0..MAX_FANOUT {
            let fake_leaf = NodeId::leaf(1, &[i as u8; 32]);
            node.push_entry(i as PartialKey, NodeRef::Real(fake_leaf));
        }
        assert_eq!(node.len(), MAX_FANOUT);

        reset_keccak_perms();
        set_keccak_perm_counting(true);
        let _hash = node.compute_content_hash::<Keccak256Hasher>();
        set_keccak_perm_counting(false);
        let perms = take_keccak_perms();
        let bytes = mhot_dirty_node_bytes(node.len());

        let expected_bytes = 3 * (80 + 48 * (MAX_FANOUT as u64));
        let expected_cmr = (MAX_FANOUT.next_power_of_two() - 1) as u64;
        let spk_stride = std::mem::size_of::<PartialKey>();
        let expected_content = keccak_perms_for_len(64 + (spk_stride + 4) * MAX_FANOUT);
        assert_eq!(bytes, expected_bytes);
        assert_eq!(perms, expected_cmr + expected_content);
        if MAX_FANOUT == 32 {
            assert_eq!(bytes, 4848);
            assert_eq!(perms, 34);
        }
    }

    #[test]
    fn test_mhot_node_cost_all_m_2_to_max() {
        let _g = PERM_TEST_LOCK.lock().unwrap();
        let spk_stride = std::mem::size_of::<PartialKey>();
        for m in 2..=MAX_FANOUT {
            let mut node = PersistentHOTNode::empty(1);
            for i in 0..m {
                let fake_leaf = NodeId::leaf(1, &[i as u8; 32]);
                node.push_entry(i as PartialKey, NodeRef::Real(fake_leaf));
            }
            reset_keccak_perms();
            set_keccak_perm_counting(true);
            let _hash = node.compute_content_hash::<Keccak256Hasher>();
            set_keccak_perm_counting(false);
            let perms = take_keccak_perms();
            let bytes = mhot_dirty_node_bytes(m);

            let expected_bytes = 3 * (80 + 48 * (m as u64));
            let expected_cmr = (m.next_power_of_two() - 1) as u64;
            let expected_content = keccak_perms_for_len(64 + (spk_stride + 4) * m);
            assert_eq!(bytes, expected_bytes, "bytes mismatch at m={}", m);
            assert_eq!(
                perms,
                expected_cmr + expected_content,
                "perms mismatch at m={}",
                m
            );
        }
    }
}
