//! HOT Commit Operation Detailed Profiling (RocksDB Backend)
//!
//! Breakdown measurement of commit phase timings:
//! 1. Leaf processing (serialization + hashing)
//! 2. Internal node processing (Temp→Real replacement + serialization + hashing)
//! 3. DB write (write_buffered + flush)
//!
//! Run:
//! ```bash
//! cargo bench --bench commit_profiling -p benchmarks
//! ```

use cfx_kvdb_rocksdb::{CompactionProfile, Database, DatabaseConfig};
use kvdb::{DBOp, DBTransaction, KeyValueDB};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;
use tempdir::TempDir;

use persistent_hot::node::{LeafData, NodeId, NodeRef, PersistentHOTNode};
use persistent_hot::{Blake3Hasher, Hasher};

const SEED: u64 = 42;
const ITERATIONS: usize = 5;

/// Profiling result
#[derive(Debug, Clone, Default)]
struct ProfilingResult {
    /// Leaf serialization time (ns)
    leaf_serialize_ns: u128,
    /// Leaf hash time (ns)
    leaf_hash_ns: u128,
    /// Total number of leaves
    leaf_count: usize,

    /// Internal node Temp→Real replacement time (ns)
    node_replace_ns: u128,
    /// Internal node serialization time (ns)
    node_serialize_ns: u128,
    /// Internal node hash time (ns)
    node_hash_ns: u128,
    /// Total number of internal nodes
    node_count: usize,

    /// DB write_buffered time (ns)
    db_write_ns: u128,
    /// DB flush time (ns)
    db_flush_ns: u128,
    /// Total bytes written
    total_bytes: usize,

    /// Total time (ns)
    total_ns: u128,
}

impl ProfilingResult {
    fn print(&self, name: &str) {
        println!("\n=== {} Profiling Results ===", name);
        println!("Leaves: {} items", self.leaf_count);
        println!(
            "  Serialize: {:>8} us ({:>5.1}%)",
            self.leaf_serialize_ns / 1000,
            self.leaf_serialize_ns as f64 / self.total_ns as f64 * 100.0
        );
        println!(
            "  Hash:      {:>8} us ({:>5.1}%)",
            self.leaf_hash_ns / 1000,
            self.leaf_hash_ns as f64 / self.total_ns as f64 * 100.0
        );

        println!("Internal Nodes: {} items", self.node_count);
        println!(
            "  Replace:   {:>8} us ({:>5.1}%)",
            self.node_replace_ns / 1000,
            self.node_replace_ns as f64 / self.total_ns as f64 * 100.0
        );
        println!(
            "  Serialize: {:>8} us ({:>5.1}%)",
            self.node_serialize_ns / 1000,
            self.node_serialize_ns as f64 / self.total_ns as f64 * 100.0
        );
        println!(
            "  Hash:      {:>8} us ({:>5.1}%)",
            self.node_hash_ns / 1000,
            self.node_hash_ns as f64 / self.total_ns as f64 * 100.0
        );

        println!("DB Operations:");
        println!(
            "  Write:     {:>8} us ({:>5.1}%)",
            self.db_write_ns / 1000,
            self.db_write_ns as f64 / self.total_ns as f64 * 100.0
        );
        println!(
            "  Flush:     {:>8} us ({:>5.1}%)",
            self.db_flush_ns / 1000,
            self.db_flush_ns as f64 / self.total_ns as f64 * 100.0
        );
        println!("  Total bytes: {} KB", self.total_bytes / 1024);

        println!("---");
        let compute_ns = self.leaf_serialize_ns
            + self.leaf_hash_ns
            + self.node_replace_ns
            + self.node_serialize_ns
            + self.node_hash_ns;
        let db_ns = self.db_write_ns + self.db_flush_ns;
        println!(
            "Compute total: {:>8} us ({:>5.1}%)",
            compute_ns / 1000,
            compute_ns as f64 / self.total_ns as f64 * 100.0
        );
        println!(
            "DB total:      {:>8} us ({:>5.1}%)",
            db_ns / 1000,
            db_ns as f64 / self.total_ns as f64 * 100.0
        );
        println!("TOTAL:         {:>8} us", self.total_ns / 1000);
    }
}

