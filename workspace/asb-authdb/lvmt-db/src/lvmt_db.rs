use std::collections::VecDeque;
use std::io::Result;
use std::sync::{Arc, RwLock};

use ethereum_types::H256;
use global::Global;
use hashbrown::hash_map::Entry;
// use hashbrown::hash_map::Entry;
use hashbrown::HashMap;
use keccak_hash::keccak;
use kvdb::{DBKey, DBOp, DBTransaction, KeyValueDB};

use lvmt_serde_derive::{MyFromBytes, MyToBytes};

use crate::amt::{AMTData, AMTProof, AMTree};
use crate::crypto::{
    export::{Fr, FrInt, G1Aff, G1Projective, G1},
    AMTParams, Pairing, TypeDepths, TypeUInt,
};
use crate::merkle::{MerkleProof, StaticMerkleTree};
use crate::multi_layer_amt::{
    AMTConfig, AMTNodeIndex, EpochPosition, Key, Node, TreeName, VerInfo, VersionTree,
};
use crate::serde::{MyFromBytes, MyToBytes};
use crate::storage::DBColumn;

const COL_VER_TREE: u32 = 0;
const COL_KEY_NEW: u32 = COL_VER_TREE + 1;
const COL_MERKLE: u32 = COL_KEY_NEW + 1;
pub const NUM_COLS: u32 = COL_MERKLE + 1;

pub static INC_KEY_LEVEL_SUM: Global<u64> = Global::INIT;
pub static INC_KEY_COUNT: Global<u64> = Global::INIT;
pub static INC_TREE_COUNT: Global<u64> = Global::INIT;

pub struct LvmtDB {
    pub kvdb: Arc<dyn KeyValueDB>,

    version_tree: VersionTree,
    db_key: DBColumn,
    db_merkle: DBColumn,

    cache: RwLock<HashMap<Key, (Option<Value>, bool)>>,
    uncommitted_key_values: Vec<(Key, Box<[u8]>)>,
    dirty_guard: bool,
    only_merkle_root: bool,
}

#[derive(Default, Clone, Debug, MyFromBytes, MyToBytes)]
pub struct TreeValue {
    pub(crate) key: TreeName,
    pub(crate) version_number: u64,
    pub(crate) commitment: G1Aff<Pairing>,
}

#[derive(Default, Clone, Debug, MyFromBytes, MyToBytes)]
pub struct KeyValue {
    pub(crate) key: Vec<u8>,
    pub(crate) version: VerInfo,
    pub(crate) value: Vec<u8>,
}

#[derive(Default, Clone, MyFromBytes, MyToBytes)]
pub struct Value {
    pub(crate) value: Vec<u8>,
    pub(crate) version: VerInfo,
    pub(crate) position: EpochPosition,
}

#[derive(Default)]
pub struct LevelProof {
    merkle_epoch: u64,
    merkle_proof: MerkleProof,
    amt_proof: AMTProof<G1<Pairing>>,
    commitment: G1<Pairing>,
    node_fr_int: FrInt<Pairing>,
    node_version: u64,
}

impl LevelProof {
    /// Returns the serialized size in bytes
    pub fn serialized_size(&self) -> usize {
        let merkle_size = self.merkle_proof.0.len() * 32 + 8; // Vec<H256> + u64
        let amt_size = self.amt_proof.len() * 96; // Each AMTNode has 2 G1 points (48 bytes each)
        let fixed = 8 + 48 + 32 + 8; // merkle_epoch + commitment + fr_int + node_version
        merkle_size + amt_size + fixed
    }
}

#[derive(Default)]
pub struct AssociateProof {
    value: Option<Vec<u8>>,
    ver_info: VerInfo,
}

impl AssociateProof {
    /// Returns the serialized size in bytes
    pub fn serialized_size(&self) -> usize {
        let value_size = self.value.as_ref().map_or(1, |v| 1 + v.len()); // Option tag + value
        let ver_info_size = 10; // u64 + u8 + u8
        value_size + ver_info_size
    }
}

