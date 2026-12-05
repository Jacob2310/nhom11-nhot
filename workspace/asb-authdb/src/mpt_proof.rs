//! MPT Merkle Proof generation and verification
//!
//! Implements EIP-1186 compatible proof format for Merkle Patricia Trie.
//!
//! # TODO: Advanced proof features (research conclusion 2026-02-03)
//!
//! Currently only membership proof is implemented. The following advanced proof features are not yet implemented:
//!
//! ## 1. Non-membership Proof
//! - **Current Status**: No ready-to-use Rust implementation
//! - **Principle**: Prove path reaches dead-end (Branch child is empty/Extension prefix doesn't match)
//! - **Implementation Difficulty**: Medium, can extend existing verify() dead-end detection logic
//! - **Reference**: eth-proof (JS) claims to support null-proofs
//!
//! ## 2. Multi-proof / Batch Proof
//! - **Current Status**: reth_trie has MultiProof, but format is incompatible with RLP
//! - **Principle**: Multiple keys share nodes on path, reduce redundancy
//! - **Implementation Difficulty**: Medium, can reference persistent-hot's MultiProof design
//! - **Reference**: <https://reth.rs/docs/reth_trie_common/struct.MultiProof.html>
//!
//! ## 3. Range Proof
//! - **Current Status**: No Rust implementation, needs porting from go-ethereum
//! - **Principle**: Two boundary proofs + range data reconstruct trie, compare root hash
//! - **Implementation Difficulty**: Large, complex algorithm
//! - **Reference**: <https://github.com/ethereum/go-ethereum/pull/20908>
//!
//! ## External Resources
//! - EIP-1186: <https://eips.ethereum.org/EIPS/eip-1186>
//! - go-ethereum range proof: <https://github.com/ethereum/go-ethereum/pull/21250>
//! - reth_trie: <https://reth.rs/docs/reth_trie/index.html>
//! - alloy-trie: <https://github.com/alloy-rs/trie>

use ethereum_types::H256;
use hash_db::Hasher;
use keccak_hasher::KeccakHasher;
use serde::{Deserialize, Serialize};

/// MPT Merkle Proof
///
/// Contains all information needed to verify a key-value pair exists in a trie.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MPTProof {
    /// The key being proven (original, not hashed)
    pub key: Vec<u8>,

    /// The value at this key
    pub value: Vec<u8>,

    /// RLP-encoded nodes from root to leaf
    /// Order: root -> ... -> leaf
    pub proof_nodes: Vec<Vec<u8>>,
}

/// Errors that can occur during proof verification
#[derive(Debug, Clone, PartialEq)]
pub enum VerifyError {
    /// Node hash doesn't match expected hash
    HashMismatch { expected: H256, actual: H256 },

    /// Path in proof doesn't match key
    PathMismatch,

    /// Proof is incomplete (missing nodes)
    IncompleteProof,

    /// Invalid RLP encoding
    InvalidRlp(String),

    /// Unexpected empty node in proof
    UnexpectedEmpty,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HashMismatch { expected, actual } => {
                write!(f, "hash mismatch: expected {:?}, got {:?}", expected, actual)
            }
            Self::PathMismatch => write!(f, "path mismatch"),
            Self::IncompleteProof => write!(f, "incomplete proof"),
            Self::InvalidRlp(msg) => write!(f, "invalid RLP: {}", msg),
            Self::UnexpectedEmpty => write!(f, "unexpected empty node"),
        }
    }
}

impl std::error::Error for VerifyError {}

