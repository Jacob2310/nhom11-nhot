//! LVMT wrapper for NurgleTarget trait
//!
//! This module provides a wrapper around `LvmtDB` that implements
//! the `NurgleTarget` trait, allowing LVMT to share the same attack
//! testing logic as HOT and MPT.

use lvmt_db::{Key, LvmtDB};

use crate::unified::{NurgleError, NurgleTarget};

/// LVMT wrapper implementing NurgleTarget trait
///
/// Wraps a `LvmtDB` and provides the unified interface for
/// Nurgle attack testing.
///
/// # Checkpoint Behavior
///
/// LVMT does not have native checkpoint/rollback support like some
/// in-memory data structures. The checkpoint mechanism here is
/// simplified:
///
/// - `save_state()`: Records the current epoch and uncommitted count
/// - `restore_state()`: Clears uncommitted changes and restores epoch
///
/// **Important**: This cannot undo already-committed data. For attack
/// testing, avoid calling `commit()` between `save_state()` and
/// `restore_state()` if you need true rollback capability.
pub struct LvmtWrapper {
    /// The underlying LVMT database
    pub db: LvmtDB,
    /// Internal epoch counter for wrapper-level tracking
    epoch: u64,
}

/// LVMT Checkpoint: captures the current epoch and uncommitted state
///
/// **Limitation**: This checkpoint only tracks:
/// - The epoch at checkpoint time
/// - The number of uncommitted entries
///
/// It cannot undo data that has been committed to the underlying kvdb.
/// For attack testing, this is usually sufficient as long as you
/// don't commit between save and restore.
#[derive(Clone, Debug)]
pub struct LvmtCheckpoint {
    /// Epoch at checkpoint time
    pub epoch: u64,
    /// Number of uncommitted entries at checkpoint time
    pub uncommitted_count: usize,
}

impl LvmtWrapper {
    /// Create a new LvmtWrapper from an existing LvmtDB
    pub fn new(db: LvmtDB) -> Self {
        let epoch = db.current_epoch().unwrap_or(0);
        Self { db, epoch }
    }

    /// Get a reference to the underlying database
    pub fn inner(&self) -> &LvmtDB {
        &self.db
    }

    /// Get a mutable reference to the underlying database
    pub fn inner_mut(&mut self) -> &mut LvmtDB {
        &mut self.db
    }

    /// Convert a 32-byte key to LVMT Key type
    fn to_lvmt_key(key: &[u8; 32]) -> Key {
        Key(key.to_vec())
    }
}

impl NurgleTarget for LvmtWrapper {
    /// Checkpoint type: saves epoch and uncommitted count
    type Checkpoint = LvmtCheckpoint;

    /// Get the depth of a leaf node for the given key.
    ///
    /// Uses the `get_key_depth()` method added in Phase 1.
    /// Returns `None` if the key does not exist in the database.
    fn get_leaf_depth(&self, key: &[u8; 32]) -> Option<usize> {
        let lvmt_key = Self::to_lvmt_key(key);
        self.db.get_key_depth(&lvmt_key).ok().flatten()
    }

    /// Insert a key-value pair into the database.
    ///
    /// Note: This only adds to the uncommitted buffer.
    /// Call `commit()` to persist changes.
    fn insert(&mut self, key: &[u8; 32], value: Vec<u8>) -> Result<(), NurgleError> {
        let lvmt_key = Self::to_lvmt_key(key);
        self.db.set(&lvmt_key, value.into_boxed_slice());
        Ok(())
    }

    /// Check if the database contains the given key.
    ///
    /// Returns true if the key exists and has a value.
    fn contains(&self, key: &[u8; 32]) -> bool {
        let lvmt_key = Self::to_lvmt_key(key);
        self.db.get(&lvmt_key).ok().flatten().is_some()
    }

    /// Save the current state as a checkpoint.
    ///
    /// Records the current epoch and uncommitted count.
    /// Use with `restore_state()` to undo uncommitted changes.
    fn save_state(&self) -> Self::Checkpoint {
        LvmtCheckpoint {
            epoch: self.epoch,
            uncommitted_count: self.db.uncommitted_count(),
        }
    }

    /// Restore the database to a previously saved checkpoint.
    ///
    /// This clears all uncommitted changes and restores the epoch.
    ///
    /// **Limitation**: Cannot undo already-committed data.
    /// For proper rollback, avoid calling `commit()` between
    /// `save_state()` and `restore_state()`.
    fn restore_state(&mut self, checkpoint: Self::Checkpoint) {
        self.epoch = checkpoint.epoch;
        // Clear all uncommitted changes
        // Note: if uncommitted_count was non-zero at checkpoint time,
        // we cannot selectively restore those entries, so we clear all
        self.db.clear_uncommitted();
    }

    /// Collect all leaf keys in the database.
    ///
    /// Returns all stored keys as 32-byte arrays.
    fn collect_leaf_keys(&self) -> Vec<[u8; 32]> {
        self.db.collect_all_keys()
    }

    /// Return the name of this data structure.
    fn name(&self) -> &'static str {
        "LVMT"
    }

    /// Commit pending changes to storage.
    ///
    /// Flushes uncommitted key-value pairs to the underlying kvdb.
    fn commit(&mut self) {
        if let Ok(_result) = self.db.commit(self.epoch) {
            self.epoch += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Note: Full tests require LVMT setup with AMTParams
    // which needs the pp directory. These are integration tests.

    #[test]
    fn test_lvmt_key_conversion() {
        let key = [0x12u8; 32];
        let lvmt_key = LvmtWrapper::to_lvmt_key(&key);
        assert_eq!(lvmt_key.0.len(), 32);
        assert_eq!(&lvmt_key.0[..], &key[..]);
    }
}
