//! MPT Nurgle Attack Vulnerability Static Analysis
//!
//! Analyzes MPT (Merkle Patricia Trie) to identify nodes vulnerable to Nurgle attack.
//!
//! ## Nurgle Attack Strategies
//! - S1: Leaf Pushdown (depth +1) - collision cost = path_length nibbles
//! - S2: Leaf Internal Split (depth +2) - collision cost = path_length + 1 nibbles
//! - S3: Extension Split (depth +1) - collision cost = path_length + 1 nibbles
//!
//! ## Usage
//! ```bash
//! cargo run --release -p asb-authdb --bin mpt-nurgle-analysis -- --keys 100000
//! ```

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use asb_authdb::{KeyDistribution, generate_keys};
use ethereum_types::H256;
use hash_db::HashDB;
use kvdb_memorydb;
use parity_journaldb::{Algorithm, JournalDB, DBHasher};
use patricia_trie_ethereum::RlpNodeCodec;
use trie_db::{NodeCodec, TrieMut};

// Use the actual type from parity_journaldb
type DBValue = elastic_array::ElasticArray128<u8>;
type TrieDBMut<'db> = trie_db::TrieDBMut<'db, DBHasher, RlpNodeCodec<DBHasher>>;

const COST_THRESHOLD: usize = 13;

// ============================================================================
// Node Decoding (from mpt_proof.rs)
// ============================================================================

#[derive(Debug)]
enum MPTNode {
    Empty,
    Leaf { path: Vec<u8>, value: Vec<u8> },
    Extension { path: Vec<u8>, child: ChildRef },
    Branch { children: [ChildRef; 16], value: Option<Vec<u8>> },
}

#[derive(Debug, Clone)]
enum ChildRef {
    Empty,
    Hash(H256),
    Inline(Vec<u8>),
}

fn decode_hp_path(encoded: &[u8]) -> (Vec<u8>, bool) {
    if encoded.is_empty() {
        return (vec![], false);
    }
    let first = encoded[0];
    let is_leaf = (first >> 4) >= 2;
    let is_odd = (first >> 4) % 2 == 1;

    let mut nibbles = Vec::new();
    if is_odd {
        nibbles.push(first & 0x0f);
    }
    for byte in &encoded[1..] {
        nibbles.push(byte >> 4);
        nibbles.push(byte & 0x0f);
    }
    (nibbles, is_leaf)
}

fn decode_node(rlp_data: &[u8]) -> Option<MPTNode> {
    use rlp::Rlp;

    if rlp_data.is_empty() || rlp_data == [0x80] {
        return Some(MPTNode::Empty);
    }

    let rlp = Rlp::new(rlp_data);
    let item_count = rlp.item_count().ok()?;

    match item_count {
        2 => {
            let encoded_path: Vec<u8> = rlp.val_at(0).ok()?;
            let (path, is_leaf) = decode_hp_path(&encoded_path);

            if is_leaf {
                let value: Vec<u8> = rlp.val_at(1).ok()?;
                Some(MPTNode::Leaf { path, value })
            } else {
                let child = decode_child_ref(&rlp.at(1).ok()?)?;
                Some(MPTNode::Extension { path, child })
            }
        }
        17 => {
            let mut children: [ChildRef; 16] = std::array::from_fn(|_| ChildRef::Empty);
            for i in 0..16 {
                children[i] = decode_child_ref(&rlp.at(i).ok()?)?;
            }
            let value_rlp = rlp.at(16).ok()?;
            let value = if value_rlp.is_empty() {
                None
            } else {
                Some(value_rlp.as_val::<Vec<u8>>().ok()?)
            };
            Some(MPTNode::Branch { children, value })
        }
        _ => None,
    }
}

fn decode_child_ref(rlp: &rlp::Rlp) -> Option<ChildRef> {
    if rlp.is_empty() {
        return Some(ChildRef::Empty);
    }
    let data = rlp.as_raw();
    if data.len() == 33 && data[0] == 0xa0 {
        Some(ChildRef::Hash(H256::from_slice(&data[1..33])))
    } else if data.len() == 32 {
        Some(ChildRef::Hash(H256::from_slice(data)))
    } else {
        Some(ChildRef::Inline(data.to_vec()))
    }
}

