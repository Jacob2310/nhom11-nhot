//! HOT-specific functionality for Nurgle attacks
//!
//! This module provides:
//! - `HotWrapper<H>`: A wrapper around `HOTTree` implementing `NurgleTarget`
//!
//! # Usage
//!
//! ```no_run
//! use std::sync::Arc;
//! use persistent_hot::hash::Blake3Hasher;
//! use persistent_hot::tree::{HashingMode, HOTTree};
//! use nurgle::hot::HotWrapper;
//! use nurgle::unified::NurgleTarget;
//!
//! // Create a HOT tree
//! let db = Arc::new(kvdb_memorydb::create(1));
//! let tree: HOTTree<Blake3Hasher> = HOTTree::with_mode(db, 0, HashingMode::Deferred);
//!
//! // Wrap it for Nurgle testing
//! let mut wrapper = HotWrapper::new(tree);
//!
//! // Use the unified NurgleTarget interface
//! let key = [0u8; 32];
//! wrapper.insert(&key, vec![1, 2, 3]).unwrap();
//! assert!(wrapper.contains(&key));
//! ```

mod wrapper;

pub use wrapper::HotWrapper;
