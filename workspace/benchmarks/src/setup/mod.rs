//! Setup module
//!
//! Provides setup logic for various databases, used for benchmark initialization.

pub mod hot;
pub mod lvmt;
pub mod mpt;

pub use hot::{setup_hot, setup_hot_trace, HOTSetup};
pub use lvmt::{setup_lvmt, setup_lvmt_trace, LVMTSetup};
pub use mpt::{setup_mpt, MPTSetup, MptDB};