// ============================================================================
// Vulnerability Tracking
// ============================================================================

#[derive(Debug, Clone)]
struct VulnerableNode {
    path_length: usize,
    suffix_or_ext_length: usize,
    collision_cost: usize,
}

#[derive(Debug, Default)]
struct NurgleAnalysisResult {
    total_leaf_nodes: usize,
    total_extension_nodes: usize,
    total_branch_nodes: usize,

    s1_vulnerable: Vec<VulnerableNode>,
    s2_vulnerable: Vec<VulnerableNode>,
    s3_vulnerable: Vec<VulnerableNode>,
}

impl NurgleAnalysisResult {
    fn print_report(&self) {
        println!("=== Nurgle Vulnerability Analysis ===\n");

        println!("Total Nodes:");
        println!("  - Leaf Nodes: {}", self.total_leaf_nodes);
        println!("  - Extension Nodes: {}", self.total_extension_nodes);
        println!("  - Branch Nodes: {}", self.total_branch_nodes);
        println!();

        self.print_strategy_report("S1", "Leaf Pushdown, +1 depth",
            &self.s1_vulnerable, self.total_leaf_nodes);

        self.print_strategy_report("S2", "Leaf Internal Split, +2 depth",
            &self.s2_vulnerable, self.total_leaf_nodes);

        self.print_strategy_report("S3", "Extension Split, +1 depth",
            &self.s3_vulnerable, self.total_extension_nodes);
    }

    fn print_strategy_report(&self, name: &str, desc: &str,
        vulnerable: &[VulnerableNode], total: usize)
    {
        println!("{} ({}):", name, desc);

        if total == 0 {
            println!("  - No applicable nodes\n");
            return;
        }

        let count = vulnerable.len();
        let pct = count as f64 / total as f64 * 100.0;
        println!("  - Vulnerable: {} / {} ({:.2}%)", count, total, pct);

        if count > 0 {
            println!("  - Cost distribution:");
            let mut cost_dist: BTreeMap<usize, usize> = BTreeMap::new();
            for v in vulnerable {
                *cost_dist.entry(v.collision_cost).or_insert(0) += 1;
            }
            for (cost, cnt) in &cost_dist {
                let cost_pct = *cnt as f64 / count as f64 * 100.0;
                println!("    - {} nibbles: {} ({:.2}%)", cost, cnt, cost_pct);
            }
        }
        println!();
    }
}

// ============================================================================
// Tree Traversal
// ============================================================================

struct MptTraverser<'a> {
    hash_db: &'a dyn HashDB<DBHasher, DBValue>,
    result: NurgleAnalysisResult,
}

impl<'a> MptTraverser<'a> {
    fn new(hash_db: &'a dyn HashDB<DBHasher, DBValue>) -> Self {
        Self {
            hash_db,
            result: NurgleAnalysisResult::default(),
        }
    }

    fn traverse(&mut self, root: &H256) {
        if let Some(node_data) = self.hash_db.get(root) {
            self.traverse_node(&node_data, 0);
        }
    }

    fn traverse_node(&mut self, rlp_data: &[u8], current_path_length: usize) {
        let node = match decode_node(rlp_data) {
            Some(n) => n,
            None => return,
        };

        match node {
            MPTNode::Empty => {}

            MPTNode::Leaf { path, .. } => {
                self.result.total_leaf_nodes += 1;
                let suffix_len = path.len();

                // S1: path_length <= 13
                if current_path_length <= COST_THRESHOLD {
                    self.result.s1_vulnerable.push(VulnerableNode {
                        path_length: current_path_length,
                        suffix_or_ext_length: suffix_len,
                        collision_cost: current_path_length,
                    });
                }

                // S2: suffix_length > 1 AND path_length + 1 <= 13
                if suffix_len > 1 && current_path_length + 1 <= COST_THRESHOLD {
                    self.result.s2_vulnerable.push(VulnerableNode {
                        path_length: current_path_length,
                        suffix_or_ext_length: suffix_len,
                        collision_cost: current_path_length + 1,
                    });
                }
            }

            MPTNode::Extension { path, child } => {
                self.result.total_extension_nodes += 1;
                let ext_path_len = path.len();

                // S3: ext_path_length > 1 AND path_length + 1 <= 13
                if ext_path_len > 1 && current_path_length + 1 <= COST_THRESHOLD {
                    self.result.s3_vulnerable.push(VulnerableNode {
                        path_length: current_path_length,
                        suffix_or_ext_length: ext_path_len,
                        collision_cost: current_path_length + 1,
                    });
                }

                // Recurse into child
                let new_path_len = current_path_length + ext_path_len;
                self.traverse_child(&child, new_path_len);
            }

            MPTNode::Branch { children, .. } => {
                self.result.total_branch_nodes += 1;

                // Branch consumes 1 nibble per child
                for child in children.iter() {
                    self.traverse_child(child, current_path_length + 1);
                }
            }
        }
    }

