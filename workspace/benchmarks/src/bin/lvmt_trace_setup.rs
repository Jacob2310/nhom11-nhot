//! Standalone LVMT trace setup runner
//!
//! Usage:
//!   cargo run --release --bin lvmt_trace_setup
//!   WARMUP_EPOCHS=300 cargo run --release --bin lvmt_trace_setup
//!   TRACE_DIR=/path/to/trace cargo run --release --bin lvmt_trace_setup

use asb_bench_lib::setup::setup_lvmt_trace;
use asb_bench_lib::trace::TraceConfig;
use std::time::Instant;

fn main() {
    let config = TraceConfig::from_env();

    println!("LVMT Trace Setup");
    println!("================");
    println!("Trace dir: {}", config.trace_dir);
    println!("Warmup epochs: {}", config.warmup_epochs);
    println!("Group size: {}", config.group_size);
    println!();

    let start = Instant::now();

    match setup_lvmt_trace(&config) {
        Some(mut setup) => {
            let elapsed = start.elapsed();
            println!();
            println!("Setup completed in {:.2?}", elapsed);
            println!("Total keys: {}", setup.keys.len());
            println!("Average depth: {:.2}", setup.avg_depth);
            println!("Max depth: {}", setup.max_depth);
            println!("Keys at max depth: {}", setup.keys_at_max_depth.len());
            println!("Epochs stored: {}", setup.epoch_roots.len());

            // Print depth distribution
            let depths = setup.db.collect_key_depths();
            println!();
            println!("Depth distribution:");
            for (depth, count) in depths.iter().enumerate() {
                if *count > 0 {
                    println!("  Level {}: {} keys", depth, count);
                }
            }

            // Sample worst-case proof
            if !setup.keys_at_max_depth.is_empty() {
                println!();
                println!("Sampling worst-case proof...");
                let sample_key = &setup.keys_at_max_depth[0];
                match setup.db.prove(sample_key) {
                    Ok(proof) => {
                        println!("  Proof depth (levels): {}", proof.1.len());
                    }
                    Err(e) => {
                        println!("  Failed to generate proof: {:?}", e);
                    }
                }
            }
        }
        None => {
            eprintln!("ERROR: Failed to setup LVMT with trace data");
            eprintln!("Check that trace files exist in the trace directory");
            std::process::exit(1);
        }
    }
}
