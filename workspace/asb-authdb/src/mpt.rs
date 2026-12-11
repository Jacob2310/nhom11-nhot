use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use hash_db::Hasher;
use kvdb::{DBKey, DBOp, DBTransaction, KeyValueDB};
use patricia_trie_ethereum::RlpNodeCodec;
use primitive_types::H256;
use trie_db::{NodeCodec, Trie, TrieMut};

use parity_journaldb::{
    reset_mpt_metrics, set_mpt_metrics_enabled, snapshot_mpt_metrics, Algorithm, DBHasher,
    JournalDB,
};
use parity_scale_codec::KeyedVec;

use asb_options::Options;
use asb_profile::CounterTrait;
use authdb::AuthDB;

use crate::mpt_proof::{decode_node, ChildRef, MPTNode, MPTProof};

pub type TrieDBMut<'db> = trie_db::TrieDBMut<'db, DBHasher, RlpNodeCodec<DBHasher>>;
pub type TrieDB<'db> = trie_db::TrieDB<'db, DBHasher, RlpNodeCodec<DBHasher>>;

pub struct MptDB {
    backing: Arc<dyn KeyValueDB>,
    db: Arc<RefCell<Box<dyn JournalDB>>>,
    root: H256,
    epoch: usize,
    print_root_period: Option<usize>,
    journal_epoch: usize,
    cost_tracking: bool,
}

fn epoch_hash(epoch: usize) -> H256 {
    DBHasher::hash(&epoch.to_le_bytes())
}

pub(crate) fn new(backend: Arc<dyn KeyValueDB>, opts: &Options) -> MptDB {
    let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
    let db = Arc::new(RefCell::new(db));
    let print_root_period = if opts.print_root {
        Some(opts.report_epoch)
    } else {
        None
    };
    let root = if let Some(value) = backend.get([0u8; 256].to_vec()) {
        H256::from_slice(&value)
    } else {
        RlpNodeCodec::<DBHasher>::hashed_null_node()
    };

    let journal_epoch = 0;

    MptDB {
        db,
        backing: backend,
        root,
        epoch: 0,
        print_root_period,
        journal_epoch,
        cost_tracking: false,
    }
}

impl AuthDB for MptDB {
    // This logic is in function `require_or_from` of OpenEthereum
    fn get(&self, key: Vec<u8>) -> Option<Box<[u8]>> {
        let db = self.db.borrow();
        let hash_db = &db.as_hash_db();

        let trie = TrieDB::new(hash_db, &self.root).unwrap();
        trie.get(key.as_slice())
            .unwrap()
            .map(|x| x.into_vec().into_boxed_slice())
    }

    // This logic is in function `commit` in `ethcore/src/state/run` of OpenEthereum
    fn set(&mut self, key: Vec<u8>, value: Vec<u8>) {
        if self.cost_tracking {
            set_mpt_metrics_enabled(true);
        }
        {
            let mut db = self.db.borrow_mut();
            let hash_db = db.as_hash_db_mut();

            let mut trie = TrieDBMut::from_existing(hash_db, &mut self.root).unwrap();
            trie.insert(key.as_slice(), value.as_slice()).unwrap();
        }
        if self.cost_tracking {
            set_mpt_metrics_enabled(false);
        }
    }

    // This logic is in function `commit` in `ethcore/src/state/run` of OpenEthereum
    fn commit(&mut self, index: usize) {
        self.epoch = index;

        let mut batch = DBTransaction::new();
        let mut db = self.db.borrow_mut();

        // The third parameter is not used in archive journal db. We feed an arbitrary data.
        db.journal_under(&mut batch, index as u64, &epoch_hash(index))
            .unwrap();
        if let Some(old_index) = index.checked_sub(self.journal_epoch) {
            db.mark_canonical(&mut batch, old_index as u64, &epoch_hash(old_index))
                .unwrap();
        }
        db.backing().write(batch).unwrap();
        db.flush();

        if let Some(period) = self.print_root_period {
            if index % period == 0 {
                println!("Root {:?}", self.root);
            }
        }
    }

