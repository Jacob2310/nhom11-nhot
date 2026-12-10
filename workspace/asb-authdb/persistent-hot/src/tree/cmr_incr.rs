//! D2: Incremental Children Merkle Root (CMR) with cached internal hashes (`I0.3`).
//!
//! Stores `P(m) - 1` internal hashes alongside each cached finalized node, where
//! `P(m) = m.next_power_of_two()`. On a commit changing `t` child entries without changing `m`,
//! recomputes at most `min(t * log2(P), P - 1)` 2-to-1 compressions.

use crate::hash::Hasher;
use crate::node::{
    low_bits_entry_mask, EntryMask, NodeRef, PartialKey, PersistentHOTNode, MAX_FANOUT,
};

/// Cached CMR binary tree internal hashes (`P - 1` 32-byte hashes, 1-indexed heap layout).
#[derive(Debug, Clone)]
pub struct CachedCmr {
    pub leaves_len: usize,
    pub padded_len: usize,
    /// `nodes[0]` is root (`heap_idx = 1`); length is `padded_len.saturating_sub(1)`.
    pub internal_nodes: Box<[[u8; 32]]>,
    pub single_root: [u8; 32],
}

impl CachedCmr {
    /// Approximate heap memory size in bytes (`(P - 1) * 32 + struct header`).
    #[inline]
    pub fn approx_mem_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.internal_nodes.len() * 32
    }

    #[inline]
    pub fn root(&self) -> [u8; 32] {
        if self.padded_len <= 1 {
            self.single_root
        } else {
            self.internal_nodes[0]
        }
    }

    /// Build full CMR cache for `node` (all children must be `NodeRef::Real`).
    pub fn build<H: Hasher>(node: &PersistentHOTNode) -> Self {
        let len = node.len();
        if len == 0 {
            return Self {
                leaves_len: 0,
                padded_len: 0,
                internal_nodes: Vec::new().into_boxed_slice(),
                single_root: PersistentHOTNode::ZERO_HASH,
            };
        }
        let mut leaves = [[0u8; 32]; MAX_FANOUT];
        for i in 0..len {
            match &node.children[i] {
                NodeRef::Real(id) => leaves[i] = *id.content_hash(),
                NodeRef::Temp(_) => panic!("CachedCmr::build called with Temp child"),
            }
        }
        if len == 1 {
            return Self {
                leaves_len: 1,
                padded_len: 1,
                internal_nodes: Vec::new().into_boxed_slice(),
                single_root: leaves[0],
            };
        }

        let padded = len.next_power_of_two();
        let mut nodes = vec![[0u8; 32]; padded - 1].into_boxed_slice();
        let mut combined = [0u8; 64];

        // First internal level right above padded leaves: heap indices [padded/2 .. padded)
        let first_start = padded / 2;
        for offset in 0..first_start {
            let l = if 2 * offset < len { leaves[2 * offset] } else { PersistentHOTNode::ZERO_HASH };
            let r = if 2 * offset + 1 < len { leaves[2 * offset + 1] } else { PersistentHOTNode::ZERO_HASH };
            combined[..32].copy_from_slice(&l);
            combined[32..].copy_from_slice(&r);
            let heap_idx = first_start + offset;
            nodes[heap_idx - 1] = H::hash(&combined);
        }

        // Upper levels bottom-up
        let mut level_start = first_start / 2;
        while level_start >= 1 {
            for offset in 0..level_start {
                let heap_idx = level_start + offset;
                let left = nodes[2 * heap_idx - 1];
                let right = nodes[2 * heap_idx];
                combined[..32].copy_from_slice(&left);
                combined[32..].copy_from_slice(&right);
                nodes[heap_idx - 1] = H::hash(&combined);
            }
            level_start /= 2;
        }

        Self {
            leaves_len: len,
            padded_len: padded,
            internal_nodes: nodes,
            single_root: [0u8; 32],
        }
    }

    /// Incrementally refresh only internal paths above `dirty_mask` child indices.
    /// Requires `node.len() == self.leaves_len` and `self.padded_len >= 2`.
    /// Returns `(new_cmr_root, compressions_performed)`.
    pub fn update_incremental<H: Hasher>(
        &mut self,
        node: &PersistentHOTNode,
        dirty_mask: EntryMask,
    ) -> ([u8; 32], usize) {
        let len = node.len();
        debug_assert_eq!(len, self.leaves_len);
        if len == 0 {
            return (PersistentHOTNode::ZERO_HASH, 0);
        }
        if len == 1 {
            if let NodeRef::Real(id) = &node.children[0] {
                self.single_root = *id.content_hash();
            }
            return (self.single_root, 0);
        }

        let valid_mask = low_bits_entry_mask(len);
        let mut leaf_dirty = dirty_mask & valid_mask;
        if leaf_dirty == 0 {
            return (self.internal_nodes[0], 0);
        }

        let padded = self.padded_len;
        let first_start = padded / 2;
        let mut level_dirty: EntryMask = 0;
        while leaf_dirty != 0 {
            let idx = leaf_dirty.trailing_zeros() as usize;
            leaf_dirty &= leaf_dirty - 1;
            level_dirty |= (1 as EntryMask) << (idx >> 1);
        }

        let mut comps = 0usize;
        let mut combined = [0u8; 64];

        // Level right above leaves
        {
            let mut next_dirty: EntryMask = 0;
            let mut cur = level_dirty;
            while cur != 0 {
                let offset = cur.trailing_zeros() as usize;
                cur &= cur - 1;
                let li = 2 * offset;
                let ri = li + 1;
                let l = if li < len {
                    match &node.children[li] {
                        NodeRef::Real(id) => *id.content_hash(),
                        NodeRef::Temp(_) => panic!("Temp child in CMR update"),
                    }
                } else {
                    PersistentHOTNode::ZERO_HASH
                };
                let r = if ri < len {
                    match &node.children[ri] {
                        NodeRef::Real(id) => *id.content_hash(),
                        NodeRef::Temp(_) => panic!("Temp child in CMR update"),
                    }
                } else {
                    PersistentHOTNode::ZERO_HASH
                };
                combined[..32].copy_from_slice(&l);
                combined[32..].copy_from_slice(&r);
                let heap_idx = first_start + offset;
                self.internal_nodes[heap_idx - 1] = H::hash(&combined);
                comps += 1;
                next_dirty |= (1 as EntryMask) << (offset >> 1);
            }
            level_dirty = next_dirty;
        }

        // Higher internal levels
        let mut level_start = first_start / 2;
        while level_start >= 1 {
            let mut next_dirty: EntryMask = 0;
            let mut cur = level_dirty;
            while cur != 0 {
                let offset = cur.trailing_zeros() as usize;
                cur &= cur - 1;
                let heap_idx = level_start + offset;
                let left = self.internal_nodes[2 * heap_idx - 1];
                let right = self.internal_nodes[2 * heap_idx];
                combined[..32].copy_from_slice(&left);
                combined[32..].copy_from_slice(&right);
                self.internal_nodes[heap_idx - 1] = H::hash(&combined);
                comps += 1;
                next_dirty |= (1 as EntryMask) << (offset >> 1);
            }
            level_dirty = next_dirty;
            level_start /= 2;
        }

        (self.internal_nodes[0], comps)
    }
}

