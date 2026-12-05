//! authdb-evm-bench: revm EVM execution benchmark over AuthDB backends.
//!
//! See `.planning/design.md` for the architectural overview.

pub mod types;
pub mod manifest;
pub mod loader;
pub mod block_meta;
pub mod key_codec;
pub mod adapter;
pub mod cache;
pub mod warmup;
pub mod driver;
pub mod metrics;
pub mod reporter;