fn open_db(path: &str, columns: u32) -> Database {
    let mut config = DatabaseConfig::with_columns(columns);
    config.memory_budget = Some(256); // 256 MB
    config.compaction = CompactionProfile::auto(Path::new(path));
    config.disable_wal = false;
    config.enable_statistics = true;
    Database::open(&config, path).unwrap()
}

/// Simulate commit and perform detailed profiling
fn profile_commit<H: Hasher + Sync>(
    leaves: Vec<LeafData>,
    nodes: Vec<PersistentHOTNode>,
    db: &dyn KeyValueDB,
) -> ProfilingResult {
    let total_start = Instant::now();
    let mut result = ProfilingResult::default();
    result.leaf_count = leaves.len();
    result.node_count = nodes.len();

    let version = 1u64;
    let col_leaf = 0u32;
    let col_node = 1u32;

    let mut temp_to_real: HashMap<u64, NodeId> = HashMap::default();
    let mut leaf_ops: Vec<DBOp> = Vec::new();
    let mut node_ops: Vec<DBOp> = Vec::new();

    // ===== Step 1: Process leaves =====
    for (i, leaf) in leaves.into_iter().enumerate() {
        // Serialize
        let ser_start = Instant::now();
        let bytes = leaf.to_bytes().unwrap();
        result.leaf_serialize_ns += ser_start.elapsed().as_nanos();

        // Hash
        let hash_start = Instant::now();
        let hash = H::hash(&bytes);
        result.leaf_hash_ns += hash_start.elapsed().as_nanos();

        let leaf_id = NodeId::leaf(version, &hash);
        result.total_bytes += bytes.len();

        leaf_ops.push(DBOp::Insert {
            col: col_leaf,
            key: leaf_id.raw_bytes().to_vec().into(),
            value: bytes,
        });
        temp_to_real.insert(i as u64, leaf_id);
    }

    // ===== Step 2: Process internal nodes =====
    for (i, mut node) in nodes.into_iter().enumerate() {
        // Temp → Real replacement
        let replace_start = Instant::now();
        for child in &mut node.children {
            if let NodeRef::Temp(ctid) = child {
                if let Some(real_id) = temp_to_real.get(ctid) {
                    *child = NodeRef::Real(*real_id);
                }
            }
        }
        result.node_replace_ns += replace_start.elapsed().as_nanos();

        // Serialize
        let ser_start = Instant::now();
        let bytes = node.to_bytes().unwrap();
        result.node_serialize_ns += ser_start.elapsed().as_nanos();

        // Hash
        let hash_start = Instant::now();
        let hash = H::hash(&bytes);
        result.node_hash_ns += hash_start.elapsed().as_nanos();

        let node_id = NodeId::internal(version, &hash);
        result.total_bytes += bytes.len();

        node_ops.push(DBOp::Insert {
            col: col_node,
            key: node_id.raw_bytes().to_vec().into(),
            value: bytes,
        });
        temp_to_real.insert(i as u64 + 1_000_000, node_id);
    }

    // ===== Step 3: DB write =====
    let write_start = Instant::now();
    if !leaf_ops.is_empty() {
        db.write_buffered(DBTransaction { ops: leaf_ops });
    }
    if !node_ops.is_empty() {
        db.write_buffered(DBTransaction { ops: node_ops });
    }
    result.db_write_ns = write_start.elapsed().as_nanos();

    let flush_start = Instant::now();
    db.flush().unwrap();
    result.db_flush_ns = flush_start.elapsed().as_nanos();

    result.total_ns = total_start.elapsed().as_nanos();
    result
}

