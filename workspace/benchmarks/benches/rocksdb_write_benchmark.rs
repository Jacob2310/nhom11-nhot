//! RocksDB Write Pattern Benchmark
//!
//! Verify hypothesis: For RocksDB, is writing fewer large values (4KB blocks) faster than writing many small values?
//!
//! ## Test Cases
//! - Case 1: No packing mode - simulates current HOT commit flow
//! - Case 2: Packing mode - 4KB blocks + index entries
//! - Case 3: Control group - blocks only, no index

use cfx_kvdb_rocksdb::{CompactionProfile, Database, DatabaseConfig};
use kvdb::{DBOp, DBTransaction};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::path::Path;
use std::time::{Duration, Instant};
use tempdir::TempDir;

// ============ Constants ============

const SEED: u64 = 42;
const RUNS: usize = 10;
const N: usize = 50_000; // 50k key-value pairs

// Key/Value sizes
const KEY_SIZE: usize = 40;          // NodeId size
const LEAF_VALUE_SIZE: usize = 72;   // Leaf node size
const INTERNAL_VALUE_SIZE: usize = 1300; // Internal node size
const LEAF_RATIO: f64 = 0.9;         // 90% leaves

// Packing mode constants
const BLOCK_SIZE: usize = 4096;      // 4KB blocks
const BLOCK_KEY_SIZE: usize = 13;    // BlockId size
const INDEX_KEY_SIZE: usize = 40;    // NodeId -> BlockLocation
const INDEX_VALUE_SIZE: usize = 17;  // BlockLocation size

// ============ Utilities ============

fn open_db(path: &str, columns: u32) -> Database {
    let mut config = DatabaseConfig::with_columns(columns);
    config.memory_budget = Some(128); // 128 MB
    config.compaction = CompactionProfile::auto(Path::new(path));
    config.disable_wal = false;
    config.enable_statistics = true;
    Database::open(&config, path).unwrap()
}

fn generate_random_bytes(rng: &mut ChaCha8Rng, size: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; size];
    rng.fill(&mut bytes[..]);
    bytes
}

struct BenchResult {
    write_time: Duration,
    flush_time: Duration,
    total_time: Duration,
    ops_count: usize,
    bytes_written: usize,
}

impl BenchResult {
    fn ops_per_sec(&self) -> f64 {
        self.ops_count as f64 / self.total_time.as_secs_f64()
    }

    fn mb_per_sec(&self) -> f64 {
        (self.bytes_written as f64 / 1024.0 / 1024.0) / self.total_time.as_secs_f64()
    }
}

// ============ Case 1: No packing mode ============

fn bench_case1_no_packing(db: &Database, rng: &mut ChaCha8Rng) -> BenchResult {
    let mut transaction = DBTransaction::new();
    let mut total_bytes = 0usize;

    // Generate N key-value pairs
    for i in 0..N {
        let key = generate_random_bytes(rng, KEY_SIZE);
        let value_size = if (i as f64 / N as f64) < LEAF_RATIO {
            LEAF_VALUE_SIZE
        } else {
            INTERNAL_VALUE_SIZE
        };
        let value = generate_random_bytes(rng, value_size);
        total_bytes += key.len() + value.len();
        transaction.ops.push(DBOp::Insert {
            col: 0,
            key: key.into(),
            value,
        });
    }

    // Measure write time
    let start = Instant::now();
    db.write_buffered(transaction);
    let write_time = start.elapsed();

    // Measure flush time
    let flush_start = Instant::now();
    db.flush().unwrap();
    let flush_time = flush_start.elapsed();

    BenchResult {
        write_time,
        flush_time,
        total_time: start.elapsed(),
        ops_count: N,
        bytes_written: total_bytes,
    }
}

// ============ Case 2: Packing mode (blocks + index) ============

fn bench_case2_packing(db: &Database, rng: &mut ChaCha8Rng) -> BenchResult {
    // Calculate number of blocks needed
    // Average value size = 0.9 * 72 + 0.1 * 1300 = 64.8 + 130 = 194.8 bytes
    // With overhead, we estimate each block can hold about 20 entries
    // So 50,000 entries / 20 ≈ 2,500 blocks
    // Using precise calculation

    let avg_value_size = (LEAF_VALUE_SIZE as f64 * LEAF_RATIO
        + INTERNAL_VALUE_SIZE as f64 * (1.0 - LEAF_RATIO)) as usize;
    let entries_per_block = BLOCK_SIZE / avg_value_size;
    let num_blocks = (N + entries_per_block - 1) / entries_per_block;

    let mut transaction = DBTransaction::new();
    let mut total_bytes = 0usize;

    // Write blocks
    for _ in 0..num_blocks {
        let block_key = generate_random_bytes(rng, BLOCK_KEY_SIZE);
        let block_value = generate_random_bytes(rng, BLOCK_SIZE);
        total_bytes += block_key.len() + block_value.len();
        transaction.ops.push(DBOp::Insert {
            col: 0,
            key: block_key.into(),
            value: block_value,
        });
    }

    // Write index
    for _ in 0..N {
        let index_key = generate_random_bytes(rng, INDEX_KEY_SIZE);
        let index_value = generate_random_bytes(rng, INDEX_VALUE_SIZE);
        total_bytes += index_key.len() + index_value.len();
        transaction.ops.push(DBOp::Insert {
            col: 0,
            key: index_key.into(),
            value: index_value,
        });
    }

    let ops_count = num_blocks + N;

    // Measure write time
    let start = Instant::now();
    db.write_buffered(transaction);
    let write_time = start.elapsed();

    // Measure flush time
    let flush_start = Instant::now();
    db.flush().unwrap();
    let flush_time = flush_start.elapsed();

    BenchResult {
        write_time,
        flush_time,
        total_time: start.elapsed(),
        ops_count,
        bytes_written: total_bytes,
    }
}

