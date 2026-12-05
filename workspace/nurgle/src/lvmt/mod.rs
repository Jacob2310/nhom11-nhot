//! LVMT-specific functionality for Nurgle attacks
//!
//! This module provides:
//! - `LvmtWrapper`: A wrapper around `LvmtDB` implementing `NurgleTarget`
//! - `LvmtShadowState`: Shadow state for attack simulation without commits
//!
//! # Shadow State Usage
//!
//! The shadow state allows simulating LVMT insertions to plan attacks:
//!
//! ```ignore
//! use nurgle::lvmt::{LvmtShadowState, LvmtWrapper};
//! use lvmt_db::LvmtDB;
//!
//! // Get DEPTHS from the actual database configuration
//! let depths = LvmtDB::depths(); // 8 (default), 12, 16, or 20
//!
//! // Initialize from existing database
//! let slot_stats = lvmt_db.collect_node_slot_stats();
//! let mut shadow = LvmtShadowState::from_slot_stats(depths, slot_stats);
//!
//! // Simulate attacks
//! let key = [0u8; 32];
//! let level = shadow.simulate_insert(&key);
//!
//! // Find vulnerable nodes (deepest first, minimum headroom)
//! if let Some((level, sample_key)) = shadow.find_vulnerable(52) {
//!     let prefix = shadow.get_prefix_for_level(&sample_key, level);
//!     println!("Target: level {}, prefix {:?}", level, prefix);
//! }
//! ```
//!
//! # DEPTHS Configuration
//!
//! LVMT uses different DEPTHS values based on feature flags:
//! - Default: 8 bits per level (256 nodes per tree)
//! - `medium_lvmt`: 12 bits (4096 nodes)
//! - `large_lvmt`: 16 bits (65536 nodes)
//! - `huge_lvmt`: 20 bits (1M nodes)
//!
//! The shadow state is parameterized by DEPTHS, so it works with any configuration.

mod shadow_state;
mod smart_attack;
mod wrapper;

pub use shadow_state::LvmtShadowState;
pub use smart_attack::{
    print_smart_attack_results, run_lvmt_smart_attack, LvmtSmartAttackConfig,
    LvmtSmartAttackResult,
};
pub use wrapper::{LvmtCheckpoint, LvmtWrapper};