impl MPTProof {
    /// Verify the proof against an expected root hash
    ///
    /// Returns true if the proof is valid and the key-value pair exists at the given root.
    pub fn verify(&self, expected_root: &H256) -> Result<bool, VerifyError> {
        if self.proof_nodes.is_empty() {
            return Err(VerifyError::IncompleteProof);
        }

        let mut path = NibblePath::from_key(&self.key);
        let mut expected_hash = *expected_root;

        for node_rlp in self.proof_nodes.iter() {
            // Verify hash matches
            let actual_hash = H256::from_slice(KeccakHasher::hash(node_rlp).as_ref());
            if actual_hash != expected_hash {
                return Err(VerifyError::HashMismatch {
                    expected: expected_hash,
                    actual: actual_hash,
                });
            }

            // Decode and process node
            let node = decode_node(node_rlp)?;

            match node {
                MPTNode::Empty => {
                    return Err(VerifyError::UnexpectedEmpty);
                }

                MPTNode::Leaf { path: leaf_path, value } => {
                    // Leaf must be last node and path must match
                    if path.remaining() == leaf_path.as_slice() {
                        // Value must match
                        return Ok(value == self.value);
                    } else {
                        return Err(VerifyError::PathMismatch);
                    }
                }

                MPTNode::Extension { path: ext_path, child } => {
                    if !path.consume_prefix(&ext_path) {
                        return Err(VerifyError::PathMismatch);
                    }
                    expected_hash = match child {
                        ChildRef::Hash(h) => h,
                        ChildRef::Inline(data) => {
                            // For inline nodes, verify inline data directly
                            return self.verify_inline(&data, &mut path);
                        }
                        ChildRef::Empty => return Err(VerifyError::UnexpectedEmpty),
                    };
                }

                MPTNode::Branch { children, value } => {
                    if path.is_empty() {
                        // Value is at this branch node
                        match value {
                            Some(v) => return Ok(v == self.value),
                            None => return Err(VerifyError::PathMismatch),
                        }
                    }

                    let nibble = path.consume_one().unwrap() as usize;
                    expected_hash = match &children[nibble] {
                        ChildRef::Hash(h) => *h,
                        ChildRef::Inline(data) => {
                            return self.verify_inline(data, &mut path);
                        }
                        ChildRef::Empty => return Err(VerifyError::PathMismatch),
                    };
                }
            }
        }

        Err(VerifyError::IncompleteProof)
    }

    /// Verify an inline node (RLP data embedded directly instead of hash)
    fn verify_inline(&self, data: &[u8], path: &mut NibblePath) -> Result<bool, VerifyError> {
        let node = decode_node(data)?;

        match node {
            MPTNode::Leaf { path: leaf_path, value } => {
                if path.remaining() == leaf_path.as_slice() {
                    Ok(value == self.value)
                } else {
                    Err(VerifyError::PathMismatch)
                }
            }
            MPTNode::Branch { children, value } => {
                if path.is_empty() {
                    match value {
                        Some(v) => Ok(v == self.value),
                        None => Err(VerifyError::PathMismatch),
                    }
                } else {
                    let nibble = path.consume_one().unwrap() as usize;
                    match &children[nibble] {
                        ChildRef::Inline(data) => self.verify_inline(data, path),
                        ChildRef::Empty => Err(VerifyError::PathMismatch),
                        ChildRef::Hash(_) => Err(VerifyError::IncompleteProof),
                    }
                }
            }
            MPTNode::Extension { path: ext_path, child } => {
                // Check if remaining path matches extension prefix
                if !path.consume_prefix(&ext_path) {
                    return Err(VerifyError::PathMismatch);
                }
                // Follow child reference
                match child {
                    ChildRef::Inline(data) => self.verify_inline(&data, path),
                    ChildRef::Empty => Err(VerifyError::PathMismatch),
                    ChildRef::Hash(_) => Err(VerifyError::IncompleteProof),
                }
            }
            MPTNode::Empty => Err(VerifyError::UnexpectedEmpty),
        }
    }
}

/// Nibble path for MPT traversal
///
/// Each byte of a key hash becomes 2 nibbles (4 bits each).
#[derive(Debug, Clone)]
pub struct NibblePath {
    nibbles: Vec<u8>,
    offset: usize,
}

impl NibblePath {
    /// Create nibble path from raw key bytes (no hashing)
    ///
    /// Note: This uses raw key nibbles, not keccak256(key). This matches
    /// the behavior of trie_db which stores keys directly without hashing.
    /// For Ethereum-compatible behavior where keys are hashed, use `from_hashed_key`.
    pub fn from_key(key: &[u8]) -> Self {
        let mut nibbles = Vec::with_capacity(key.len() * 2);
        for byte in key {
            nibbles.push(byte >> 4); // high nibble
            nibbles.push(byte & 0x0f); // low nibble
        }
        Self { nibbles, offset: 0 }
    }

    /// Create nibble path from key using Keccak256 hash
    ///
    /// This is the Ethereum-compatible method where keys are hashed before
    /// being used as trie paths.
    #[allow(dead_code)]
    pub fn from_hashed_key(key: &[u8]) -> Self {
        let hash = KeccakHasher::hash(key);
        let mut nibbles = Vec::with_capacity(64);
        for byte in hash.as_ref() {
            nibbles.push(byte >> 4); // high nibble
            nibbles.push(byte & 0x0f); // low nibble
        }
        Self { nibbles, offset: 0 }
    }

    /// Remaining nibbles not yet consumed
    pub fn remaining(&self) -> &[u8] {
        &self.nibbles[self.offset..]
    }

    /// Check if path is empty
    pub fn is_empty(&self) -> bool {
        self.offset >= self.nibbles.len()
    }

