//! MptExperimentWrapper - MPT tree experiment wrapper
//!
//! Implements MptDepthCollector trait and NurgleTarget trait for dynamic attack experiments.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use hash_db::Hasher;
use kvdb::{IoStats, IoStatsKind, KeyValueDB};
use patricia_trie_ethereum::RlpNodeCodec;
use parity_journaldb::{Algorithm, DBHasher, JournalDB};
use primitive_types::H256;
use trie_db::{NodeCodec, TrieMut};

use asb_authdb::mpt_proof::{decode_node, ChildRef, MPTNode};

use super::dynamic_attack::{MptDepthCollector, MptNodeType, MptPathNode};
use crate::unified::{NurgleError, NurgleTarget};

pub type TrieDBMut<'db> = trie_db::TrieDBMut<'db, DBHasher, RlpNodeCodec<DBHasher>>;

/// MPT experiment wrapper
pub struct MptExperimentWrapper {
    #[allow(dead_code)]
    backing: Arc<dyn KeyValueDB>,
    db: Arc<RefCell<Box<dyn JournalDB>>>,
    root: H256,
    epoch: usize,
}

impl MptExperimentWrapper {
    /// Create a new wrapper
    pub fn new(backend: Arc<dyn KeyValueDB>) -> Self {
        let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
        let db = Arc::new(RefCell::new(db));
        let root = RlpNodeCodec::<DBHasher>::hashed_null_node();

        Self {
            backing: backend,
            db,
            root,
            epoch: 0,
        }
    }

    /// Create a wrapper using memory backend
    pub fn new_in_memory() -> Self {
        let backend = Arc::new(kvdb_memorydb::create(1));
        Self::new(backend)
    }

    /// Create a wrapper using RocksDB backend
    ///
    /// # Arguments
    /// * `path` - RocksDB data directory path
    ///
    /// # Panics
    /// Panics if unable to open RocksDB database
    pub fn new_with_rocksdb(path: &str) -> Self {
        use cfx_kvdb_rocksdb::{CompactionProfile, Database, DatabaseConfig};
        use std::path::Path;

        let mut config = DatabaseConfig::with_columns(1);
        config.memory_budget = Some(256); // 256 MB block cache
        config.compaction = CompactionProfile::auto(Path::new(path));
        config.disable_wal = false;

        let backend = Arc::new(Database::open(&config, path).expect("Failed to open RocksDB"));
        Self::new(backend)
    }

    /// Get root hash
    pub fn root(&self) -> H256 {
        self.root
    }

    /// Reset IO stats (call before starting measurement)
    /// Calling SincePrevious will fetch and reset the counter
    pub fn reset_io_stats(&self) {
        let _ = self.backing.io_stats(IoStatsKind::SincePrevious);
    }

    /// Get IO stats since last reset
    pub fn get_io_stats(&self) -> IoStats {
        self.backing.io_stats(IoStatsKind::SincePrevious)
    }

    /// Get nibble sequence
    fn key_to_nibbles(key: &[u8; 32]) -> Vec<u8> {
        let mut nibbles = Vec::with_capacity(64);
        for byte in key {
            nibbles.push(byte >> 4);
            nibbles.push(byte & 0x0f);
        }
        nibbles
    }

    /// Traverse path and return number of Branch nodes (depth)
    fn get_depth_for_key(&self, key: &[u8; 32]) -> Option<usize> {
        let db = self.db.borrow();
        let hash_db = db.as_hash_db();

        if self.root == RlpNodeCodec::<DBHasher>::hashed_null_node() {
            return None;
        }

        let nibbles = Self::key_to_nibbles(key);
        let mut current_hash = self.root;
        let mut nibble_offset = 0;
        let mut depth = 0;

        loop {
            let node_data = match hash_db.get(&current_hash) {
                Some(data) => data.to_vec(),
                None => return None,
            };

            let node = match decode_node(&node_data) {
                Ok(n) => n,
                Err(_) => return None,
            };

            match node {
                MPTNode::Empty => return None,

                MPTNode::Leaf { path, .. } => {
                    let remaining = &nibbles[nibble_offset..];
                    if remaining == path.as_slice() {
                        return Some(depth);
                    }
                    return None;
                }

                MPTNode::Extension { path, child } => {
                    let remaining = &nibbles[nibble_offset..];
                    if !remaining.starts_with(&path) {
                        return None;
                    }
                    nibble_offset += path.len();

                    current_hash = match child {
                        ChildRef::Hash(h) => h,
                        ChildRef::Inline(_) => return Some(depth),
                        ChildRef::Empty => return None,
                    };
                }

                MPTNode::Branch { children, value } => {
                    depth += 1;

                    if nibble_offset >= nibbles.len() {
                        return if value.is_some() { Some(depth) } else { None };
                    }

                    let nibble = nibbles[nibble_offset] as usize;
                    nibble_offset += 1;

                    current_hash = match &children[nibble] {
                        ChildRef::Hash(h) => *h,
                        ChildRef::Inline(_) => return Some(depth),
                        ChildRef::Empty => return None,
                    };
                }
            }
        }
    }