pub type Proof = (AssociateProof, VecDeque<LevelProof>);

/// Calculate the total serialized size of a proof
pub fn proof_serialized_size(proof: &Proof) -> usize {
    let (assoc, levels) = proof;
    let assoc_size = assoc.serialized_size();
    let levels_size: usize = levels.iter().map(|l| l.serialized_size()).sum();
    assoc_size + levels_size
}
pub type LvmtRoot = G1Projective;

const EPOCH_NUMBER_KEY: [u8; 2] = [0, 0];

impl LvmtDB {
    // The KeyValueDB requires 3 columns.
    pub fn new(
        backend: Arc<dyn KeyValueDB>,
        pp: Arc<AMTParams<Pairing>>,
        only_merkle_root: bool,
        shard_info: Option<(usize, usize)>,
    ) -> Self {
        let db_ver_tree = DBColumn::from_kvdb(backend.clone(), COL_VER_TREE);
        let shard_node = shard_info.map(|(depth, index)| AMTNodeIndex::new(depth, index));
        let version_tree = VersionTree::new(db_ver_tree, pp, shard_node);
        let db_key = DBColumn::from_kvdb(backend.clone(), COL_KEY_NEW);
        let db_merkle = DBColumn::from_kvdb(backend.clone(), COL_MERKLE);
        let kvdb = backend;
        Self {
            kvdb,
            version_tree,
            db_key,
            db_merkle,
            cache: Default::default(),
            uncommitted_key_values: Vec::new(),
            dirty_guard: false,
            only_merkle_root,
        }
    }

    pub fn get(&self, key: &Key) -> Result<Option<Box<[u8]>>> {
        // assert!(
        //     !self.dirty_guard,
        //     "Can not read db if set operations have not been committed."
        // );

        let mut write_guard = self.cache.write().unwrap();
        let entry = write_guard.entry(key.clone());

        let maybe_value = match entry {
            Entry::Occupied(entry) => entry.get().0.clone(),
            Entry::Vacant(entry) => {
                let value = self
                    .db_key
                    .get(key.as_ref())?
                    .map(|x| Value::from_bytes_local(&x).unwrap());
                entry.insert((value.clone(), false));
                value
            }
        };

        // let ans = self
        //     .db_key
        //     .get(key.as_ref())?
        //     .map(|x| Value::from_bytes_local(&x).unwrap())
        //     .map(|x| x.value.into_boxed_slice());
        let ans = maybe_value.map(|x| x.value.into_boxed_slice());

        Ok(ans)
    }

    pub fn set(&mut self, key: &Key, value: Box<[u8]>) {
        // self.dirty_guard = true;
        // FIXME: write to cache.
        self.uncommitted_key_values.push((key.clone(), value))
    }

    pub fn current_epoch(&self) -> Result<u64> {
        let epoch = self
            .db_merkle
            .get(&EPOCH_NUMBER_KEY)?
            .map_or(0, |x| u64::from_bytes_local(&x).unwrap());
        Ok(epoch)
    }

