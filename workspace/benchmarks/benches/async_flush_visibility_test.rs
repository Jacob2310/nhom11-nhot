//! Test: Is reading safe during async flush?
//!
//! Scenario:
//! 1. Thread A: triggers flush() after write_buffered()
//! 2. Thread B: reads data during flush() execution
//!
//! Run: cargo bench --bench async_flush_visibility_test -p asb-main

use cfx_kvdb_rocksdb::{CompactionProfile, Database, DatabaseConfig};
use kvdb::{DBOp, DBTransaction};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Instant;
use tempdir::TempDir;

const SEED: u64 = 42;
const NUM_KEYS: usize = 500_000;  // 500K keys
const VALUE_SIZE: usize = 500;    // 500 bytes per value
const KEY_SIZE: usize = 40;       // Total data size ~250MB

fn open_db(path: &str, columns: u32) -> Database {
    let mut config = DatabaseConfig::with_columns(columns);
    config.memory_budget = Some(256);
    config.compaction = CompactionProfile::auto(Path::new(path));
    config.disable_wal = false;
    Database::open(&config, path).unwrap()
}

fn main() {
    println!("=== Async Flush Visibility Test ===\n");
    println!("Test: Is reading safe during flush() execution?\n");

    let tempdir = TempDir::new("async_flush_test").unwrap();
    let db = Arc::new(open_db(tempdir.path().to_str().unwrap(), 1));

    let mut rng = ChaCha8Rng::seed_from_u64(SEED);

    // Step 1: Pre-write large amount of data (without flush)
    println!("Step 1: Writing {} KV pairs (without flush)", NUM_KEYS);
    let mut keys: Vec<Vec<u8>> = Vec::with_capacity(NUM_KEYS);

    for _ in 0..NUM_KEYS {
        let mut key = vec![0u8; KEY_SIZE];
        let mut value = vec![0u8; VALUE_SIZE];
        rng.fill(&mut key[..]);
        rng.fill(&mut value[..]);

        db.write_buffered(DBTransaction {
            ops: vec![DBOp::Insert {
                col: 0,
                key: key.clone().into(),
                value,
            }],
        });
        keys.push(key);
    }
    println!("  Write completed, data is in MemTable\n");

    // Step 2: Verify data is readable immediately after write
    println!("Step 2: Verify data is readable before flush");
    let sample_key = &keys[0];
    let result = db.get(0, sample_key).unwrap();
    assert!(result.is_some(), "Data should be readable before flush!");
    println!("  Confirmed: data is readable before flush\n");

    // Step 3: Start async flush with concurrent read test
    println!("Step 3: Start async flush + concurrent read test");

    let flush_started = Arc::new(AtomicBool::new(false));
    let flush_done = Arc::new(AtomicBool::new(false));
    let read_count = Arc::new(AtomicUsize::new(0));
    let read_failures = Arc::new(AtomicUsize::new(0));

    // Clone for thread usage
    let db_flush = Arc::clone(&db);
    let flush_started_clone = Arc::clone(&flush_started);
    let flush_done_clone = Arc::clone(&flush_done);

    let db_read = Arc::clone(&db);
    let keys_clone = keys.clone();
    let read_count_clone = Arc::clone(&read_count);
    let read_failures_clone = Arc::clone(&read_failures);
    let flush_started_read = Arc::clone(&flush_started);
    let flush_done_read = Arc::clone(&flush_done);

    // Flush thread
    let flush_thread = thread::spawn(move || {
        println!("  [Flush Thread] Starting flush...");
        flush_started_clone.store(true, Ordering::SeqCst);

        let start = Instant::now();
        db_flush.flush().unwrap();
        let elapsed = start.elapsed();

        flush_done_clone.store(true, Ordering::SeqCst);
        println!("  [Flush Thread] Flush completed, elapsed: {:?}", elapsed);
    });

    // Read thread: continuously read during flush
    let read_thread = thread::spawn(move || {
        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 1);

        // Wait for flush to start
        while !flush_started_read.load(Ordering::SeqCst) {
            thread::yield_now();
        }

        println!("  [Read Thread] Flush started, beginning concurrent reads...");

        // Continuously read during flush
        while !flush_done_read.load(Ordering::SeqCst) {
            let idx = rng.gen_range(0..keys_clone.len());
            let key = &keys_clone[idx];

            match db_read.get(0, key) {
                Ok(Some(_)) => {
                    read_count_clone.fetch_add(1, Ordering::Relaxed);
                }
                Ok(None) => {
                    read_failures_clone.fetch_add(1, Ordering::Relaxed);
                    println!("  [Read Thread] WARNING: Read failed! key index = {}", idx);
                }
                Err(e) => {
                    read_failures_clone.fetch_add(1, Ordering::Relaxed);
                    println!("  [Read Thread] ERROR: {:?}", e);
                }
            }
        }

        println!("  [Read Thread] Flush completed, stopping reads");
    });

    // Wait for both threads to complete
    flush_thread.join().unwrap();
    read_thread.join().unwrap();

    // Statistics result
    let total_reads = read_count.load(Ordering::Relaxed);
    let failures = read_failures.load(Ordering::Relaxed);

    println!("\n=== Test Results ===");
    println!("  Successful reads during flush: {}", total_reads);
    println!("  Failed reads during flush: {}", failures);

    if failures == 0 {
        println!("\n[PASS] Conclusion: Reading is completely safe during async flush!");
    } else {
        println!("\n[FAIL] Warning: Read failures occurred during async flush!");
    }

    // Step 4: Verify again after flush
    println!("\nStep 4: Verify data integrity after flush");
    let mut post_flush_failures = 0;
    for (i, key) in keys.iter().enumerate() {
        if db.get(0, key).unwrap().is_none() {
            post_flush_failures += 1;
            if post_flush_failures <= 5 {
                println!("  WARNING: key {} lost after flush!", i);
            }
        }
    }

    if post_flush_failures == 0 {
        println!("  [PASS] All {} keys are still readable after flush", NUM_KEYS);
    } else {
        println!("  [FAIL] {} keys lost after flush!", post_flush_failures);
    }
}
