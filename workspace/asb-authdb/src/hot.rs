//! PersistentHOT AuthDB wrapper for benchmark integration

use kvdb::KeyValueDB;
use persistent_hot::{Blake3Hasher, HashingMode, Keccak256Hasher, HOTTree};
use std::sync::Arc;

/// Column allocation (NodeId unified, leaf/internal nodes share the same column)
const COL: u32 = 0;

/// Create a HOTTree instance using Blake3 hash (better performance, immediate hashing)
#[cfg(feature = "immediate")]
pub fn new_blake3(backend: Arc<dyn KeyValueDB>) -> HOTTree<Blake3Hasher> {
    HOTTree::new(backend, COL)
}

/// Create a HOTTree instance using Blake3 hash (deferred hashing mode)
pub fn new_blake3_deferred(backend: Arc<dyn KeyValueDB>) -> HOTTree<Blake3Hasher> {
    HOTTree::with_mode(backend, COL, HashingMode::Deferred)
}

/// Create a HOTTree instance using Blake3 hash (deferred hashing + async flush mode)
///
/// The HOTTree created by this constructor has the following characteristics:
/// - Deferred hashing: Hash computation is batched after bulk inserts
/// - Async flush: Flush executes in a background thread after commit, not blocking the next epoch
///
/// # Parameters
///
/// - `backend`: kvdb backend
/// - `flush_interval`: flush interval
///   - 0 = flush on every commit (default, safest)
///   - N > 0 = flush every N epochs
///
/// # Usage
///
/// When using through the AuthDB trait:
/// - `commit()` executes flush asynchronously
/// - `flush_all()` waits for all pending flushes to complete and forces sync
///
/// # Example
///
/// ```ignore
/// let tree = new_blake3_async_flush(backend, 10); // flush every 10 epochs
/// // Use through AuthDB trait
/// for epoch in 0..100 {
///     tree.set(key, value);
///     tree.commit(epoch); // async flush
/// }
/// tree.flush_all(); // ensure all data is persisted
/// ```
#[cfg(feature = "async-flush")]
pub fn new_blake3_async_flush(
    backend: Arc<dyn KeyValueDB>,
    flush_interval: usize,
) -> HOTTree<Blake3Hasher> {
    HOTTree::with_mode(backend, COL, HashingMode::Deferred)
        .with_flush_interval(flush_interval)
        .with_async_commit_mode()
}

/// Create a HOTTree instance using Keccak256 hash (Ethereum compatible)
#[cfg(feature = "immediate")]
pub fn new_keccak(backend: Arc<dyn KeyValueDB>) -> HOTTree<Keccak256Hasher> {
    HOTTree::new(backend, COL)
}

/// Create a HOTTree instance using Keccak256 hash (deferred hashing mode)
pub fn new_keccak_deferred(backend: Arc<dyn KeyValueDB>) -> HOTTree<Keccak256Hasher> {
    HOTTree::with_mode(backend, COL, HashingMode::Deferred)
}

/// Create a HOTTree instance using Keccak256 hash (deferred hashing + async flush mode)
///
/// Similar to `new_blake3_async_flush`, but uses Keccak256 hash (Ethereum compatible).
///
/// # Parameters
///
/// - `backend`: kvdb backend
/// - `flush_interval`: flush interval (0 = flush on every commit)
#[cfg(feature = "async-flush")]
#[allow(dead_code)] // Reserved for future HOTKeccakAsyncFlush variant
pub fn new_keccak_async_flush(
    backend: Arc<dyn KeyValueDB>,
    flush_interval: usize,
) -> HOTTree<Keccak256Hasher> {
    HOTTree::with_mode(backend, COL, HashingMode::Deferred)
        .with_flush_interval(flush_interval)
        .with_async_commit_mode()
}