    /// Check if key exists
    pub fn contains_key(&self, key: &[u8; 32]) -> bool {
        self.get_depth_for_key(key).is_some()
    }

    /// Collect all leaf node keys
    ///
    /// Traverse the entire trie and reconstruct the full 32-byte key for each leaf node
    pub fn collect_all_leaf_keys(&self) -> Vec<[u8; 32]> {
        let db = self.db.borrow();
        let hash_db = db.as_hash_db();

        if self.root == RlpNodeCodec::<DBHasher>::hashed_null_node() {
            return Vec::new();
        }

        let mut keys = Vec::new();
        let mut nibble_path = Vec::with_capacity(64);

        self.collect_leaves_recursive(hash_db, &self.root, &mut nibble_path, &mut keys);

        keys
    }

    /// Recursively traverse and collect leaf keys
    fn collect_leaves_recursive(
        &self,
        hash_db: &dyn hash_db::HashDB<DBHasher, elastic_array::ElasticArray128<u8>>,
        current_hash: &H256,
        nibble_path: &mut Vec<u8>,
        keys: &mut Vec<[u8; 32]>,
    ) {
        let node_data = match hash_db.get(current_hash) {
            Some(data) => data.to_vec(),
            None => return,
        };

        let node = match decode_node(&node_data) {
            Ok(n) => n,
            Err(_) => return,
        };

        match node {
            MPTNode::Empty => {}

            MPTNode::Leaf { path, .. } => {
                // Convert current nibble_path + leaf path to 32-byte key
                let mut full_nibbles = nibble_path.clone();
                full_nibbles.extend(path);

                if full_nibbles.len() == 64 {
                    let key = Self::nibbles_to_key(&full_nibbles);
                    keys.push(key);
                }
            }

            MPTNode::Extension { path, child } => {
                nibble_path.extend(&path);

                match child {
                    ChildRef::Hash(h) => {
                        self.collect_leaves_recursive(hash_db, &h, nibble_path, keys);
                    }
                    ChildRef::Inline(data) => {
                        self.collect_leaves_from_inline(&data, nibble_path, keys);
                    }
                    ChildRef::Empty => {}
                }

                // Backtrack
                nibble_path.truncate(nibble_path.len() - path.len());
            }

            MPTNode::Branch { children, value } => {
                // If branch itself has a value, this represents a 64-nibble key
                if value.is_some() && nibble_path.len() == 64 {
                    let key = Self::nibbles_to_key(nibble_path);
                    keys.push(key);
                }

                for (nibble, child) in children.iter().enumerate() {
                    nibble_path.push(nibble as u8);

                    match child {
                        ChildRef::Hash(h) => {
                            self.collect_leaves_recursive(hash_db, h, nibble_path, keys);
                        }
                        ChildRef::Inline(data) => {
                            self.collect_leaves_from_inline(data, nibble_path, keys);
                        }
                        ChildRef::Empty => {}
                    }

                    nibble_path.pop();
                }
            }
        }
    }

    /// Handle inline nodes
    fn collect_leaves_from_inline(
        &self,
        data: &[u8],
        nibble_path: &mut Vec<u8>,
        keys: &mut Vec<[u8; 32]>,
    ) {
        let node = match decode_node(data) {
            Ok(n) => n,
            Err(_) => return,
        };

        match node {
            MPTNode::Empty => {}

            MPTNode::Leaf { path, .. } => {
                let mut full_nibbles = nibble_path.clone();
                full_nibbles.extend(path);

                if full_nibbles.len() == 64 {
                    let key = Self::nibbles_to_key(&full_nibbles);
                    keys.push(key);
                }
            }

            MPTNode::Extension { path, child } => {
                nibble_path.extend(&path);

                if let ChildRef::Inline(data) = child {
                    self.collect_leaves_from_inline(&data, nibble_path, keys);
                }

                nibble_path.truncate(nibble_path.len() - path.len());
            }

            MPTNode::Branch { children, value } => {
                if value.is_some() && nibble_path.len() == 64 {
                    let key = Self::nibbles_to_key(nibble_path);
                    keys.push(key);
                }

                for (nibble, child) in children.iter().enumerate() {
                    nibble_path.push(nibble as u8);

                    if let ChildRef::Inline(data) = child {
                        self.collect_leaves_from_inline(data, nibble_path, keys);
                    }

                    nibble_path.pop();
                }
            }
        }
    }