/// Compute node content hash using an already-computed `children_merkle_root`.
#[cfg(target_endian = "little")]
pub fn compute_content_hash_with_cmr<H: Hasher>(
    node: &PersistentHOTNode,
    children_merkle_root: &[u8; 32],
) -> [u8; 32] {
    let len = node.len();
    const BUF_CAP: usize = 32 + MAX_FANOUT * std::mem::size_of::<PartialKey>() + 32 + MAX_FANOUT * 4;
    let mut buf = [0u8; BUF_CAP];
    let spk_bytes = len * std::mem::size_of::<PartialKey>();
    unsafe {
        std::ptr::copy_nonoverlapping(node.extraction_masks.as_ptr() as *const u8, buf.as_mut_ptr(), 32);
        std::ptr::copy_nonoverlapping(
            node.sparse_partial_keys.as_ptr() as *const u8,
            buf.as_mut_ptr().add(32),
            spk_bytes,
        );
    }
    let off1 = 32 + spk_bytes;
    buf[off1..off1 + 32].copy_from_slice(children_merkle_root);
    let off2 = off1 + 32;
    unsafe {
        std::ptr::copy_nonoverlapping(
            node.child_leaf_count.as_ptr() as *const u8,
            buf.as_mut_ptr().add(off2),
            len * 4,
        );
    }
    let total = off2 + len * 4;
    H::hash(&buf[..total])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::Keccak256Hasher;
    use crate::node::NodeId;

    #[test]
    fn test_d2_incremental_cmr_check_c4_all_fanouts() {
        for m in 2..=MAX_FANOUT {
            let mut base = PersistentHOTNode::empty(1);
            for i in 0..m {
                base.push_entry(i as PartialKey, NodeRef::Real(NodeId::leaf(1, &[(i * 7 + 1) as u8; 32])));
            }
            let cmr_template = CachedCmr::build::<Keccak256Hasher>(&base);
            assert_eq!(cmr_template.root(), base.compute_children_merkle_root::<Keccak256Hasher>());

            let p = m.next_power_of_two();
            let log_p = p.trailing_zeros() as usize;

            for t in [1usize, 2, 3, (m / 2).max(1), m] {
                let mut mutated = base.clone();
                let mut cmr = cmr_template.clone();
                let mut mask: EntryMask = 0;
                for j in 0..t.min(m) {
                    let idx = (j * 5 + 3) % m;
                    mutated.children[idx] = NodeRef::Real(NodeId::leaf(2, &[0xA0 ^ (idx as u8); 32]));
                    mask |= (1 as EntryMask) << idx;
                }
                let actual_t = mask.count_ones() as usize;
                let (inc_root, comps) = cmr.update_incremental::<Keccak256Hasher>(&mutated, mask);
                let full_root = mutated.compute_children_merkle_root::<Keccak256Hasher>();
                assert_eq!(inc_root, full_root, "CMR mismatch at m={}, t={}", m, actual_t);
                let bound = (actual_t * log_p).min(p - 1);
                assert!(
                    comps <= bound,
                    "C4 bound violated at m={}, t={}: comps={} > min(t*logP, P-1)={}",
                    m,
                    actual_t,
                    comps,
                    bound
                );
            }
        }
    }
}
