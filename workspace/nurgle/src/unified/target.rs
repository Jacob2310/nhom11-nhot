//! NurgleTarget trait definition
//!
//! A unified trait that allows HOT, MPT, and LVMT data structures
//! to share the same attack testing logic.

use std::error::Error as StdError;
use std::fmt;

/// Error type for NurgleTarget operations
#[derive(Debug)]
pub struct NurgleError {
    message: String,
}

impl NurgleError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for NurgleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl StdError for NurgleError {}

impl From<String> for NurgleError {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

impl From<&str> for NurgleError {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

/// A unified trait for data structures that can be targets of Nurgle attacks.
///
/// This trait provides a common interface for HOT, MPT, and LVMT,
/// allowing them to share the same attack testing and analysis logic.
pub trait NurgleTarget {
    /// Checkpoint type for save/restore operations
    type Checkpoint;

    /// Get the depth of a leaf node for the given key.
    ///
    /// Returns `None` if the key does not exist in the structure.
    fn get_leaf_depth(&self, key: &[u8; 32]) -> Option<usize>;

    /// Insert a key-value pair into the structure.
    fn insert(&mut self, key: &[u8; 32], value: Vec<u8>) -> Result<(), NurgleError>;

    /// Check if the structure contains the given key.
    fn contains(&self, key: &[u8; 32]) -> bool;

    /// Save the current state as a checkpoint.
    fn save_state(&self) -> Self::Checkpoint;

    /// Restore the structure to a previously saved checkpoint.
    fn restore_state(&mut self, checkpoint: Self::Checkpoint);

    /// Collect all leaf keys in the structure.
    fn collect_leaf_keys(&self) -> Vec<[u8; 32]>;

    /// Return the name of this data structure (e.g., "HOT", "MPT", "LVMT").
    fn name(&self) -> &'static str;

    /// Commit pending changes to storage.
    ///
    /// For data structures that use journaling (e.g., MPT with JournalDB),
    /// this flushes pending writes to the underlying storage.
    /// For in-memory structures (e.g., HOT), this may be a no-op.
    fn commit(&mut self);
}