    /// Consume one nibble, return it
    pub fn consume_one(&mut self) -> Option<u8> {
        if self.offset < self.nibbles.len() {
            let nibble = self.nibbles[self.offset];
            self.offset += 1;
            Some(nibble)
        } else {
            None
        }
    }

    /// Consume n nibbles if path starts with given prefix
    /// Returns true if consumed, false if prefix doesn't match
    pub fn consume_prefix(&mut self, prefix: &[u8]) -> bool {
        let remaining = self.remaining();
        if remaining.len() >= prefix.len() && remaining.starts_with(prefix) {
            self.offset += prefix.len();
            true
        } else {
            false
        }
    }
}

/// Decode HP (Hex Prefix) encoded path from RLP
/// Returns (nibbles, is_leaf)
pub fn decode_hp_path(encoded: &[u8]) -> (Vec<u8>, bool) {
    if encoded.is_empty() {
        return (vec![], false);
    }

    let first = encoded[0];
    let is_leaf = (first >> 4) >= 2;
    let is_odd = (first >> 4) % 2 == 1;

    let mut nibbles = Vec::new();

    if is_odd {
        // Odd length: first nibble is part of path
        nibbles.push(first & 0x0f);
    }

    // Rest of bytes: each becomes 2 nibbles
    for byte in &encoded[1..] {
        nibbles.push(byte >> 4);
        nibbles.push(byte & 0x0f);
    }

    (nibbles, is_leaf)
}

use rlp::Rlp;

/// Decoded MPT node types
#[derive(Debug)]
pub enum MPTNode {
    /// Empty node
    Empty,

    /// Leaf node: (partial_path, value)
    Leaf {
        path: Vec<u8>,  // nibbles
        value: Vec<u8>,
    },

    /// Extension node: (partial_path, child_hash)
    Extension {
        path: Vec<u8>,  // nibbles
        child: ChildRef,
    },

    /// Branch node: 16 children + optional value
    Branch {
        children: [ChildRef; 16],
        value: Option<Vec<u8>>,
    },
}

/// Child reference: either a hash (32 bytes) or inline RLP data
#[derive(Debug, Clone)]
pub enum ChildRef {
    Empty,
    Hash(H256),
    Inline(Vec<u8>),
}

impl ChildRef {
    pub fn is_empty(&self) -> bool {
        matches!(self, ChildRef::Empty)
    }
}

/// Decode RLP bytes into MPTNode
pub fn decode_node(rlp_data: &[u8]) -> Result<MPTNode, VerifyError> {
    if rlp_data.is_empty() || rlp_data == [0x80] {
        return Ok(MPTNode::Empty);
    }

    let rlp = Rlp::new(rlp_data);
    let item_count = rlp.item_count()
        .map_err(|e| VerifyError::InvalidRlp(e.to_string()))?;

    match item_count {
        2 => {
            // Leaf or Extension
            let encoded_path: Vec<u8> = rlp.val_at(0)
                .map_err(|e| VerifyError::InvalidRlp(e.to_string()))?;
            let (path, is_leaf) = decode_hp_path(&encoded_path);

            if is_leaf {
                let value: Vec<u8> = rlp.val_at(1)
                    .map_err(|e| VerifyError::InvalidRlp(e.to_string()))?;
                Ok(MPTNode::Leaf { path, value })
            } else {
                let child = decode_child_ref(&rlp.at(1)
                    .map_err(|e| VerifyError::InvalidRlp(e.to_string()))?)?;
                Ok(MPTNode::Extension { path, child })
            }
        }
        17 => {
            // Branch
            let mut children: [ChildRef; 16] = std::array::from_fn(|_| ChildRef::Empty);
            for i in 0..16 {
                children[i] = decode_child_ref(&rlp.at(i)
                    .map_err(|e| VerifyError::InvalidRlp(e.to_string()))?)?;
            }

            let value_rlp = rlp.at(16)
                .map_err(|e| VerifyError::InvalidRlp(e.to_string()))?;
            let value = if value_rlp.is_empty() {
                None
            } else {
                Some(value_rlp.as_val::<Vec<u8>>()
                    .map_err(|e| VerifyError::InvalidRlp(e.to_string()))?)
            };

            Ok(MPTNode::Branch { children, value })
        }
        _ => Err(VerifyError::InvalidRlp(format!("unexpected item count: {}", item_count))),
    }
}

