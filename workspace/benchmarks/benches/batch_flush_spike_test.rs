//! Test batch flush spike behavior
//!
//! Comparison:
//! 1. Flush after every write
//! 2. Flush after N batch writes
//!
//! Run: cargo bench --bench batch_flush_spike_test -p asb-main

use cfx_kvdb_rocksdb::{CompactionProfile, Database, DatabaseConfig};
use kvdb::{DBOp, DBTransaction};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::path::Path;
use std::time::{Duration, Instant};
use tempdir::TempDir;

const SEED: u64 = 42;
const TOTAL_OPS: usize = 10_000;   // Total write operations
const VALUE_SIZE: usize = 500;     // Simulated node size
const KEY_SIZE: usize = 40;        // NodeId size

fn open_db(path: &str, columns: u32) -> Database {
    let mut config = DatabaseConfig::with_columns(columns);
    config.memory_budget = Some(256);
    config.compaction = CompactionProfile::auto(Path::new(path));
    config.disable_wal = false;
    Database::open(&config, path).unwrap()
}

fn generate_kv(rng: &mut ChaCha8Rng) -> (Vec<u8>, Vec<u8>) {
    let mut key = vec![0u8; KEY_SIZE];
    let mut value = vec![0u8; VALUE_SIZE];
    rng.fill(&mut key[..]);
    rng.fill(&mut value[..]);
    (key, value)
}

/// Flush after every write
fn test_flush_every_time(db: &Database, rng: &mut ChaCha8Rng) -> Vec<Duration> {
    let mut flush_times = Vec::with_capacity(TOTAL_OPS);

    for _ in 0..TOTAL_OPS {
        let (key, value) = generate_kv(rng);
        db.write_buffered(DBTransaction {
            ops: vec![DBOp::Insert {
                col: 0,
                key: key.into(),
                value,
            }],
        });

        let start = Instant::now();
        db.flush().unwrap();
        flush_times.push(start.elapsed());
    }

    flush_times
}

/// Flush after N batch writes
fn test_batch_flush(db: &Database, rng: &mut ChaCha8Rng, batch_size: usize) -> Vec<Duration> {
    let mut flush_times = Vec::new();
    let num_batches = TOTAL_OPS / batch_size;

    for _ in 0..num_batches {
        // Write batch_size KV pairs
        for _ in 0..batch_size {
            let (key, value) = generate_kv(rng);
            db.write_buffered(DBTransaction {
                ops: vec![DBOp::Insert {
                    col: 0,
                    key: key.into(),
                    value,
                }],
            });
        }

        // Batch flush
        let start = Instant::now();
        db.flush().unwrap();
        flush_times.push(start.elapsed());
    }

    flush_times
}

fn analyze_times(name: &str, times: &[Duration]) {
    let total: Duration = times.iter().sum();
    let avg = total / times.len() as u32;
    let max = times.iter().max().unwrap();
    let min = times.iter().min().unwrap();

    // Calculate standard deviation
    let avg_us = avg.as_micros() as f64;
    let variance: f64 = times
        .iter()
        .map(|t| {
            let diff = t.as_micros() as f64 - avg_us;
            diff * diff
        })
        .sum::<f64>()
        / times.len() as f64;
    let std_dev = variance.sqrt();

    // Calculate P99
    let mut sorted: Vec<_> = times.iter().copied().collect();
    sorted.sort();
    let p99_idx = (times.len() as f64 * 0.99) as usize;
    let p99 = sorted.get(p99_idx).unwrap_or(max);

    println!("=== {} ===", name);
    println!("  Flush count: {}", times.len());
    println!("  Total time:  {:>8.2} ms", total.as_secs_f64() * 1000.0);
    println!("  Avg time:    {:>8.2} us", avg.as_micros());
    println!("  Min time:    {:>8.2} us", min.as_micros());
    println!("  Max time:    {:>8.2} us (SPIKE)", max.as_micros());
    println!("  P99 time:    {:>8.2} us", p99.as_micros());
    println!("  Std dev:     {:>8.2} us", std_dev);
    println!(
        "  Spike ratio: {:>8.2}x (max/avg)",
        max.as_micros() as f64 / avg.as_micros() as f64
    );
}

fn main() {
    println!("=== Batch Flush Spike Test ===");
    println!("Total ops: {}, Value size: {} bytes\n", TOTAL_OPS, VALUE_SIZE);

    // Test 1: Flush every time
    {
        let tempdir = TempDir::new("flush_every").unwrap();
        let db = open_db(tempdir.path().to_str().unwrap(), 1);
        let mut rng = ChaCha8Rng::seed_from_u64(SEED);
        let times = test_flush_every_time(&db, &mut rng);
        analyze_times("Flush Every Time", &times);
    }

    println!();

    // Test 2: Batch 10
    {
        let tempdir = TempDir::new("batch_10").unwrap();
        let db = open_db(tempdir.path().to_str().unwrap(), 1);
        let mut rng = ChaCha8Rng::seed_from_u64(SEED);
        let times = test_batch_flush(&db, &mut rng, 10);
        analyze_times("Batch 10", &times);
    }

    println!();

    // Test 3: Batch 100
    {
        let tempdir = TempDir::new("batch_100").unwrap();
        let db = open_db(tempdir.path().to_str().unwrap(), 1);
        let mut rng = ChaCha8Rng::seed_from_u64(SEED);
        let times = test_batch_flush(&db, &mut rng, 100);
        analyze_times("Batch 100", &times);
    }

    println!();

    // Test 4: Batch 1000
    {
        let tempdir = TempDir::new("batch_1000").unwrap();
        let db = open_db(tempdir.path().to_str().unwrap(), 1);
        let mut rng = ChaCha8Rng::seed_from_u64(SEED);
        let times = test_batch_flush(&db, &mut rng, 1000);
        analyze_times("Batch 1000", &times);
    }

    println!("\n=== Conclusion ===");
    println!("Larger batch size leads to longer single flush time (larger spike)");
    println!("But total time may be shorter due to reduced fixed overhead from fewer flush operations");
}