    fn traverse_child(&mut self, child: &ChildRef, path_length: usize) {
        match child {
            ChildRef::Empty => {}
            ChildRef::Hash(h) => {
                if let Some(data) = self.hash_db.get(h) {
                    self.traverse_node(&data, path_length);
                }
            }
            ChildRef::Inline(data) => {
                self.traverse_node(data, path_length);
            }
        }
    }
}

// ============================================================================
// MPT Builder
// ============================================================================

fn build_test_mpt(
    num_keys: usize,
    dist: &KeyDistribution,
    seed: u64,
) -> (Arc<RefCell<Box<dyn JournalDB>>>, H256) {
    let backend = Arc::new(kvdb_memorydb::create(1));
    let db = parity_journaldb::new(backend.clone(), Algorithm::OverlayRecent, 0);
    let db = Arc::new(RefCell::new(db));

    let mut root = RlpNodeCodec::<DBHasher>::hashed_null_node();

    println!("Building MPT with {} keys (dist={})...", num_keys, dist.name());

    let keys = generate_keys(num_keys, dist, seed);

    {
        let mut db_mut = db.borrow_mut();
        let hash_db = db_mut.as_hash_db_mut();

        let mut trie = TrieDBMut::new(hash_db, &mut root);

        for (i, key) in keys.iter().enumerate() {
            let value = vec![0u8; 32];
            trie.insert(key, &value).expect("Insert failed");

            if (i + 1) % 10000 == 0 {
                println!("  Inserted {} keys...", i + 1);
            }
        }
    }

    println!("MPT built. Root: {:?}", root);
    (db, root)
}

// ============================================================================
// Main
// ============================================================================

fn main() {
    let args: Vec<String> = std::env::args().collect();

    let num_keys = args.iter()
        .position(|a| a == "--keys")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(10000);

    let seed = args.iter()
        .position(|a| a == "--seed")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(42u64);

    let dist_name = args.iter()
        .position(|a| a == "--dist")
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
        .unwrap_or("uniform");

    let dist = match dist_name {
        "uniform" => KeyDistribution::uniform(),
        "prefix" => KeyDistribution::prefix_hot_default(),
        _ => {
            println!("Unknown distribution '{}'. Use: uniform, prefix", dist_name);
            return;
        }
    };

    println!("=== MPT Nurgle Attack Vulnerability Analysis ===");
    println!("Keys: {}, Seed: {}, Dist: {}, Cost Threshold: {} nibbles\n",
        num_keys, seed, dist.name(), COST_THRESHOLD);

    let (db, root) = build_test_mpt(num_keys, &dist, seed);

    println!("\nAnalyzing MPT for Nurgle vulnerabilities...\n");

    let db_ref = db.borrow();
    let hash_db = db_ref.as_hash_db();

    let mut traverser = MptTraverser::new(hash_db);
    traverser.traverse(&root);

    traverser.result.print_report();

    // Reference collision cost table
    println!("=== Collision Cost Reference (RTX 3080) ===");
    println!("  9 nibbles: 53 seconds");
    println!(" 10 nibbles: 21.68 minutes");
    println!(" 11 nibbles: 2.8 hours");
    println!(" 12 nibbles: 12.57 hours");
    println!(" 13 nibbles: 24.58 hours");
}