    /// Convert 64 nibbles to 32-byte key
    fn nibbles_to_key(nibbles: &[u8]) -> [u8; 32] {
        let mut key = [0u8; 32];
        for i in 0..32 {
            key[i] = (nibbles[i * 2] << 4) | nibbles[i * 2 + 1];
        }
        key
    }

    /// Internal method for executing commit operation (DRY: avoid repeated code)
    fn do_commit(&mut self) {
        use kvdb::DBTransaction;
        let mut batch = DBTransaction::new();
        let mut db = self.db.borrow_mut();

        let _ = db.journal_under(
            &mut batch,
            self.epoch as u64,
            &DBHasher::hash(&self.epoch.to_le_bytes()),
        );
        let _ = db.backing().write(batch);
        db.flush();

        self.epoch += 1;
    }

    /// Get leaf path info for key
    fn get_leaf_path_info(&self, key: &[u8; 32]) -> Option<MptPathNode> {
        let db = self.db.borrow();
        let hash_db = db.as_hash_db();

        if self.root == RlpNodeCodec::<DBHasher>::hashed_null_node() {
            return None;
        }

        let nibbles = Self::key_to_nibbles(key);
        let mut current_hash = self.root;
        let mut nibble_offset = 0;
        let mut path_length = 0;
        let mut node_count = 0; // Track number of nodes traversed for Nurgle attack

        loop {
            let node_data = match hash_db.get(&current_hash) {
                Some(data) => data.to_vec(),
                None => return None,
            };

            let node = match decode_node(&node_data) {
                Ok(n) => n,
                Err(_) => return None,
            };

            match node {
                MPTNode::Empty => return None,

                MPTNode::Leaf { path, .. } => {
                    node_count += 1; // Count the Leaf node
                    let remaining = &nibbles[nibble_offset..];
                    if remaining == path.as_slice() {
                        return Some(MptPathNode {
                            node_type: MptNodeType::Leaf,
                            // Add leaf path length for consistency with inline leaf handling
                            path_length: path_length + path.len(),
                            node_path: path,
                            node_count,
                        });
                    }
                    return None;
                }

                MPTNode::Extension { path, child } => {
                    node_count += 1; // Count the Extension node
                    let remaining = &nibbles[nibble_offset..];
                    if !remaining.starts_with(&path) {
                        return None;
                    }

                    let ext_len = path.len();
                    nibble_offset += ext_len;
                    path_length += ext_len;

                    current_hash = match child {
                        ChildRef::Hash(h) => h,
                        ChildRef::Inline(data) => {
                            if let Ok(inline_node) = decode_node(&data) {
                                if let MPTNode::Leaf { path: leaf_path, .. } = inline_node {
                                    let remaining = &nibbles[nibble_offset..];
                                    if remaining == leaf_path.as_slice() {
                                        return Some(MptPathNode {
                                            node_type: MptNodeType::Leaf,
                                            path_length: path_length + leaf_path.len(),
                                            node_path: leaf_path,
                                            node_count: node_count + 1, // +1 for inline leaf
                                        });
                                    }
                                }
                            }
                            return None;
                        }
                        ChildRef::Empty => return None,
                    };
                }

                MPTNode::Branch { children, value } => {
                    node_count += 1; // Count the Branch node
                    if nibble_offset >= nibbles.len() {
                        if value.is_some() {
                            return Some(MptPathNode {
                                node_type: MptNodeType::Branch,
                                path_length,
                                node_path: vec![],
                                node_count,
                            });
                        }
                        return None;
                    }

                    let nibble = nibbles[nibble_offset] as usize;
                    nibble_offset += 1;
                    path_length += 1;

                    current_hash = match &children[nibble] {
                        ChildRef::Hash(h) => *h,
                        ChildRef::Inline(data) => {
                            if let Ok(inline_node) = decode_node(data) {
                                if let MPTNode::Leaf { path: leaf_path, .. } = inline_node {
                                    let remaining = &nibbles[nibble_offset..];
                                    if remaining == leaf_path.as_slice() {
                                        return Some(MptPathNode {
                                            node_type: MptNodeType::Leaf,
                                            path_length: path_length + leaf_path.len(),
                                            node_path: leaf_path,
                                            node_count: node_count + 1, // +1 for inline leaf
                                        });
                                    }
                                }
                            }
                            return None;
                        }
                        ChildRef::Empty => return None,
                    };
                }
            }
        }
    }
}