    pub fn commit(&mut self, _epoch: u64) -> Result<(G1Projective, H256)> {
        let epoch = self.current_epoch()?;

        let kv_num = self.uncommitted_key_values.len();
        let mut hashes = Vec::with_capacity(kv_num);
        let mut write_ops = Vec::with_capacity(kv_num);

        for (position, (key, value)) in self.uncommitted_key_values.drain(..).enumerate() {
            let version: Option<VerInfo> = match self.cache.read().unwrap().get(&key).as_ref() {
                Some(&(value, _)) => value.clone().map(|x| x.version),
                None => match self.db_key.get(key.as_ref())? {
                    None => None,
                    Some(value) => Some(Value::from_bytes_local(&value)?.version),
                },
            };

            let version = self.version_tree.inc_key_ver(&key, version);

            let value = Value {
                value: value.to_vec(),
                version,
                position: EpochPosition {
                    epoch,
                    position: position as u64,
                },
            };
            *INC_KEY_COUNT.lock_mut().unwrap() += 1;
            *INC_KEY_LEVEL_SUM.lock_mut().unwrap() += version.level as u64 + 1;

            write_ops.push(DBOp::Insert {
                col: 0,
                key: key.as_ref().into(),
                value: value.to_bytes_local(),
            });

            let key_ver_value_hash = keccak(
                &KeyValue {
                    key: key.0,
                    version,
                    value: value.value,
                }
                .to_bytes_consensus(),
            );

            hashes.push(key_ver_value_hash);
        }
        self.db_key.write_buffered(DBTransaction { ops: write_ops });

        // println!("commit position");
        let (amt_root, updates) = self.version_tree.commit(epoch, hashes.len() as u64);

        for (tree, version, commitment) in updates.into_iter() {
            let name_ver_value_hash = keccak(
                &TreeValue {
                    key: tree.clone(),
                    version_number: version,
                    commitment,
                }
                .to_bytes_consensus(),
            );
            hashes.push(name_ver_value_hash);
        }

        let merkle_root =
            StaticMerkleTree::dump(self.db_merkle.clone(), epoch, hashes, self.only_merkle_root);
        self.db_merkle.write_buffered(DBTransaction {
            ops: vec![DBOp::Insert {
                col: 0,
                key: DBKey::from_vec(EPOCH_NUMBER_KEY.to_vec()),
                value: (epoch + 1).to_bytes_local(),
            }],
        });

        self.dirty_guard = false;
        self.kvdb.flush()?;
        self.cache.write().unwrap().clear();

        Ok((amt_root, merkle_root))
    }

    // TODO: for non-existence proof.
    pub fn prove(&mut self, key: &Key) -> Result<Proof> {
        let value = self
            .db_key
            .get(key.as_ref())?
            .expect("We only support existent proof");
        let value = Value::from_bytes_local(&value)?;
        let ver_info = value.version;

        let maybe_value = Some(value.value);

        let assoc_proof = AssociateProof {
            value: maybe_value,
            ver_info,
        };

        // Key value Merkle proof
        let (merkle_epoch, merkle_proof) = self.prove_merkle(value.position)?;

        // AMT Proof
        let tree_name = key.tree_at_level(ver_info.level);
        let index = key.index_at_level(ver_info.level);
        let (commitment, node, amt_proof) = self.prove_amt_node(tree_name.clone(), index);

        let mut level_proofs = VecDeque::with_capacity(ver_info.level as usize + 1);

        level_proofs.push_back(LevelProof {
            merkle_epoch,
            merkle_proof,
            amt_proof,
            commitment,
            node_fr_int: node.as_fr_int(),
            node_version: node.key_versions[ver_info.slot_index as usize],
        });

        for level in (0..ver_info.level).rev() {
            let tree_name = key.tree_at_level(level);
            let index = key.index_at_level(level) as usize;

            let position = self
                .version_tree
                .get_tree_mut(&tree_name)
                .get(index)
                .tree_position;

            let (merkle_epoch, merkle_proof) = self.prove_merkle(position)?;
            let (commitment, node, amt_proof) = self.prove_amt_node(tree_name, index);

            level_proofs.push_front(LevelProof {
                merkle_epoch,
                merkle_proof,
                amt_proof,
                commitment,
                node_fr_int: node.as_fr_int(),
                node_version: node.tree_version,
            });
        }

        Ok((assoc_proof, level_proofs))
    }

