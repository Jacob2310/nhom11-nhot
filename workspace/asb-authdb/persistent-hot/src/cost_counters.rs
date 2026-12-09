//! Cost-model counters for MHOT / N-HOT commit instrumentation (C5, K3.1-K3.3).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Node header bytes in Definition 2: M(32) + CMR(32) + hdr(16) = 80 B.
pub const NODE_HDR_BYTES: u64 = 80;
/// Entry bytes in Definition 2: spk(4) + leaf_cnt(4) + child_ref(40) = 48 B.
pub const NODE_ENTRY_BYTES: u64 = 48;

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

/// Snapshot of commit cost counters.
#[derive(Debug, Clone, Default)]
pub struct CommitCostSnapshot {
    pub payload_bytes: u64,
    pub keccak_perms: u64,
    pub dirty_nodes_total: u64,
    pub dirty_by_level: [u64; 16],
}

/// Thread-safe commit cost metrics embedded in `HOTTree`.
#[derive(Debug)]
pub struct CommitCostMetrics {
    pub enabled: AtomicBool,
    pub payload_bytes: AtomicU64,
    pub keccak_perms: AtomicU64,
    pub dirty_nodes_total: AtomicU64,
    pub dirty_by_level: [AtomicU64; 16],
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
            payload_bytes: AtomicU64::new(0),
            keccak_perms: AtomicU64::new(0),
            dirty_nodes_total: AtomicU64::new(0),
            dirty_by_level: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    pub fn reset(&self) {
        self.payload_bytes.store(0, Ordering::Relaxed);
        self.keccak_perms.store(0, Ordering::Relaxed);
        self.dirty_nodes_total.store(0, Ordering::Relaxed);
        for c in &self.dirty_by_level {
            c.store(0, Ordering::Relaxed);
        }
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
    use crate::node::{NodeId, NodeRef, PersistentHOTNode};

    #[test]
    fn test_k32_full_node_cost_4848b_34perms() {
        let mut node = PersistentHOTNode::empty(1);
        for i in 0..32usize {
            let fake_leaf = NodeId::leaf(1, &[i as u8; 32]);
            node.push_entry(i as u32, NodeRef::Real(fake_leaf));
        }
        assert_eq!(node.len(), 32);

        reset_keccak_perms();
        set_keccak_perm_counting(true);
        let _hash = node.compute_content_hash::<Keccak256Hasher>();
        set_keccak_perm_counting(false);
        let perms = take_keccak_perms();
        let bytes = mhot_dirty_node_bytes(node.len());

        assert_eq!(bytes, 4848, "1 full k=32 node must be 3*(80+48*32) = 4,848 B");
        assert_eq!(perms, 34, "1 full k=32 node must take 31 + 3 = 34 Keccak permutations");
    }

    #[test]
    fn test_mhot_node_cost_all_m_2_to_32() {
        for m in 2..=32usize {
            let mut node = PersistentHOTNode::empty(1);
            for i in 0..m {
                let fake_leaf = NodeId::leaf(1, &[i as u8; 32]);
                node.push_entry(i as u32, NodeRef::Real(fake_leaf));
            }
            reset_keccak_perms();
            set_keccak_perm_counting(true);
            let _hash = node.compute_content_hash::<Keccak256Hasher>();
            set_keccak_perm_counting(false);
            let perms = take_keccak_perms();
            let bytes = mhot_dirty_node_bytes(m);

            let expected_bytes = 3 * (80 + 48 * (m as u64));
            let expected_cmr = (m.next_power_of_two() - 1) as u64;
            let expected_content = keccak_perms_for_len(64 + 8 * m);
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