/// Decode a child reference from RLP data
///
/// # RLP Encoding Rules for MPT Child References:
///
/// 1. **Empty node**: RLP empty string (0x80) → `ChildRef::Empty`
///
/// 2. **Hash reference** (node RLP >= 32 bytes, stored by hash):
///    - RLP string prefix 0xa0 (32-byte string) + 32 bytes = 33 bytes total
///    - Example: `[0xa0, hash_byte_0, ..., hash_byte_31]`
///
/// 3. **Inline node** (node RLP < 32 bytes, embedded directly):
///    - The raw RLP of the child node is embedded inline
///    - Per Ethereum Yellow Paper: nodes < 32 bytes are inlined
///
/// # Edge Cases:
/// - `data.len() == 32`: Could theoretically be an inlined 32-byte value,
///   but in practice MPT uses hash references for nodes >= 32 bytes.
///   We treat this as a hash for compatibility with standard implementations.
fn decode_child_ref(rlp: &Rlp) -> Result<ChildRef, VerifyError> {
    if rlp.is_empty() {
        return Ok(ChildRef::Empty);
    }

    let data = rlp.as_raw();
    if data.len() == 33 && data[0] == 0xa0 {
        // Case 2a: Hash with RLP string prefix (0xa0 = 32-byte string header)
        let hash = H256::from_slice(&data[1..33]);
        Ok(ChildRef::Hash(hash))
    } else if data.len() == 32 {
        // Case 2b: Direct 32-byte hash (rare, but possible in some encodings)
        let hash = H256::from_slice(data);
        Ok(ChildRef::Hash(hash))
    } else if data.len() < 32 {
        // Case 3: Inline node (RLP < 32 bytes per Yellow Paper)
        Ok(ChildRef::Inline(data.to_vec()))
    } else {
        // Case 3 extended: Inline node > 32 bytes (non-standard but handle gracefully)
        Ok(ChildRef::Inline(data.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nibble_path_from_key() {
        let key = vec![0x12, 0x34];
        let path = NibblePath::from_key(&key);
        // Raw key bytes -> 2 nibbles per byte
        assert!(!path.is_empty());
        assert_eq!(path.remaining().len(), 4); // 2 bytes = 4 nibbles
        assert_eq!(path.remaining(), &[0x1, 0x2, 0x3, 0x4]);
    }

    #[test]
    fn test_nibble_path_consume() {
        let key = vec![0xab];
        let mut path = NibblePath::from_key(&key);
        let first = path.consume_one().unwrap();
        assert_eq!(first, 0xa); // High nibble of 0xab
        assert_eq!(path.remaining().len(), 1);
        assert_eq!(path.remaining(), &[0xb]);
    }

    #[test]
    fn test_nibble_path_consume_prefix() {
        let key = vec![0x12, 0x34];
        let mut path = NibblePath::from_key(&key);
        let prefix = vec![0x1, 0x2, 0x3];
        assert!(path.consume_prefix(&prefix));
        assert_eq!(path.remaining().len(), 1);
        assert_eq!(path.remaining(), &[0x4]);
    }

    #[test]
    fn test_decode_hp_path_leaf_even() {
        // HP encoded: prefix 0x20 for leaf with even path length
        let encoded = vec![0x20, 0x12, 0x34];
        let (nibbles, is_leaf) = decode_hp_path(&encoded);
        assert!(is_leaf);
        assert_eq!(nibbles, vec![1, 2, 3, 4]);
    }

    #[test]
    fn test_decode_hp_path_leaf_odd() {
        // HP encoded: prefix 0x3X for leaf with odd path length
        let encoded = vec![0x31, 0x23];
        let (nibbles, is_leaf) = decode_hp_path(&encoded);
        assert!(is_leaf);
        assert_eq!(nibbles, vec![1, 2, 3]);
    }

    #[test]
    fn test_decode_hp_path_extension_even() {
        // HP encoded: prefix 0x00 for extension with even path length
        let encoded = vec![0x00, 0xab, 0xcd];
        let (nibbles, is_leaf) = decode_hp_path(&encoded);
        assert!(!is_leaf);
        assert_eq!(nibbles, vec![0xa, 0xb, 0xc, 0xd]);
    }

    #[test]
    fn test_decode_hp_path_extension_odd() {
        // HP encoded: prefix 0x1X for extension with odd path length
        let encoded = vec![0x1a, 0xbc];
        let (nibbles, is_leaf) = decode_hp_path(&encoded);
        assert!(!is_leaf);
        assert_eq!(nibbles, vec![0xa, 0xb, 0xc]);
    }

    #[test]
    fn test_decode_empty_node() {
        let rlp_data = vec![0x80]; // RLP for empty string
        let node = decode_node(&rlp_data).unwrap();
        assert!(matches!(node, MPTNode::Empty));
    }

    #[test]
    fn test_decode_leaf_node() {
        // RLP encode: list of [HP-encoded-path, value]
        // Leaf with path [1,2,3,4] (even) and value "hello"
        // HP: 0x20, 0x12, 0x34
        // RLP: [0xc8, 0x83, 0x20, 0x12, 0x34, 0x85, 'h', 'e', 'l', 'l', 'o']
        let rlp_data = vec![
            0xca, // list header (10 bytes follow)
            0x83, 0x20, 0x12, 0x34, // HP path (3 bytes): leaf, even, [1,2,3,4]
            0x85, 0x68, 0x65, 0x6c, 0x6c, 0x6f, // "hello" (5 bytes)
        ];
        let node = decode_node(&rlp_data).unwrap();
        match node {
            MPTNode::Leaf { path, value } => {
                assert_eq!(path, vec![1, 2, 3, 4]);
                assert_eq!(value, b"hello".to_vec());
            }
            _ => panic!("Expected Leaf node"),
        }
    }

    #[test]
    fn test_decode_extension_node() {
        // Extension with path [a, b] and a 32-byte hash child
        // HP: 0x00, 0xab (extension, even)
        let mut rlp_data = vec![
            0xe4, // list header
            0x82, 0x00, 0xab, // HP path (2 bytes)
            0xa0, // 32-byte string prefix
        ];
        // Add 32 zero bytes for hash
        rlp_data.extend_from_slice(&[0u8; 32]);

        let node = decode_node(&rlp_data).unwrap();
        match node {
            MPTNode::Extension { path, child } => {
                assert_eq!(path, vec![0xa, 0xb]);
                assert!(matches!(child, ChildRef::Hash(_)));
            }
            _ => panic!("Expected Extension node"),
        }
    }

    #[test]
    fn test_proof_verify_incomplete() {
        let proof = MPTProof {
            key: vec![0x01],
            value: vec![0x02],
            proof_nodes: vec![], // Empty proof
        };
        let root = H256::zero();
        let result = proof.verify(&root);
        assert!(matches!(result, Err(VerifyError::IncompleteProof)));
    }

    #[test]
    fn test_proof_verify_hash_mismatch() {
        // Create a simple leaf node RLP
        let rlp_data = vec![
            0xca,
            0x83, 0x20, 0x12, 0x34,
            0x85, 0x68, 0x65, 0x6c, 0x6c, 0x6f,
        ];
        let proof = MPTProof {
            key: vec![0x01],
            value: b"hello".to_vec(),
            proof_nodes: vec![rlp_data],
        };
        // Use wrong root
        let wrong_root = H256::zero();
        let result = proof.verify(&wrong_root);
        assert!(matches!(result, Err(VerifyError::HashMismatch { .. })));
    }

    #[test]
    fn test_proof_verify_single_leaf() {
        // Create a leaf node for key "test" -> value "value"
        // Use raw key nibbles (not hashed), matching trie_db behavior
        let key = b"test".to_vec();
        let value = b"value".to_vec();

        // HP encode the raw key path: 0x20 prefix (leaf, even) + key bytes
        // key "test" = [0x74, 0x65, 0x73, 0x74]
        let mut hp_path = vec![0x20];
        hp_path.extend_from_slice(&key);

        // RLP encode: [hp_path, value]
        let mut encoder = rlp::RlpStream::new_list(2);
        encoder.append(&hp_path);
        encoder.append(&value);
        let rlp_data = encoder.out();

        // Compute correct root (hash of this node)
        let root = H256::from_slice(KeccakHasher::hash(&rlp_data).as_ref());

        let proof = MPTProof {
            key,
            value: value.clone(),
            proof_nodes: vec![rlp_data.to_vec()],
        };

        let result = proof.verify(&root);
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn test_proof_verify_wrong_value() {
        // Same as above but with wrong value in proof
        let key = b"test".to_vec();
        let value = b"value".to_vec();
        let wrong_value = b"wrong".to_vec();

        let mut hp_path = vec![0x20];
        hp_path.extend_from_slice(&key);

        let mut encoder = rlp::RlpStream::new_list(2);
        encoder.append(&hp_path);
        encoder.append(&value);
        let rlp_data = encoder.out();

        let root = H256::from_slice(KeccakHasher::hash(&rlp_data).as_ref());

        // Proof claims wrong value
        let proof = MPTProof {
            key,
            value: wrong_value,
            proof_nodes: vec![rlp_data.to_vec()],
        };

        let result = proof.verify(&root);
        assert!(result.is_ok());
        assert!(!result.unwrap()); // Value mismatch returns Ok(false)
    }
}