    fn flush_all(&mut self) {
        let mut batch = DBTransaction::new();
        let mut db = self.db.borrow_mut();
        for i in (0..self.journal_epoch).into_iter().rev() {
            let index = self.epoch - i;
            db.mark_canonical(&mut batch, index as u64, &epoch_hash(index))
                .unwrap();
        }
        batch.ops.push(DBOp::Insert {
            col: 0,
            key: DBKey::from_slice(&[0u8; 256]),
            value: self.root.to_keyed_vec(&[]),
        });
        db.backing().write(batch).unwrap();
        db.flush();
    }

    fn backend(&self) -> Option<&dyn KeyValueDB> {
        Some(&*self.backing)
    }

    fn get_tree_height(&self) -> Option<u32> {
        // MPT tree height is computed via BFS traversal of all nodes to find max depth
        let db = self.db.borrow();
        let hash_db = db.as_hash_db();

        // Check for empty tree
        if self.root == RlpNodeCodec::<DBHasher>::hashed_null_node() {
            return Some(0);
        }

        // BFS traversal to compute max depth
        // Queue element: (node hash, current depth)
        let mut queue: VecDeque<(H256, u32)> = VecDeque::new();
        queue.push_back((self.root, 0));
        let mut max_depth: u32 = 0;

        while let Some((node_hash, depth)) = queue.pop_front() {
            let node_data = match hash_db.get(&node_hash) {
                Some(data) => data,
                None => continue,
            };

            let node = match decode_node(&node_data.to_vec()) {
                Ok(n) => n,
                Err(_) => continue,
            };

            match node {
                MPTNode::Empty => {}
                MPTNode::Leaf { .. } => {
                    // Leaf node, update max depth
                    max_depth = max_depth.max(depth);
                }
                MPTNode::Extension { child, .. } => {
                    // Extension node: continue traversing child, depth unchanged
                    match child {
                        ChildRef::Hash(h) => queue.push_back((h, depth)),
                        ChildRef::Inline(_) => {
                            // Inline node treated as leaf
                            max_depth = max_depth.max(depth);
                        }
                        ChildRef::Empty => {}
                    }
                }
                MPTNode::Branch { children, value } => {
                    // Branch node: traverse all non-empty children, depth +1
                    if value.is_some() {
                        // Branch node has value, treated as leaf
                        max_depth = max_depth.max(depth);
                    }
                    for child in children.iter() {
                        match child {
                            ChildRef::Hash(h) => queue.push_back((*h, depth + 1)),
                            ChildRef::Inline(_) => {
                                // Inline node treated as leaf
                                max_depth = max_depth.max(depth + 1);
                            }
                            ChildRef::Empty => {}
                        }
                    }
                }
            }
        }

        // Tree height = max depth + 1
        Some(max_depth + 1)
    }

    fn set_cost_tracking(&mut self, enabled: bool) {
        self.cost_tracking = enabled;
        set_mpt_metrics_enabled(false);
    }

    fn reset_cost_counters(&mut self) {
        reset_mpt_metrics();
    }

    fn take_cost_counters(&mut self) -> Option<(u64, u64, u64, u64, u64, u64)> {
        let (bytes, perms) = snapshot_mpt_metrics();
        reset_mpt_metrics();
        Some((bytes, perms, 0, 0, 0, 0))
    }
}