impl MptDepthCollector for MptExperimentWrapper {
    fn collect_depths(&self, keys: &[[u8; 32]]) -> HashMap<[u8; 32], usize> {
        let mut depths = HashMap::new();

        for key in keys {
            if let Some(depth) = self.get_depth_for_key(key) {
                depths.insert(*key, depth);
            }
        }

        depths
    }

    fn get_leaf_info(&self, key: &[u8; 32]) -> Option<MptPathNode> {
        self.get_leaf_path_info(key)
    }

    fn insert_key(&mut self, key: &[u8; 32], value: Vec<u8>) {
        let mut db = self.db.borrow_mut();
        let hash_db = db.as_hash_db_mut();

        let mut trie = TrieDBMut::from_existing(hash_db, &mut self.root).unwrap();
        let _ = trie.insert(key.as_slice(), value.as_slice());
    }

    fn commit(&mut self) {
        self.do_commit();
    }

    fn reset_io_stats(&self) {
        let _ = self.backing.io_stats(IoStatsKind::SincePrevious);
    }

    fn get_write_count(&self) -> Option<u64> {
        let stats = self.backing.io_stats(IoStatsKind::SincePrevious);
        Some(stats.writes)
    }
}

// ============================================================================
// NurgleTarget trait implementation
// ============================================================================

/// MPT Checkpoint: saves root hash and epoch
///
/// Note: This is a lightweight checkpoint that only saves root and epoch.
/// Since JournalDB writes are persistent, restore_state can only restore the root pointer,
/// and cannot undo committed writes. This is sufficient for attack testing scenarios.
#[derive(Clone, Debug)]
pub struct MptCheckpoint {
    pub root: H256,
    pub epoch: usize,
}

impl NurgleTarget for MptExperimentWrapper {
    type Checkpoint = MptCheckpoint;

    /// Get leaf node depth
    ///
    /// Returns the number of nodes traversed from root to leaf (Extension + Branch + Leaf)
    fn get_leaf_depth(&self, key: &[u8; 32]) -> Option<usize> {
        // Use node_count (number of nodes) as depth metric
        // This is the correct measure for Nurgle attacks: inserting collision keys increases node count
        self.get_leaf_path_info(key).map(|info| info.node_count)
    }

    /// Insert key-value pair
    fn insert(&mut self, key: &[u8; 32], value: Vec<u8>) -> Result<(), NurgleError> {
        let mut db = self.db.borrow_mut();
        let hash_db = db.as_hash_db_mut();

        let mut trie = TrieDBMut::from_existing(hash_db, &mut self.root)
            .map_err(|e| NurgleError::new(format!("MPT trie error: {:?}", e)))?;

        trie.insert(key.as_slice(), value.as_slice())
            .map_err(|e| NurgleError::new(format!("MPT insert failed: {:?}", e)))?;

        Ok(())
    }

    /// Check if key exists
    fn contains(&self, key: &[u8; 32]) -> bool {
        self.contains_key(key)
    }

    /// Save current state as checkpoint
    fn save_state(&self) -> Self::Checkpoint {
        MptCheckpoint {
            root: self.root,
            epoch: self.epoch,
        }
    }

    /// Restore to previously saved checkpoint
    ///
    /// Note: Only restores root and epoch, committed data in JournalDB will not be undone
    fn restore_state(&mut self, checkpoint: Self::Checkpoint) {
        self.root = checkpoint.root;
        self.epoch = checkpoint.epoch;
    }

    /// Collect all leaf node keys
    fn collect_leaf_keys(&self) -> Vec<[u8; 32]> {
        self.collect_all_leaf_keys()
    }

    /// Return data structure name
    fn name(&self) -> &'static str {
        "MPT"
    }

    /// Commit pending changes to storage
    fn commit(&mut self) {
        self.do_commit();
    }
}
