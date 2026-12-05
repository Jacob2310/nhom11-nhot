//! LVMT Deepest Case Benchmark
//!
//! Benchmarks prove, proof size, and verify performance for worst-case (deepest) keys.
//!
//! Usage:
//!   WARMUP_EPOCHS=200 cargo run --release --bin lvmt_deepest_bench
//!   WARMUP_EPOCHS=20 cargo run --release --bin lvmt_deepest_bench  # Quick test

use asb_bench_lib::setup::setup_lvmt_trace;
use asb_bench_lib::trace::TraceConfig;
use lvmt_db::lvmt_db::LvmtDB;
use lvmt_db::proof_serialized_size;
use std::time::{Duration, Instant};

// proof_size uses the correct API from lvmt_db
fn proof_size(proof: &lvmt_db::Proof) -> usize {
    proof_serialized_size(proof)
}

const SAMPLE_SIZE: usize = 100;
const ITERATIONS: usize = 10;

fn main() {
    let config = TraceConfig::from_env();

    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║           LVMT Deepest Case Benchmark                        ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║ Warmup epochs: {:>6}                                        ║", config.warmup_epochs);
    println!("║ Group size:    {:>6}                                        ║", config.group_size);
    println!("╚══════════════════════════════════════════════════════════════╝");
    println!();

    // Setup
    let setup_start = Instant::now();
    let setup = match setup_lvmt_trace(&config) {
        Some(s) => s,
        None => {
            eprintln!("ERROR: Failed to setup LVMT with trace data");
            std::process::exit(1);
        }
    };
    let setup_time = setup_start.elapsed();

    println!();
    println!("Setup completed in {:.2?}", setup_time);
    println!("Total keys: {}", setup.keys.len());
    println!("Max depth: {}", setup.max_depth);
    println!("Keys at max depth: {}", setup.keys_at_max_depth.len());
    println!();

    if setup.keys_at_max_depth.is_empty() {
        eprintln!("ERROR: No keys at max depth found. Try increasing WARMUP_EPOCHS.");
        std::process::exit(1);
    }

    // Prepare samples
    let deepest_keys: Vec<_> = setup.keys_at_max_depth.iter().take(SAMPLE_SIZE).collect();
    let random_keys: Vec<_> = setup.keys.iter().take(SAMPLE_SIZE).collect();

    let deepest_count = deepest_keys.len();
    let random_count = random_keys.len();

    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║                    BENCHMARK RESULTS                         ║");
    println!("╠══════════════════════════════════════════════════════════════╣");

    // Need mutable db for prove
    let mut db = setup.db;
    let pp = setup.pp;
    let epoch_roots = setup.epoch_roots;

    // ============ PROVE BENCHMARK ============
    println!("║                                                              ║");
    println!("║  [1] PROVE PERFORMANCE                                       ║");
    println!("║                                                              ║");

    // Warmup
    for key in deepest_keys.iter().take(3) {
        let _ = db.prove(key);
    }

    // Deepest prove
    let mut deepest_prove_times = Vec::with_capacity(deepest_count);
    for key in &deepest_keys {
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            let _ = db.prove(key);
        }
        deepest_prove_times.push(start.elapsed() / ITERATIONS as u32);
    }

    // Random prove
    let mut random_prove_times = Vec::with_capacity(random_count);
    for key in &random_keys {
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            let _ = db.prove(key);
        }
        random_prove_times.push(start.elapsed() / ITERATIONS as u32);
    }

    let deepest_prove_avg = avg_duration(&deepest_prove_times);
    let random_prove_avg = avg_duration(&random_prove_times);
    let prove_ratio = deepest_prove_avg.as_nanos() as f64 / random_prove_avg.as_nanos() as f64;

    println!("║  Deepest avg:  {:>10.2?}  (n={})                       ║", deepest_prove_avg, deepest_count);
    println!("║  Random avg:   {:>10.2?}  (n={})                      ║", random_prove_avg, random_count);
    println!("║  Ratio:        {:>10.2}x                                   ║", prove_ratio);

    // ============ PROOF SIZE ============
    println!("║                                                              ║");
    println!("║  [2] PROOF SIZE                                              ║");
    println!("║                                                              ║");

    let mut deepest_sizes = Vec::with_capacity(deepest_count);
    let mut deepest_proofs = Vec::with_capacity(deepest_count);
    for key in &deepest_keys {
        let proof = db.prove(key).unwrap();
        let size = proof_size(&proof);
        deepest_sizes.push(size);
        deepest_proofs.push((key, proof));
    }

    let mut random_sizes = Vec::with_capacity(random_count);
    let mut random_proofs = Vec::with_capacity(random_count);
    for key in &random_keys {
        let proof = db.prove(key).unwrap();
        let size = proof_size(&proof);
        random_sizes.push(size);
        random_proofs.push((key, proof));
    }

    let deepest_size_avg = deepest_sizes.iter().sum::<usize>() / deepest_count;
    let random_size_avg = random_sizes.iter().sum::<usize>() / random_count;
    let size_ratio = deepest_size_avg as f64 / random_size_avg as f64;

    println!("║  Deepest avg:  {:>10} bytes                             ║", deepest_size_avg);
    println!("║  Random avg:   {:>10} bytes                             ║", random_size_avg);
    println!("║  Ratio:        {:>10.2}x                                   ║", size_ratio);

    // ============ VERIFY BENCHMARK ============
    println!("║                                                              ║");
    println!("║  [3] VERIFY PERFORMANCE                                      ║");
    println!("║                                                              ║");

    let epoch_root_fn = |epoch: u64| -> ethereum_types::H256 {
        epoch_roots.get(&epoch).copied().unwrap_or_default()
    };

    // Deepest verify
    let mut deepest_verify_times = Vec::with_capacity(deepest_count);
    for (key, proof) in &deepest_proofs {
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            let _ = LvmtDB::verify(key, proof, epoch_root_fn, &pp);
        }
        deepest_verify_times.push(start.elapsed() / ITERATIONS as u32);
    }

    // Random verify
    let mut random_verify_times = Vec::with_capacity(random_count);
    for (key, proof) in &random_proofs {
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            let _ = LvmtDB::verify(key, proof, epoch_root_fn, &pp);
        }
        random_verify_times.push(start.elapsed() / ITERATIONS as u32);
    }

    let deepest_verify_avg = avg_duration(&deepest_verify_times);
    let random_verify_avg = avg_duration(&random_verify_times);
    let verify_ratio = deepest_verify_avg.as_nanos() as f64 / random_verify_avg.as_nanos() as f64;

    println!("║  Deepest avg:  {:>10.2?}  (n={})                       ║", deepest_verify_avg, deepest_count);
    println!("║  Random avg:   {:>10.2?}  (n={})                      ║", random_verify_avg, random_count);
    println!("║  Ratio:        {:>10.2}x                                   ║", verify_ratio);

    // ============ SUMMARY ============
    println!("║                                                              ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║                       SUMMARY                                ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║                  Deepest      Random       Ratio             ║");
    println!("║  Prove:      {:>10.2?}  {:>10.2?}    {:>5.2}x             ║",
             deepest_prove_avg, random_prove_avg, prove_ratio);
    println!("║  Size:       {:>10} B {:>10} B    {:>5.2}x             ║",
             deepest_size_avg, random_size_avg, size_ratio);
    println!("║  Verify:     {:>10.2?}  {:>10.2?}    {:>5.2}x             ║",
             deepest_verify_avg, random_verify_avg, verify_ratio);
    println!("╚══════════════════════════════════════════════════════════════╝");

    // Detailed depth breakdown
    println!();
    println!("Depth Distribution:");
    let depths = db.collect_key_depths();
    for (depth, count) in depths.iter().enumerate() {
        if *count > 0 {
            let pct = (*count as f64 / setup.keys.len() as f64) * 100.0;
            println!("  Level {:>2}: {:>8} keys ({:>5.2}%)", depth, count, pct);
        }
    }
}

fn avg_duration(durations: &[Duration]) -> Duration {
    if durations.is_empty() {
        Duration::ZERO
    } else {
        durations.iter().sum::<Duration>() / durations.len() as u32
    }
}