    pub fn verify<F: Fn(u64) -> H256>(
        key: &Key,
        proof: &Proof,
        epoch_root: F,
        pp: &AMTParams<Pairing>,
    ) -> std::result::Result<(), String> {
        let (assoc_proof, level_proofs) = proof;

        let ver_info = assoc_proof.ver_info;

        // Check the AMT proof
        for (level, level_proof) in level_proofs.iter().enumerate() {
            let amt_index = key.index_at_level(level as u8);
            let amt_proof_verified = AMTree::<AMTConfig>::verify(
                amt_index as usize,
                Fr::<Pairing>::from(level_proof.node_fr_int),
                &level_proof.commitment,
                level_proof.amt_proof.clone(),
                pp,
            );
            if !amt_proof_verified {
                return Err(format!("Incorrect AMT proof at level {}", level));
            }
        }

        // Check Merkle proof in the bottom level.
        if let Some(value) = &assoc_proof.value {
            let bottom_level_proof = &level_proofs[level_proofs.len() - 1];

            let key_ver_value_hash = keccak(
                &KeyValue {
                    key: key.0.clone(),
                    version: ver_info,
                    value: value.to_vec(),
                }
                .to_bytes_consensus(),
            );

            let epoch = bottom_level_proof.merkle_epoch;

            let merkle_proof = &bottom_level_proof.merkle_proof;

            let merkle_proof_verified =
                StaticMerkleTree::verify(&epoch_root(epoch), &key_ver_value_hash, merkle_proof);

            if !merkle_proof_verified {
                return Err("Incorrect Merkle proof at level -1".to_string());
            }
        }

        // Check Merkle proof in the rest levels.
        for level in 0..level_proofs.len() - 1 {
            let version = level_proofs[level].node_version;
            let level_proof = &level_proofs[level];
            let tree_name = key.tree_at_level(level as u8 + 1);
            let commitment = level_proofs[level + 1].commitment;

            let key_ver_value_hash = keccak(
                &TreeValue {
                    key: tree_name.clone(),
                    version_number: version,
                    commitment: commitment.into(),
                }
                .to_bytes_consensus(),
            );

            let epoch = level_proof.merkle_epoch;
            let merkle_proof = &level_proof.merkle_proof;

            let merkle_proof_verified =
                StaticMerkleTree::verify(&epoch_root(epoch), &key_ver_value_hash, merkle_proof);

            if !merkle_proof_verified {
                println!(
                    "Key {:?}, version {:?}, root{:?} hash {:?}",
                    tree_name.clone(),
                    version,
                    epoch_root(epoch),
                    key_ver_value_hash
                );
                return Err(format!("Incorrect Merkle proof at level {}", level));
            }
        }

        // Check version consistency in the top level.
        {
            let bottom_level_proof = &level_proofs[level_proofs.len() - 1];
            let version_verified = Node::versions_from_fr_int(
                &bottom_level_proof.node_fr_int,
                ver_info.slot_index as usize + 1,
            ) == bottom_level_proof.node_version;
            if !version_verified {
                return Err(format!("Inconsistent version value at level -1"));
            }
        }

        // Check version consistency in the rest levels.
        for level in 0..(level_proofs.len() - 1) {
            let level_proof = &level_proofs[level];
            let version_verified =
                Node::versions_from_fr_int(&level_proof.node_fr_int, 0) == level_proof.node_version;

            if !version_verified {
                return Err(format!("Inconsistent version value at level {}", level));
            }
        }

        Ok(())
    }

    pub fn prove_amt_node(
        &mut self,
        name: TreeName,
        index: usize,
    ) -> (G1<Pairing>, Node, AMTProof<G1<Pairing>>) {
        let tree = self.version_tree.get_tree_mut(&name);

        let commitment = tree.commitment().clone();
        let value = tree.get(index).clone();
        let proof = tree
            .prove(index)
            .expect("Currently, all the nodes are working in full mode");

        return (commitment, value, proof);
    }

    pub fn prove_merkle(&mut self, epoch_pos: EpochPosition) -> Result<(u64, MerkleProof)> {
        let mut tree = StaticMerkleTree::new(self.db_merkle.clone(), epoch_pos.epoch);
        let merkle_proof = tree.prove(epoch_pos.position);
        Ok((epoch_pos.epoch, merkle_proof))
    }

