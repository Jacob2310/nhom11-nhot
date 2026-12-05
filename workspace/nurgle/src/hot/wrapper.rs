//! HOT wrapper for NurgleTarget trait
//!
//! This module provides a wrapper around `HOTTree` that implements
//! the `NurgleTarget` trait, allowing HOT to share the same attack
//! testing logic as MPT and LVMT.

use persistent_hot::hash::Hasher;
use persistent_hot::node::NodeRef;
use persistent_hot::tree::HOTTree;

use crate::unified::{NurgleError, NurgleTarget};

/// HOT wrapper implementing NurgleTarget trait
///
/// Wraps a `HOTTree<H>` and provides the unified interface for
/// Nurgle attack testing.
///
/// # Type Parameters
///
/// - `H`: Hash algorithm (e.g., `Blake3Hasher`)
///
/// # Checkpoint Type
///
/// Uses `Option<NodeRef>` as checkpoint, which is returned by
/// `HOTTree::save_root_ref()`.
pub struct HotWrapper<H: Hasher> {
    /// The underlying HOT tree
    pub tree: HOTTree<H>,
}

impl<H: Hasher> HotWrapper<H> {
    /// Create a new HotWrapper from an existing HOTTree
    pub fn new(tree: HOTTree<H>) -> Self {
        Self { tree }
    }

    /// Get a reference to the underlying tree
    pub fn inner(&self) -> &HOTTree<H> {
        &self.tree
    }

    /// Get a mutable reference to the underlying tree
    pub fn inner_mut(&mut self) -> &mut HOTTree<H> {
        &mut self.tree
    }
}

impl<H: Hasher> NurgleTarget for HotWrapper<H> {
    /// Checkpoint type: saves the root_ref state
    type Checkpoint = Option<NodeRef>;

    /// Get the depth of a leaf node for the given key.
    ///
    /// Uses `path_analysis` to get the path from root to leaf,
    /// and returns the path length as the depth.
    ///
    /// Returns `None` if the key does not exist in the tree.
    fn get_leaf_depth(&self, key: &[u8; 32]) -> Option<usize> {
        self.tree
            .path_analysis(key)
            .ok()
            .flatten()
            .map(|path| path.len())
    }

    /// Insert a key-value pair into the tree.
    fn insert(&mut self, key: &[u8; 32], value: Vec<u8>) -> Result<(), NurgleError> {
        self.tree
            .insert(key, value)
            .map_err(|e| NurgleError::new(format!("HOT insert failed: {}", e)))
    }

    /// Check if the tree contains the given key.
    ///
    /// Uses `path_analysis` to check if the key exists.
    fn contains(&self, key: &[u8; 32]) -> bool {
        self.tree
            .path_analysis(key)
            .ok()
            .flatten()
            .is_some()
    }

    /// Save the current state as a checkpoint.
    ///
    /// Returns the current `root_ref` which can be used to restore
    /// the tree to this state later.
    fn save_state(&self) -> Self::Checkpoint {
        self.tree.save_root_ref()
    }

    /// Restore the tree to a previously saved checkpoint.
    ///
    /// Clears all pending state and restores the `root_ref` to
    /// the saved value.
    fn restore_state(&mut self, checkpoint: Self::Checkpoint) {
        self.tree.clear_pending_state();
        self.tree.restore_root_ref(checkpoint);
    }

    /// Collect all leaf keys in the tree.
    fn collect_leaf_keys(&self) -> Vec<[u8; 32]> {
        self.tree.collect_leaf_keys().unwrap_or_default()
    }

    /// Return the name of this data structure.
    fn name(&self) -> &'static str {
        "HOT"
    }

    /// Commit pending changes to storage.
    ///
    /// For HOT with deferred hashing mode, this flushes pending
    /// nodes to the underlying storage.
    fn commit(&mut self) {
        // Use commit_pending() which handles both immediate and deferred modes
        let _ = self.tree.commit_pending();
    }
}
