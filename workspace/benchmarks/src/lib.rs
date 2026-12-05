//! Proof Benchmark shared module
//!
//! Provides shared code for proof benchmarks, including:
//! - trace: Trace data loading
//! - stats: Statistics utilities
//! - setup: Setup logic for various databases

pub mod setup;
pub mod stats;
pub mod trace;

// Constant configurations
pub const DEFAULT_GROUP_SIZE: usize = 50;
pub const DEFAULT_WARMUP_EPOCHS: usize = 200;
pub const DEFAULT_VALUE_SIZE: usize = 32;
pub const PROOF_SAMPLE_SIZE: usize = 100;
pub const SEED: u64 = 42;

/// Default trace directory
pub const DEFAULT_TRACE_DIR: &str =
    "/home/ubuntu/sipeng/hot-migration/authenticated-storage-benchmarks/trace";
