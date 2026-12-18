//! Hash function abstraction layer
//!
//! Provides modular hash support for easy switching between blake3 and keccak256.
//! This is important for benchmark fairness: performance differences between algorithms can be evaluated separately.
//!
//! # Relationship with C++ HOT
//! The original HOT does not involve hashing because it is a pure in-memory data structure.
//! The persistent version requires content-addressed storage, where each node's ID is the hash of its content.
//! This also provides a foundation for subsequent Merkleization.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tiny_keccak::{Hasher as TinyKeccakHasher, Keccak};

static KECCAK_PERM_COUNTING: AtomicBool = AtomicBool::new(false);
static KECCAK_PERMS_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Enable or disable Keccak-f[1600] permutation counting in `Keccak256Hasher`.
#[inline]
pub fn set_keccak_perm_counting(enabled: bool) {
    KECCAK_PERM_COUNTING.store(enabled, Ordering::SeqCst);
}

/// Reset the global Keccak permutation counter to zero.
#[inline]
pub fn reset_keccak_perms() {
    KECCAK_PERMS_COUNTER.store(0, Ordering::SeqCst);
}

/// Atomically read and reset the Keccak permutation counter.
#[inline]
pub fn take_keccak_perms() -> u64 {
    KECCAK_PERMS_COUNTER.swap(0, Ordering::SeqCst)
}

/// Keccak-f[1600] permutations required to absorb `input_len` bytes at rate 136 B:
/// `ceil((n + 1) / 136) = (n + 136) / 136`.
#[inline]
pub const fn keccak_perms_for_len(input_len: usize) -> u64 {
    ((input_len as u64) + 136) / 136
}

#[inline]
fn record_keccak_perms(input_len: usize) {
    if KECCAK_PERM_COUNTING.load(Ordering::Relaxed) {
        KECCAK_PERMS_COUNTER.fetch_add(keccak_perms_for_len(input_len), Ordering::Relaxed);
    }
}

/// 32-byte hash output type
pub type HashOutput = [u8; 32];

/// Hash function trait
///
/// All implementations must satisfy:
/// 1. Deterministic: same input produces same output
/// 2. Collision resistant: different inputs are extremely unlikely to produce the same output
/// 3. Fixed 32-byte output
pub trait Hasher: Sized {
    /// Compute hash value of input data
    fn hash(data: &[u8]) -> HashOutput;

    /// Return algorithm name (for logging and debugging)
    fn name() -> &'static str;

    /// Parallel commit threshold
    ///
    /// When the number of nodes in a single layer >= this threshold, use parallel processing; otherwise use serial processing.
    /// Based on benchmark tests:
    /// - Blake3: parallel processing starts showing benefits at 750 nodes (1.33x)
    /// - Keccak256: parallel processing starts showing benefits at 200 nodes (1.38x)
    const PARALLEL_THRESHOLD: usize;

    // ===== Incremental Hash API =====

    /// Create new hasher instance
    fn new_hasher() -> Self;

    /// Incrementally update data
    fn update(&mut self, data: &[u8]);

    /// Finalize hash computation
    fn finalize(self) -> HashOutput;
}

/// Blake3 hash implementation
///
/// Characteristics:
/// - Speed: ~10x faster than SHA-256, ~5x faster than keccak256
/// - Security: 256-bit security level
/// - Hardware acceleration: supports SIMD parallel computation
///
/// Recommended for performance-sensitive scenarios.
pub struct Blake3Hasher {
    inner: blake3::Hasher,
}

impl Hasher for Blake3Hasher {
    /// Blake3 parallel threshold: 750 nodes
    /// Benchmark shows parallel processing achieves 1.33x speedup at 750 nodes
    const PARALLEL_THRESHOLD: usize = 750;

    fn hash(data: &[u8]) -> HashOutput {
        blake3::hash(data).into()
    }

    fn name() -> &'static str {
        "blake3"
    }

    fn new_hasher() -> Self {
        Self {
            inner: blake3::Hasher::new(),
        }
    }

    fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    fn finalize(self) -> HashOutput {
        self.inner.finalize().into()
    }
}

/// Keccak256 hash implementation
///
/// Characteristics:
/// - Ethereum ecosystem standard (compatible with H256 type)
/// - ZK-SNARK friendly (partial circuit implementations)
/// - Widely verified security
///
/// Recommended for scenarios requiring compatibility with Ethereum toolchain.
pub struct Keccak256Hasher {
    inner: tiny_keccak::Keccak,
    absorbed_bytes: usize,
}

impl Hasher for Keccak256Hasher {
    /// Keccak256 parallel threshold: 200 nodes
    /// Benchmark shows parallel processing achieves 1.38x speedup at 200 nodes
    const PARALLEL_THRESHOLD: usize = 200;

    fn hash(data: &[u8]) -> HashOutput {
        record_keccak_perms(data.len());
        let mut output = [0u8; 32];
        let mut hasher = Keccak::v256();
        hasher.update(data);
        hasher.finalize(&mut output);
        output
    }

    fn name() -> &'static str {
        "keccak256"
    }

    fn new_hasher() -> Self {
        Self {
            inner: Keccak::v256(),
            absorbed_bytes: 0,
        }
    }

    fn update(&mut self, data: &[u8]) {
        self.absorbed_bytes += data.len();
        self.inner.update(data);
    }

    fn finalize(self) -> HashOutput {
        record_keccak_perms(self.absorbed_bytes);
        let mut output = [0u8; 32];
        self.inner.finalize(&mut output);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ethereum_keccak256_empty_vector() {
        let expected = "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470";
        let h1 = Keccak256Hasher::hash(b"");
        let hex1: String = h1.iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(hex1, expected, "Keccak256 empty vector mismatch");

        let hasher = Keccak256Hasher::new_hasher();
        let h2 = hasher.finalize();
        let hex2: String = h2.iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(hex2, expected, "Keccak256 incremental empty vector mismatch");
    }
}