    pub fn flush_root(&mut self) {
        self.version_tree.flush_all();
        self.kvdb.flush().unwrap();
    }

    /// Returns the current tree layer count (forest depth)
    pub fn get_tree_depth(&self) -> usize {
        self.version_tree.get_forest_depth()
    }

    /// Get the path depth for a specific key
    ///
    /// Returns `Some(depth)` if the key exists, where depth = LVMT level + 1.
    /// Returns `None` if the key does not exist in the database.
    pub fn get_key_depth(&self, key: &Key) -> Result<Option<usize>> {
        match self.db_key.get(key.as_ref())? {
            Some(value_bytes) => {
                let value = Value::from_bytes_local(&value_bytes)?;
                Ok(Some(value.version.level as usize + 1))
            }
            None => Ok(None),
        }
    }

    // ========== Depth Statistics Methods ==========

    /// Collect depth distribution of all keys
    ///
    /// Returns `Vec<u64>`, where `result[i]` = number of keys at depth i.
    /// Depth is taken from the `VerInfo.level` field (LVMT level information).
    ///
    /// # Returns
    ///
    /// Depth histogram with trailing zeros removed
    pub fn collect_key_depths(&self) -> Vec<u64> {
        let mut depth_counts: Vec<u64> = vec![0; 33]; // level range 0-32

        for (_key, value_bytes) in self.kvdb.iter(COL_KEY_NEW) {
            if let Ok(value) = Value::from_bytes_local(&value_bytes) {
                let level = value.version.level as usize;
                if level < depth_counts.len() {
                    depth_counts[level] += 1;
                }
            }
        }

        // Remove trailing zeros
        while depth_counts.last() == Some(&0) {
            depth_counts.pop();
        }

        depth_counts
    }

    /// Collect bucket distribution for a specified level
    ///
    /// Returns `Vec<(usize, u64)>`, each element is (bucket_index, key_count)
    /// Only returns non-zero buckets
    pub fn collect_bucket_distribution(&self, target_level: u8) -> Vec<(usize, u64)> {
        use std::collections::HashMap;
        let mut bucket_counts: HashMap<usize, u64> = HashMap::new();

        for (key_bytes, value_bytes) in self.kvdb.iter(COL_KEY_NEW) {
            if let Ok(value) = Value::from_bytes_local(&value_bytes) {
                // Only count keys at target level or deeper
                if value.version.level >= target_level {
                    let key = Key(key_bytes.to_vec());
                    let bucket_idx = key.index_at_level(target_level);
                    *bucket_counts.entry(bucket_idx).or_insert(0) += 1;
                }
            }
        }

        let mut result: Vec<_> = bucket_counts.into_iter().collect();
        result.sort_by_key(|(idx, _)| *idx);
        result
    }

    /// Collect all keys in the database
    ///
    /// Returns all stored keys as 32-byte arrays. Keys shorter than 32 bytes
    /// are zero-padded on the right. Keys longer than 32 bytes are truncated.
    pub fn collect_all_keys(&self) -> Vec<[u8; 32]> {
        let mut keys = Vec::new();

        for (key_bytes, _value_bytes) in self.kvdb.iter(COL_KEY_NEW) {
            let mut key = [0u8; 32];
            let len = std::cmp::min(key_bytes.len(), 32);
            key[..len].copy_from_slice(&key_bytes[..len]);
            keys.push(key);
        }

        keys
    }