// ============ Case 3: Control group (blocks only) ============

fn bench_case3_blocks_only(db: &Database, rng: &mut ChaCha8Rng) -> BenchResult {
    // Same number of blocks as Case 2
    let avg_value_size = (LEAF_VALUE_SIZE as f64 * LEAF_RATIO
        + INTERNAL_VALUE_SIZE as f64 * (1.0 - LEAF_RATIO)) as usize;
    let entries_per_block = BLOCK_SIZE / avg_value_size;
    let num_blocks = (N + entries_per_block - 1) / entries_per_block;

    let mut transaction = DBTransaction::new();
    let mut total_bytes = 0usize;

    // Write blocks only
    for _ in 0..num_blocks {
        let block_key = generate_random_bytes(rng, BLOCK_KEY_SIZE);
        let block_value = generate_random_bytes(rng, BLOCK_SIZE);
        total_bytes += block_key.len() + block_value.len();
        transaction.ops.push(DBOp::Insert {
            col: 0,
            key: block_key.into(),
            value: block_value,
        });
    }

    // Measure write time
    let start = Instant::now();
    db.write_buffered(transaction);
    let write_time = start.elapsed();

    // Measure flush time
    let flush_start = Instant::now();
    db.flush().unwrap();
    let flush_time = flush_start.elapsed();

    BenchResult {
        write_time,
        flush_time,
        total_time: start.elapsed(),
        ops_count: num_blocks,
        bytes_written: total_bytes,
    }
}

// ============ Runner ============

fn run_benchmark<F>(name: &str, bench_fn: F)
where
    F: Fn(&Database, &mut ChaCha8Rng) -> BenchResult,
{
    let mut results = Vec::with_capacity(RUNS);

    for i in 0..RUNS {
        let tempdir = TempDir::new(&format!("rocksdb_bench_{}_{}", name, i)).unwrap();
        let db = open_db(tempdir.path().to_str().unwrap(), 1);
        let mut rng = ChaCha8Rng::seed_from_u64(SEED + i as u64);

        let result = bench_fn(&db, &mut rng);
        results.push(result);
    }

    // Calculate statistics
    let avg_total: f64 = results.iter().map(|r| r.total_time.as_millis() as f64).sum::<f64>() / RUNS as f64;
    let avg_write: f64 = results.iter().map(|r| r.write_time.as_millis() as f64).sum::<f64>() / RUNS as f64;
    let avg_flush: f64 = results.iter().map(|r| r.flush_time.as_millis() as f64).sum::<f64>() / RUNS as f64;
    let avg_ops: f64 = results.iter().map(|r| r.ops_per_sec()).sum::<f64>() / RUNS as f64;
    let avg_mb: f64 = results.iter().map(|r| r.mb_per_sec()).sum::<f64>() / RUNS as f64;
    let ops_count = results[0].ops_count;
    let bytes_written = results[0].bytes_written;

    println!("\n=== {} ===", name);
    println!("Ops count: {}", ops_count);
    println!("Bytes written: {} bytes ({:.2} MB)", bytes_written, bytes_written as f64 / 1024.0 / 1024.0);
    println!("Avg write_buffered time: {:.2} ms", avg_write);
    println!("Avg flush time: {:.2} ms", avg_flush);
    println!("Avg total time: {:.2} ms", avg_total);
    println!("Throughput: {:.0} ops/s, {:.2} MB/s", avg_ops, avg_mb);
}

fn main() {
    println!("========================================");
    println!("   RocksDB Write Pattern Benchmark");
    println!("========================================");
    println!("N = {} key-value pairs", N);
    println!("Key size: {} bytes", KEY_SIZE);
    println!("Leaf value size: {} bytes ({:.0}%)", LEAF_VALUE_SIZE, LEAF_RATIO * 100.0);
    println!("Internal value size: {} bytes ({:.0}%)", INTERNAL_VALUE_SIZE, (1.0 - LEAF_RATIO) * 100.0);
    println!("Block size: {} bytes", BLOCK_SIZE);
    println!("Runs: {}", RUNS);

    // Case 1: No packing
    run_benchmark("Case 1: No Packing (current mode)", bench_case1_no_packing);

    // Case 2: Packing (blocks + index)
    run_benchmark("Case 2: Packing (blocks + index)", bench_case2_packing);

    // Case 3: Control group (blocks only)
    run_benchmark("Case 3: Blocks Only (no index)", bench_case3_blocks_only);

    // Conclusion
    println!("\n========================================");
    println!("             Conclusion");
    println!("========================================");
}
