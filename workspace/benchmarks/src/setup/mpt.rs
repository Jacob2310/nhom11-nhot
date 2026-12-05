//! MPT Setup module
//!
//! Provides setup logic for Merkle Patricia Trie.

use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::cell::RefCell;
use std::sync::Arc;

use asb_authdb::mpt_proof::MPTProof;
use authdb::AuthDB;
use ethereum_types::H256;
use hash_db::Hasher as HashDbHasher;
use parity_journaldb::{Algorithm, DBHasher};
use patricia_trie_ethereum::RlpNodeCodec;
use trie_db::{NodeCodec, Trie, TrieMut};

use crate::{DEFAULT_VALUE_SIZE, SEED};

/// MPT Setup structure
pub struct MPTSetup {
    pub mpt: MptDB,
    pub keys: Vec<Vec<u8>>,
    pub root: H256,
    pub avg_depth: f64,
}

/// Internal MptDB structure (mirrors asb-authdb/src/mpt.rs)
pub struct MptDB {
    backing: Arc<dyn kvdb::KeyValueDB>,
    db: Arc<RefCell<Box<dyn parity_journaldb::JournalDB>>>,
    root: H256,
    epoch: usize,
}

impl MptDB {
    pub fn new(backend: Arc<dyn kvdb::KeyValueDB>) -> Self {
        let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
        let db = Arc::new(RefCell::new(db));
        let root = RlpNodeCodec::<DBHasher>::hashed_null_node();

        MptDB {
            db,
            backing: backend,
            root,
            epoch: 0,
        }
    }

    pub fn root(&self) -> H256 {
        self.root
    }

    pub fn prove(&self, key: Vec<u8>) -> Option<MPTProof> {
        use asb_authdb::mpt_proof::{decode_node, ChildRef, MPTNode};

        let db = self.db.borrow();
        let hash_db = db.as_hash_db();

        // Convert key bytes to nibbles
        let mut nibbles = Vec::with_capacity(key.len() * 2);
        for byte in &key {
            nibbles.push(byte >> 4);
            nibbles.push(byte & 0x0f);
        }

        let mut proof_nodes = Vec::new();
        let mut current_hash = self.root;
        let mut nibble_offset = 0;

        loop {
            let node_data = hash_db.get(&current_hash)?;
            let node_bytes = node_data.to_vec();
            proof_nodes.push(node_bytes.clone());

            let node = decode_node(&node_bytes).ok()?;

            match node {
                MPTNode::Empty => return None,
                MPTNode::Leaf {
                    path: leaf_path,
                    value,
                } => {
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
                MPTNode::Extension {
                    path: ext_path,
                    child,
                } => {
                    let remaining = &nibbles[nibble_offset..];
                    if remaining.len() < ext_path.len() || !remaining.starts_with(&ext_path) {
                        return None;
                    }
                    nibble_offset += ext_path.len();
                    current_hash = match child {
                        ChildRef::Hash(h) => h,
                        ChildRef::Inline(data) => {
                            return Self::prove_inline(
                                &data,
                                key,
                                &nibbles,
                                nibble_offset,
                                proof_nodes,
                            );
                        }
                        ChildRef::Empty => return None,
                    };
                }
                MPTNode::Branch { children, value } => {
                    if nibble_offset >= nibbles.len() {
                        return value.map(|v| MPTProof {
                            key,
                            value: v,
                            proof_nodes,
                        });
                    }
                    let nibble = nibbles[nibble_offset] as usize;
                    nibble_offset += 1;
                    current_hash = match &children[nibble] {
                        ChildRef::Hash(h) => *h,
                        ChildRef::Inline(data) => {
                            return Self::prove_inline(
                                data,
                                key,
                                &nibbles,
                                nibble_offset,
                                proof_nodes,
                            );
                        }
                        ChildRef::Empty => return None,
                    };
                }
            }
        }
    }

    /// Handle inline node during proof generation
    fn prove_inline(
        data: &[u8],
        key: Vec<u8>,
        nibbles: &[u8],
        mut nibble_offset: usize,
        proof_nodes: Vec<Vec<u8>>,
    ) -> Option<MPTProof> {
        use asb_authdb::mpt_proof::{decode_node, ChildRef, MPTNode};

        let node = decode_node(data).ok()?;

        match node {
            MPTNode::Leaf {
                path: leaf_path,
                value,
            } => {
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
                    value.map(|v| MPTProof {
                        key,
                        value: v,
                        proof_nodes,
                    })
                } else {
                    let nibble = nibbles[nibble_offset] as usize;
                    nibble_offset += 1;
                    match &children[nibble] {
                        ChildRef::Inline(data) => {
                            Self::prove_inline(data, key, nibbles, nibble_offset, proof_nodes)
                        }
                        ChildRef::Empty => None,
                        ChildRef::Hash(_) => None, // Can't follow hash in inline context
                    }
                }
            }
            MPTNode::Extension {
                path: ext_path,
                child,
            } => {
                let remaining = &nibbles[nibble_offset..];
                if remaining.len() < ext_path.len() || !remaining.starts_with(&ext_path) {
                    return None;
                }
                nibble_offset += ext_path.len();
                match child {
                    ChildRef::Inline(data) => {
                        Self::prove_inline(&data, key, nibbles, nibble_offset, proof_nodes)
                    }
                    ChildRef::Empty => None,
                    ChildRef::Hash(_) => None,
                }
            }
            MPTNode::Empty => None,
        }
    }
}

