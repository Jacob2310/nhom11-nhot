//! Nurgle Attack/Defense Analysis Library
//!
//! Analysis tools for Nurgle attack vulnerability assessment
//! on authenticated data structures (HOT, MPT, LVMT).
//!
//! ## Modules
//!
//! - `common`: Shared utilities (CSV export, statistics)
//! - `mpt`: MPT-specific vulnerability analysis
//! - `unified`: Unified attack interface for multiple data structures
//!
//! ## Example
//!
//! ```no_run
//! use nurgle::mpt::MptTraverser;
//! use nurgle::unified::NurgleTarget;
//! ```

pub mod common;
pub mod hot;
pub mod lvmt;
pub mod mpt;
pub mod unified;
