//! D1: Handle-arena delta pending nodes (`I0.2`).
//!
//! Represents modifications to finalized nodes as `(base_id, base Arc handle, small entry delta)`
//! instead of cloning the full `PersistentHOTNode` on insert/propagation or moving it during
//! height bucketing.

use std::sync::Arc;

use crate::node::{EntryMask, NodeId, NodeRef, PersistentHOTNode};

/// TempId flag distinguishing delta-pending internal nodes (bit 62) from full pending nodes.
pub const DELTA_FLAG: u64 = 1 << 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingDeltaEntry {
    pub index: u8,
    pub child: NodeRef,
    pub leaf_count: u32,
}

const EMPTY_DELTA_ENTRY: PendingDeltaEntry = PendingDeltaEntry {
    index: 0,
    child: NodeRef::Temp(0),
    leaf_count: 0,
};

/// Compact pending delta over an immutable finalized `PersistentHOTNode`.
/// Stores up to 4 dirty child entries inline (zero heap allocation in the common case).
#[derive(Clone)]
pub struct DeltaPendingNode {
    pub base_id: NodeId,
    pub base: Arc<PersistentHOTNode>,
    #[cfg(feature = "d2")]
    pub base_cmr: Option<Arc<super::cmr_incr::CachedCmr>>,
    #[cfg(feature = "d3")]
    pub base_chain_len: u16,
    pub height: u8,
    pub dirty_mask: EntryMask,
    pub inline_entries: [PendingDeltaEntry; 4],
    pub inline_len: u8,
    pub overflow: Vec<PendingDeltaEntry>,
    /// Populated only if a structural insert/split mutates this same node later in the block.
    pub full_override: Option<Box<PersistentHOTNode>>,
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
            inline_entries: [EMPTY_DELTA_ENTRY; 4],
            inline_len: 0,
            overflow: Vec::new(),
            full_override: None,
        }
    }

    #[inline]
    pub fn entry_count(&self) -> usize {
        self.inline_len as usize + self.overflow.len()
    }

    #[inline]
    pub fn iter_entries(&self) -> impl Iterator<Item = &PendingDeltaEntry> {
        self.inline_entries[..self.inline_len as usize]
            .iter()
            .chain(self.overflow.iter())
    }

    #[inline]
    pub fn iter_entries_mut(&mut self) -> impl Iterator<Item = &mut PendingDeltaEntry> {
        self.inline_entries[..self.inline_len as usize]
            .iter_mut()
            .chain(self.overflow.iter_mut())
    }

    #[inline]
    pub fn set_child(&mut self, index: usize, child: NodeRef, leaf_count: Option<u32>, child_height: Option<u8>) {
        let bit = (1 as EntryMask) << index;
        let already_dirty = (self.dirty_mask & bit) != 0;
        self.dirty_mask |= bit;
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
        let lc = leaf_count.unwrap_or_else(|| {
            if !already_dirty {
                self.base.child_leaf_count[index]
            } else {
                self.child_leaf_count(index)
            }
        });
        let ilen = self.inline_len as usize;
        if already_dirty {
            for e in &mut self.inline_entries[..ilen] {
                if e.index as usize == index {
                    e.child = child;
                    e.leaf_count = lc;
                    return;
                }
            }
            for e in &mut self.overflow {
                if e.index as usize == index {
                    e.child = child;
                    e.leaf_count = lc;
                    return;
                }
            }
        }
        let new_entry = PendingDeltaEntry {
            index: index as u8,
            child,
            leaf_count: lc,
        };
        if ilen < 4 {
            self.inline_entries[ilen] = new_entry;
            self.inline_len += 1;
        } else {
            self.overflow.push(new_entry);
        }
    }

    #[inline]
    pub fn child(&self, index: usize) -> NodeRef {
        if let Some(ref full) = self.full_override {
            return full.children[index];
        }
        if (self.dirty_mask & ((1 as EntryMask) << index)) == 0 {
            return self.base.children[index];
        }
        let ilen = self.inline_len as usize;
        for e in &self.inline_entries[..ilen] {
            if e.index as usize == index {
                return e.child;
            }
        }
        for e in &self.overflow {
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
        if (self.dirty_mask & ((1 as EntryMask) << index)) == 0 {
            return self.base.child_leaf_count[index];
        }
        let ilen = self.inline_len as usize;
        for e in &self.inline_entries[..ilen] {
            if e.index as usize == index {
                return e.leaf_count;
            }
        }
        for e in &self.overflow {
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
            self.full_override = Some(Box::new(self.materialize()));
        }
        self.full_override.as_deref_mut().unwrap()
    }

    #[inline]
    pub fn effective_height(&self) -> u8 {
        self.full_override.as_ref().map_or(self.height, |f| f.height)
    }

    #[inline]
    pub fn materialize(&self) -> PersistentHOTNode {
        if let Some(ref full) = self.full_override {
            return (**full).clone();
        }
        let mut node = (*self.base).clone();
        node.height = self.height;
        let ilen = self.inline_len as usize;
        for e in &self.inline_entries[..ilen] {
            let idx = e.index as usize;
            node.children[idx] = e.child;
            node.child_leaf_count[idx] = e.leaf_count;
        }
        for e in &self.overflow {
            let idx = e.index as usize;
            node.children[idx] = e.child;
            node.child_leaf_count[idx] = e.leaf_count;
        }
        node
    }

    /// Consumes `self` into a materialized `PersistentHOTNode`, avoiding a clone of `base`
    /// when `Arc::strong_count(&self.base) == 1`.
    #[inline]
    pub fn into_materialized(self) -> PersistentHOTNode {
        if let Some(full) = self.full_override {
            return *full;
        }
        let ilen = self.inline_len as usize;
        let inline = self.inline_entries;
        let overflow = self.overflow;
        let height = self.height;
        let mut node = Arc::try_unwrap(self.base).unwrap_or_else(|a| (*a).clone());
        node.height = height;
        for e in &inline[..ilen] {
            let idx = e.index as usize;
            node.children[idx] = e.child;
            node.child_leaf_count[idx] = e.leaf_count;
        }
        for e in &overflow {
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
    pub dirty_mask: EntryMask,
    pub is_restructured: bool,
}
