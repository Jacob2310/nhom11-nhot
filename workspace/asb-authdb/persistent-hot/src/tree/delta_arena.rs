//! D1: Handle-arena delta pending nodes (`I0.2`).
//!
//! Represents modifications to finalized nodes as `(base_id, base Arc handle, small entry delta)`
//! instead of cloning the full `PersistentHOTNode` on insert/propagation or moving it during
//! height bucketing.

use std::sync::Arc;

use crate::node::{NodeId, NodeRef, PersistentHOTNode};

/// TempId flag distinguishing delta-pending internal nodes (bit 62) from full pending nodes.
pub const DELTA_FLAG: u64 = 1 << 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingDeltaEntry {
    pub index: u8,
    pub child: NodeRef,
    pub leaf_count: u32,
}

/// Compact pending delta over an immutable finalized `PersistentHOTNode`.
#[derive(Clone)]
pub struct DeltaPendingNode {
    pub base_id: NodeId,
    pub base: Arc<PersistentHOTNode>,
    #[cfg(feature = "d2")]
    pub base_cmr: Option<Arc<super::cmr_incr::CachedCmr>>,
    #[cfg(feature = "d3")]
    pub base_chain_len: u16,
    pub height: u8,
    pub dirty_mask: u32,
    pub entries: Vec<PendingDeltaEntry>,
    /// Populated only if a structural insert/split mutates this same node later in the block.
    pub full_override: Option<PersistentHOTNode>,
}

impl DeltaPendingNode {
    #[inline]
    pub fn new(
        base_id: NodeId,
        base: Arc<PersistentHOTNode>,
        #[cfg(feature = "d2")] base_cmr: Option<Arc<super::cmr_incr::CachedCmr>>,
        #[cfg(feature = "d3")] base_chain_len: u16,
    ) -> Self {
        let height = base.height;
        Self {
            base_id,
            base,
            #[cfg(feature = "d2")]
            base_cmr,
            #[cfg(feature = "d3")]
            base_chain_len,
            height,
            dirty_mask: 0,
            entries: Vec::with_capacity(2),
            full_override: None,
        }
    }

    #[inline]
    pub fn set_child(&mut self, index: usize, child: NodeRef, leaf_count: Option<u32>, child_height: Option<u8>) {
        self.dirty_mask |= 1u32 << index;
        if let Some(ref mut full) = self.full_override {
            full.children[index] = child;
            if let Some(lc) = leaf_count {
                full.child_leaf_count[index] = lc;
            }
            if let Some(h) = child_height {
                full.height = full.height.max(h + 1);
            }
            self.height = full.height;
            return;
        }
        if let Some(h) = child_height {
            self.height = self.height.max(h + 1);
        }
        let lc = leaf_count.unwrap_or_else(|| self.child_leaf_count(index));
        for e in &mut self.entries {
            if e.index as usize == index {
                e.child = child;
                e.leaf_count = lc;
                return;
            }
        }
        self.entries.push(PendingDeltaEntry {
            index: index as u8,
            child,
            leaf_count: lc,
        });
    }

    #[inline]
    pub fn child(&self, index: usize) -> NodeRef {
        if let Some(ref full) = self.full_override {
            return full.children[index];
        }
        for e in &self.entries {
            if e.index as usize == index {
                return e.child;
            }
        }
        self.base.children[index]
    }

    #[inline]
    pub fn child_leaf_count(&self, index: usize) -> u32 {
        if let Some(ref full) = self.full_override {
            return full.child_leaf_count[index];
        }
        for e in &self.entries {
            if e.index as usize == index {
                return e.leaf_count;
            }
        }
        self.base.child_leaf_count[index]
    }

    #[inline]
    pub fn len(&self) -> usize {
        if let Some(ref full) = self.full_override {
            full.len()
        } else {
            self.base.len()
        }
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        if let Some(ref full) = self.full_override {
            full.is_full()
        } else {
            self.base.is_full()
        }
    }

    #[inline]
    pub fn materialize_mut(&mut self) -> &mut PersistentHOTNode {
        if self.full_override.is_none() {
            self.full_override = Some(self.materialize());
        }
        self.full_override.as_mut().unwrap()
    }

    #[inline]
    pub fn effective_height(&self) -> u8 {
        self.full_override.as_ref().map_or(self.height, |f| f.height)
    }

    #[inline]
    pub fn materialize(&self) -> PersistentHOTNode {
        if let Some(ref full) = self.full_override {
            return full.clone();
        }
        let mut node = (*self.base).clone();
        node.height = self.height;
        for e in &self.entries {
            let idx = e.index as usize;
            node.children[idx] = e.child;
            node.child_leaf_count[idx] = e.leaf_count;
        }
        node
    }
}

/// Optional provenance metadata attached to full `pending_nodes` slots (when structural changes happen).
#[derive(Clone, Default)]
pub struct PendingNodeOrigin {
    pub base_id: Option<NodeId>,
    pub base: Option<Arc<PersistentHOTNode>>,
    #[cfg(feature = "d2")]
    pub base_cmr: Option<Arc<super::cmr_incr::CachedCmr>>,
    #[cfg(feature = "d3")]
    pub base_chain_len: u16,
    pub dirty_mask: u32,
    pub is_restructured: bool,
}
