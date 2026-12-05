//! Unified attack interface module
//!
//! This module provides a unified trait (`NurgleTarget`) that allows
//! different authenticated data structures (HOT, MPT, LVMT) to share
//! the same attack testing and analysis logic.
//!
//! ## Main Components
//!
//! - `NurgleTarget`: Trait for data structures that can be attacked
//! - `UnifiedNurgleConfig`: Configuration for attack experiments
//! - `run_attack_on_target`: Core attack function
//! - `print_results`, `write_csv`: Output functions
//!
//! ## Example
//!
//! ```ignore
//! use nurgle::unified::{
//!     UnifiedNurgleConfig, run_attack_on_target, print_results,
//!     StructureResults, UnifiedNurgleResults,
//! };
//! use nurgle::hot::HotWrapper;
//!
//! let config = UnifiedNurgleConfig::default();
//! let mut hot_wrapper = HotWrapper::new(tree);
//!
//! let results = run_attack_on_target(&mut hot_wrapper, &config);
//! ```

mod experiment;
mod target;

pub use experiment::{
    generate_prefix_matching_key, print_results, print_structure_results,
    run_attack_on_target, write_csv, write_structure_csv, AttackResult,
    InsertionStats, StructureResults, UnifiedNurgleConfig, UnifiedNurgleResults,
    // MPT round-robin attack
    run_mpt_round_robin_attack, print_mpt_round_robin_results, MptRoundRobinResult,
};
pub use target::{NurgleError, NurgleTarget};