/// Create test leaves
fn create_leaves(count: usize, rng: &mut ChaCha8Rng) -> Vec<LeafData> {
    (0..count)
        .map(|i| {
            let mut key = [0u8; 32];
            key[0..8].copy_from_slice(&(i as u64).to_be_bytes());
            rng.fill(&mut key[8..]);
            // Simulate realistic value size (~100 bytes)
            let mut value = vec![0u8; 100];
            rng.fill(&mut value[..]);
            LeafData::new(key, value)
        })
        .collect()
}

/// Create test internal nodes
fn create_nodes(count: usize, leaf_base_tid: usize, rng: &mut ChaCha8Rng) -> Vec<PersistentHOTNode> {
    (0..count)
        .map(|i| {
            let mut node = PersistentHOTNode::empty(1);
            node.extraction_masks = [0x8000_0000_0000_0001, 0, 0, 0];

            // Add some children (mix of Temp and Real)
            let num_children = (i % 30) + 2;
            for j in 0..num_children {
                if j % 3 == 0 {
                    // Temp child (points to leaf)
                    node.children[j] = NodeRef::Temp((leaf_base_tid + j) as u64);
                } else {
                    // Real child
                    let mut hash = [0u8; 32];
                    rng.fill(&mut hash);
                    let child_id = NodeId::internal(0, &hash);
                    node.children[j] = NodeRef::Real(child_id);
                }
                node.sparse_partial_keys[j] = j as u32;
            }
            node
        })
        .collect()
}

fn run_profiling(leaf_count: usize, node_count: usize, desc: &str) {
    println!("\n============================================================");
    println!("Scale: {}", desc);
    println!("============================================================");

    let mut results = Vec::with_capacity(ITERATIONS);

    for i in 0..ITERATIONS {
        let tempdir = TempDir::new(&format!("commit_profiling_{}", i)).unwrap();
        let db = open_db(tempdir.path().to_str().unwrap(), 2);

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + i as u64);
        let leaves = create_leaves(leaf_count, &mut rng);
        let nodes = create_nodes(node_count, 0, &mut rng);

        let result = profile_commit::<Blake3Hasher>(leaves, nodes, &db);
        results.push(result);
    }

    // Calculate average
    let mut avg = ProfilingResult::default();
    avg.leaf_count = results[0].leaf_count;
    avg.node_count = results[0].node_count;
    for r in &results {
        avg.leaf_serialize_ns += r.leaf_serialize_ns;
        avg.leaf_hash_ns += r.leaf_hash_ns;
        avg.node_replace_ns += r.node_replace_ns;
        avg.node_serialize_ns += r.node_serialize_ns;
        avg.node_hash_ns += r.node_hash_ns;
        avg.db_write_ns += r.db_write_ns;
        avg.db_flush_ns += r.db_flush_ns;
        avg.total_bytes += r.total_bytes;
        avg.total_ns += r.total_ns;
    }
    let n = results.len() as u128;
    avg.leaf_serialize_ns /= n;
    avg.leaf_hash_ns /= n;
    avg.node_replace_ns /= n;
    avg.node_serialize_ns /= n;
    avg.node_hash_ns /= n;
    avg.db_write_ns /= n;
    avg.db_flush_ns /= n;
    avg.total_bytes /= results.len();
    avg.total_ns /= n;

    avg.print(&format!("Blake3 (avg of {} runs)", ITERATIONS));
}

fn main() {
    println!("=== HOT Commit Profiling (RocksDB) ===\n");

    // Test different scales
    run_profiling(1_000, 500, "1K leaves + 500 nodes");
    run_profiling(5_000, 2_500, "5K leaves + 2.5K nodes");
    run_profiling(10_000, 5_000, "10K leaves + 5K nodes");
    run_profiling(50_000, 25_000, "50K leaves + 25K nodes");
    run_profiling(100_000, 50_000, "100K leaves + 50K nodes");

    println!("\n Profiling completed");
}