    /// Collect all keys at the maximum depth
    ///
    /// Returns `(max_depth, keys)` where max_depth is the actual proof depth (level + 1)
    /// and keys are all keys at that depth.
    ///
    /// If the database is empty, returns `(0, Vec::new())`.
    ///
    /// This is useful for benchmarking worst-case proof scenarios.
    pub fn collect_keys_at_max_depth(&self) -> (usize, Vec<Key>) {
        // First pass: find maximum level
        let mut max_level: Option<u8> = None;
        for (_key, value_bytes) in self.kvdb.iter(COL_KEY_NEW) {
            if let Ok(value) = Value::from_bytes_local(&value_bytes) {
                let level = value.version.level;
                max_level = Some(max_level.map_or(level, |m| m.max(level)));
            }
        }

        let max_level = match max_level {
            Some(level) => level,
            None => return (0, Vec::new()),
        };

        // Second pass: collect keys at max level
        let mut keys = Vec::new();
        for (key_bytes, value_bytes) in self.kvdb.iter(COL_KEY_NEW) {
            if let Ok(value) = Value::from_bytes_local(&value_bytes) {
                if value.version.level == max_level {
                    keys.push(Key(key_bytes.to_vec()));
                }
            }
        }

        (max_level as usize + 1, keys) // depth = level + 1
    }

    /// Clear uncommitted key-value pairs
    ///
    /// This discards any pending changes that haven't been committed yet.
    pub fn clear_uncommitted(&mut self) {
        self.uncommitted_key_values.clear();
        self.cache.write().unwrap().clear();
    }

    /// Get the number of uncommitted key-value pairs
    pub fn uncommitted_count(&self) -> usize {
        self.uncommitted_key_values.len()
    }

    /// Get the DEPTHS constant (bits per level)
    ///
    /// This is the number of bits used to index within each level of the LVMT.
    /// Typical values: 8 (default), 12 (medium), 16 (large), 20 (huge)
    pub fn depths() -> usize {
        TypeDepths::USIZE
    }

    /// Collect slot statistics for all nodes in the tree
    ///
    /// Returns a vector where index = level, and value = HashMap mapping
    /// node prefix (as bytes) to slot count.
    ///
    /// The prefix for a node at level L consists of the first (L+1) * DEPTHS bits
    /// of the key, stored as bytes (rounded up).
    ///
    /// This is useful for initializing shadow state for attack simulation.
    pub fn collect_node_slot_stats(&self) -> Vec<std::collections::HashMap<Vec<u8>, u8>> {
        use std::collections::HashMap;

        let depths = Self::depths();
        let mut level_slots: Vec<HashMap<Vec<u8>, u8>> = vec![HashMap::new(); 33];

        for (key_bytes, value_bytes) in self.kvdb.iter(COL_KEY_NEW) {
            if let Ok(value) = Value::from_bytes_local(&value_bytes) {
                let level = value.version.level as usize;

                // Calculate prefix: first (level+1) * DEPTHS bits
                // For level 0: first DEPTHS bits (e.g., 8 bits = 1 byte)
                // For level 1: first 2*DEPTHS bits (e.g., 16 bits = 2 bytes)
                let prefix_bits = (level + 1) * depths;
                let prefix_bytes = (prefix_bits + 7) / 8;
                let prefix = key_bytes[..prefix_bytes.min(key_bytes.len())].to_vec();

                // Increment slot count for this node
                let entry = level_slots[level].entry(prefix).or_insert(0);
                *entry = (*entry).saturating_add(1);
            }
        }

        // Remove trailing empty levels
        while level_slots.last().map_or(false, |m| m.is_empty()) {
            level_slots.pop();
        }

        level_slots
    }
}

pub fn cached_pp(dir: &str) -> Arc<AMTParams<Pairing>> {
    cached_pp_with_depth(dir, TypeDepths::USIZE)
}

pub fn cached_pp_with_depth(dir: &str, depth: usize) -> Arc<AMTParams<Pairing>> {
    Arc::new(AMTParams::<Pairing>::from_dir(dir, depth, true))
}