type TrieDB<'db> = trie_db::TrieDB<'db, DBHasher, RlpNodeCodec<DBHasher>>;
type TrieDBMut<'db> = trie_db::TrieDBMut<'db, DBHasher, RlpNodeCodec<DBHasher>>;

impl AuthDB for MptDB {
    fn get(&self, key: Vec<u8>) -> Option<Box<[u8]>> {
        let db = self.db.borrow();
        let hash_db = &db.as_hash_db();
        let trie = TrieDB::new(hash_db, &self.root).unwrap();
        trie.get(key.as_slice())
            .unwrap()
            .map(|x| x.into_vec().into_boxed_slice())
    }

    fn set(&mut self, key: Vec<u8>, value: Vec<u8>) {
        let mut db = self.db.borrow_mut();
        let hash_db = db.as_hash_db_mut();
        let mut trie = TrieDBMut::from_existing(hash_db, &mut self.root).unwrap();
        trie.insert(key.as_slice(), value.as_slice()).unwrap();
    }

    fn commit(&mut self, index: usize) {
        use kvdb::DBTransaction;

        self.epoch = index;
        let mut batch = DBTransaction::new();
        let mut db = self.db.borrow_mut();
        db.journal_under(
            &mut batch,
            index as u64,
            &<DBHasher as HashDbHasher>::hash(&index.to_le_bytes()),
        )
        .unwrap();
        db.backing().write(batch).unwrap();
        db.flush();
    }

    fn flush_all(&mut self) {}

    fn backend(&self) -> Option<&dyn kvdb::KeyValueDB> {
        Some(&*self.backing)
    }
}

/// Setup MPT with random data
pub fn setup_mpt(num_keys: usize) -> MPTSetup {
    let mut rng = ChaCha8Rng::seed_from_u64(SEED);
    let db = Arc::new(kvdb_memorydb::create(1));
    let mut mpt = MptDB::new(db);

    let mut keys = Vec::with_capacity(num_keys);
    for _ in 0..num_keys {
        let mut key = vec![0u8; 32];
        rng.fill(&mut key[..]);
        let mut value = vec![0u8; DEFAULT_VALUE_SIZE];
        rng.fill(&mut value[..]);
        keys.push(key.clone());
        mpt.set(key, value);
    }

    mpt.commit(0);
    let root = mpt.root();

    // Calculate average depth
    let sample_size = std::cmp::min(100, num_keys);
    let proofs: Vec<_> = keys
        .iter()
        .take(sample_size)
        .filter_map(|k| mpt.prove(k.clone()))
        .collect();
    let total_depth: usize = proofs.iter().map(|p| p.proof_nodes.len()).sum();
    let avg_depth = if proofs.is_empty() {
        0.0
    } else {
        total_depth as f64 / proofs.len() as f64
    };

    MPTSetup {
        mpt,
        keys,
        root,
        avg_depth,
    }
}