impl MptDB {
    /// Generate a Merkle proof for a key
    ///
    /// Returns `Some(MPTProof)` if the key exists, `None` otherwise.
    #[allow(dead_code)]
    pub fn prove(&self, key: Vec<u8>) -> Option<MPTProof> {
        let db = self.db.borrow();
        let hash_db = db.as_hash_db();

        // Convert key bytes to nibbles (trie_db uses raw key, not hash)
        let mut nibbles = Vec::with_capacity(key.len() * 2);
        for byte in &key {
            nibbles.push(byte >> 4);
            nibbles.push(byte & 0x0f);
        }

        let mut proof_nodes = Vec::new();
        let mut current_hash = self.root;
        let mut nibble_offset = 0;

        loop {
            // Get node data from hash db
            let node_data = hash_db.get(&current_hash)?;

            // Collect this node for the proof (convert ElasticArray to Vec)
            let node_bytes = node_data.to_vec();
            proof_nodes.push(node_bytes.clone());

            // Decode the node
            let node = decode_node(&node_bytes).ok()?;

            match node {
                MPTNode::Empty => {
                    return None;
                }

                MPTNode::Leaf { path: leaf_path, value } => {
                    // Check if remaining path matches
                    let remaining = &nibbles[nibble_offset..];
                    if remaining == leaf_path.as_slice() {
                        return Some(MPTProof {
                            key,
                            value,
                            proof_nodes,
                        });
                    } else {
                        return None;
                    }
                }

                MPTNode::Extension { path: ext_path, child } => {
                    // Check if path matches extension
                    let remaining = &nibbles[nibble_offset..];
                    if remaining.len() < ext_path.len() {
                        return None;
                    }
                    if !remaining.starts_with(&ext_path) {
                        return None;
                    }
                    nibble_offset += ext_path.len();

                    // Get next hash
                    current_hash = match child {
                        ChildRef::Hash(h) => h,
                        ChildRef::Inline(data) => {
                            // For inline nodes, decode directly
                            return self.prove_inline(&data, key, &nibbles, nibble_offset, proof_nodes);
                        }
                        ChildRef::Empty => return None,
                    };
                }

                MPTNode::Branch { children, value } => {
                    if nibble_offset >= nibbles.len() {
                        // Value is at this branch node
                        match value {
                            Some(v) => {
                                return Some(MPTProof {
                                    key,
                                    value: v,
                                    proof_nodes,
                                });
                            }
                            None => return None,
                        }
                    }

                    let nibble = nibbles[nibble_offset] as usize;
                    nibble_offset += 1;

                    current_hash = match &children[nibble] {
                        ChildRef::Hash(h) => *h,
                        ChildRef::Inline(data) => {
                            return self.prove_inline(data, key, &nibbles, nibble_offset, proof_nodes);
                        }
                        ChildRef::Empty => return None,
                    };
                }
            }
        }
    }

    /// Handle inline node during proof generation
    #[allow(dead_code)]
    fn prove_inline(
        &self,
        data: &[u8],
        key: Vec<u8>,
        nibbles: &[u8],
        mut nibble_offset: usize,
        proof_nodes: Vec<Vec<u8>>,
    ) -> Option<MPTProof> {
        let node = decode_node(data).ok()?;

        match node {
            MPTNode::Leaf { path: leaf_path, value } => {
                let remaining = &nibbles[nibble_offset..];
                if remaining == leaf_path.as_slice() {
                    Some(MPTProof {
                        key,
                        value,
                        proof_nodes,
                    })
                } else {
                    None
                }
            }
            MPTNode::Branch { children, value } => {
                if nibble_offset >= nibbles.len() {
                    match value {
                        Some(v) => Some(MPTProof {
                            key,
                            value: v,
                            proof_nodes,
                        }),
                        None => None,
                    }
                } else {
                    let nibble = nibbles[nibble_offset] as usize;
                    nibble_offset += 1;

                    match &children[nibble] {
                        ChildRef::Inline(data) => {
                            self.prove_inline(data, key, nibbles, nibble_offset, proof_nodes)
                        }
                        ChildRef::Empty => None,
                        ChildRef::Hash(_) => None, // Can't follow hash in inline context
                    }
                }
            }
            _ => None,
        }
    }

    /// Get the current root hash
    #[allow(dead_code)]
    pub fn root(&self) -> H256 {
        self.root
    }
}

pub struct MptCounter {
    journal_db: Arc<RefCell<Box<dyn JournalDB>>>,
}

impl MptCounter {
    pub fn from_mpt_db(mpt_db: &MptDB) -> Self {
        Self {
            journal_db: mpt_db.db.clone(),
        }
    }
}