#[test]
fn test_simple_db() {
    use std::collections::HashMap;

    let backend = crate::storage::test_kvdb(NUM_COLS);
    let pp = Arc::new(AMTParams::<Pairing>::from_dir(
        "./pp",
        TypeDepths::USIZE,
        true,
    ));
    let mut db = LvmtDB::new(backend, pp.clone(), false, Some((0, 0)));

    let mut epoch_root_dict = HashMap::new();

    let mut current_epoch = 0;
    let mut _latest_amt_root = G1Projective::default();

    let verify_key =
        |key: Vec<u8>, value: Vec<u8>, db: &mut LvmtDB, epoch_root_dict: &HashMap<u64, H256>| {
            // println!("Verify key {:?}", key);
            let key = Key(key.to_vec());
            assert_eq!(value, db.get(&key).unwrap().unwrap().into_vec());
            let proof = db.prove(&key).unwrap();
            LvmtDB::verify(&key, &proof, |epoch| epoch_root_dict[&epoch], &pp).unwrap();
        };

    for i in 0..=255 {
        db.set(&Key(vec![1, 2, i, 0]), vec![1, 2, i, 5].into());
        let (amt_root, epoch_root) = db.commit(current_epoch).unwrap();
        _latest_amt_root = amt_root;
        epoch_root_dict.insert(current_epoch, epoch_root);
        current_epoch += 1;
    }

    for i in 0..=40 {
        verify_key(
            vec![1, 2, i, 0],
            vec![1, 2, i, 5],
            &mut db,
            &epoch_root_dict,
        );
    }

    for i in 0..=255 {
        db.set(&Key(vec![1, 2, i, 1]), vec![1, 2, i, 10].into());
        let (amt_root, epoch_root) = db.commit(current_epoch).unwrap();
        _latest_amt_root = amt_root;
        epoch_root_dict.insert(current_epoch, epoch_root);
        current_epoch += 1;
    }

    for i in 0..=40 {
        verify_key(
            vec![1, 2, i, 1],
            vec![1, 2, i, 10],
            &mut db,
            &epoch_root_dict,
        );
    }

    for i in 0..=255 {
        db.set(&Key(vec![1, 2, i, 0]), vec![1, 2, i, 15].into());
        db.set(&Key(vec![1, 2, i, 1]), vec![1, 2, i, 20].into());
        let (amt_root, epoch_root) = db.commit(current_epoch).unwrap();
        _latest_amt_root = amt_root;
        epoch_root_dict.insert(current_epoch, epoch_root);
        current_epoch += 1;
    }

    for i in 0..=40 {
        verify_key(
            vec![1, 2, i, 0],
            vec![1, 2, i, 15],
            &mut db,
            &epoch_root_dict,
        );
        verify_key(
            vec![1, 2, i, 1],
            vec![1, 2, i, 20],
            &mut db,
            &epoch_root_dict,
        );
    }
}

#[test]
fn test_get_key_depth() {
    let backend = crate::storage::test_kvdb(NUM_COLS);
    let pp = Arc::new(AMTParams::<Pairing>::from_dir(
        "./pp",
        TypeDepths::USIZE,
        true,
    ));
    let mut db = LvmtDB::new(backend, pp, false, Some((0, 0)));

    // Test non-existent key returns None
    let non_existent_key = Key(vec![99, 99, 99, 99]);
    assert_eq!(db.get_key_depth(&non_existent_key).unwrap(), None);

    // Insert some keys and commit
    let key1 = Key(vec![1, 2, 3, 0]);
    let key2 = Key(vec![1, 2, 4, 0]);
    db.set(&key1, vec![10, 20, 30].into());
    db.set(&key2, vec![40, 50, 60].into());
    db.commit(0).unwrap();

    // Test existing keys return Some(depth)
    let depth1 = db.get_key_depth(&key1).unwrap();
    let depth2 = db.get_key_depth(&key2).unwrap();

    // Both keys should have depth (level + 1)
    assert!(depth1.is_some());
    assert!(depth2.is_some());

    // Depth should be at least 1 (level 0 + 1)
    assert!(depth1.unwrap() >= 1);
    assert!(depth2.unwrap() >= 1);

    // Non-existent key should still return None
    assert_eq!(db.get_key_depth(&non_existent_key).unwrap(), None);
}
