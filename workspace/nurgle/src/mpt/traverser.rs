//! MPT Tree Traversal
//!
//! Traverses MPT to identify Nurgle-vulnerable nodes.

use ethereum_types::H256;
use hash_db::HashDB;
use parity_journaldb::DBHasher;

use super::decoder::{MPTNode, ChildRef, decode_node};
use super::analysis::{NurgleAnalysisResult, VulnerableNode, COST_THRESHOLD};

// Use the actual type from parity_journaldb
type DBValue = elastic_array::ElasticArray128<u8>;

/// MPT tree traverser for Nurgle vulnerability analysis
pub struct MptTraverser<'a> {
    hash_db: &'a dyn HashDB<DBHasher, DBValue>,
    result: NurgleAnalysisResult,
}

impl<'a> MptTraverser<'a> {
    /// Create a new traverser
    pub fn new(hash_db: &'a dyn HashDB<DBHasher, DBValue>) -> Self {
        Self {
            hash_db,
            result: NurgleAnalysisResult::default(),
        }
    }

    /// Traverse the tree starting from root
    pub fn traverse(&mut self, root: &H256) {
        if let Some(node_data) = self.hash_db.get(root) {
            self.traverse_node(&node_data, 0);
        }
    }

    /// Get the analysis result
    pub fn into_result(self) -> NurgleAnalysisResult {
        self.result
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