impl CounterTrait for MptCounter {
    fn report(&mut self) -> String {
        let mut sizes = BTreeMap::new();
        self.journal_db.borrow().get_sizes(&mut sizes);
        format!(
            "Recent backing size: {}",
            sizes.get("db_overlay_recent_backing_size").unwrap()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use authdb::AuthDB;

    fn create_test_mpt() -> MptDB {
        let backend = Arc::new(kvdb_memorydb::create(1));
        let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
        let db = Arc::new(RefCell::new(db));

        MptDB {
            db,
            backing: backend,
            root: RlpNodeCodec::<DBHasher>::hashed_null_node(),
            epoch: 0,
            print_root_period: None,
            journal_epoch: 0,
        }
    }

    #[test]
    fn test_prove_existing_key() {
        let mut mpt = create_test_mpt();

        // Insert a key-value pair
        let key = b"test_key".to_vec();
        let value = b"test_value".to_vec();
        mpt.set(key.clone(), value.clone());
        mpt.commit(0);

        // Generate proof
        let proof = mpt.prove(key.clone());
        assert!(proof.is_some(), "Should generate proof for existing key");

        let proof = proof.unwrap();
        assert_eq!(proof.key, key);
        assert_eq!(proof.value, value);
        assert!(!proof.proof_nodes.is_empty(), "Proof should contain nodes");
    }

    #[test]
    fn test_prove_nonexistent_returns_none() {
        let mut mpt = create_test_mpt();

        // Insert a key
        mpt.set(b"existing".to_vec(), b"value".to_vec());
        mpt.commit(0);

        // Try to prove non-existent key
        let proof = mpt.prove(b"nonexistent".to_vec());
        assert!(proof.is_none(), "Should return None for non-existent key");
    }

    #[test]
    fn test_verify_valid_proof() {
        let mut mpt = create_test_mpt();

        let key = b"hello".to_vec();
        let value = b"world".to_vec();
        mpt.set(key.clone(), value.clone());
        mpt.commit(0);

        let root = mpt.root();
        let proof = mpt.prove(key).unwrap();

        // Verify proof
        let result = proof.verify(&root);
        assert!(result.is_ok(), "Verification should not error");
        assert!(result.unwrap(), "Proof should verify successfully");
    }

    #[test]
    fn test_verify_wrong_root_fails() {
        let mut mpt = create_test_mpt();

        let key = b"key".to_vec();
        let value = b"value".to_vec();
        mpt.set(key.clone(), value);
        mpt.commit(0);

        let proof = mpt.prove(key).unwrap();

        // Use wrong root
        let wrong_root = H256::zero();
        let result = proof.verify(&wrong_root);
        assert!(result.is_err() || !result.unwrap(), "Should fail with wrong root");
    }

    #[test]
    fn test_prove_multiple_keys() {
        let mut mpt = create_test_mpt();

        // Insert multiple keys
        let pairs: Vec<(Vec<u8>, Vec<u8>)> = (0..10)
            .map(|i| (format!("key_{}", i).into_bytes(), format!("value_{}", i).into_bytes()))
            .collect();

        for (k, v) in &pairs {
            mpt.set(k.clone(), v.clone());
        }
        mpt.commit(0);

        let root = mpt.root();

        // Verify all proofs
        for (key, value) in &pairs {
            let proof = mpt.prove(key.clone());
            assert!(proof.is_some(), "Should generate proof for key: {:?}", key);

            let proof = proof.unwrap();
            assert_eq!(&proof.key, key);
            assert_eq!(&proof.value, value);

            let result = proof.verify(&root);
            assert!(result.is_ok() && result.unwrap(), "Proof should verify for key: {:?}", key);
        }
    }

    #[test]
    fn test_empty_trie_returns_none() {
        let mpt = create_test_mpt();

        // Empty trie should return None for any key
        let proof = mpt.prove(b"any_key".to_vec());
        assert!(proof.is_none(), "Empty trie should return None");
    }

    #[test]
    fn test_root_changes_after_insert() {
        let mut mpt = create_test_mpt();

        let root_before = mpt.root();

        mpt.set(b"key".to_vec(), b"value".to_vec());
        mpt.commit(0);

        let root_after = mpt.root();
        assert_ne!(root_before, root_after, "Root should change after insert");
    }
}
