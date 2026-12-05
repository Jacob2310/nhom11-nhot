//! Proof Benchmark: HOT vs LVMT vs MPT
//!
//! Provide performance comparison data for the paper:
//! 1. Proof generation time
//! 2. Proof size (grouped by depth)
//! 3. Proof verification time
//!
//! Scenarios:
//! - Random: Random key generation
//! - Trace: Real trace data from Ethereum

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};

// Shared library imports
use asb_bench_lib::setup::{setup_hot, setup_hot_trace, setup_lvmt, setup_lvmt_trace, setup_mpt, HOTSetup};
use asb_bench_lib::stats::SizeStats;
use asb_bench_lib::trace::TraceConfig;
use asb_bench_lib::PROOF_SAMPLE_SIZE;

// HOT imports
use persistent_hot::hash::{Blake3Hasher, Keccak256Hasher};
use persistent_hot::proof::HOTProof;

// LVMT imports
use lvmt_db::{proof_serialized_size, Key, LvmtDB, Proof as LvmtProof};

// MPT imports
use asb_authdb::mpt_proof::MPTProof;

// ============ Constants ============

const SCALES: &[usize] = &[100_000, 500_000, 1_000_000];
const PROOF_SAMPLE_SIZE_BENCH: usize = 1000;

// ============ Random Scenario Benchmarks ============

fn bench_random_proof_size(c: &mut Criterion) {
    println!("\n");
    println!("========================================");
    println!("       RANDOM PROOF SIZE ANALYSIS");
    println!("  (sampling {} keys per scale)", PROOF_SAMPLE_SIZE_BENCH);
    println!("========================================");

    for &scale in SCALES {
        println!("\n--- Scale: {} keys ---", scale);
        let sample_count = std::cmp::min(PROOF_SAMPLE_SIZE_BENCH, scale);

        // HOT Blake3/Keccak256
        let hot_b3 = setup_hot::<Blake3Hasher>(scale);
        let mut stats_b3 = SizeStats::default();
        for key in hot_b3.keys.iter().take(sample_count) {
            let proof = hot_b3.tree.prove(key).unwrap().unwrap();
            let depth = proof.path.len();
            let size = proof.calc_size();
            stats_b3.add(depth, size);
        }
        stats_b3.print_table(&format!("HOT-Blake3/Keccak256 ({})", scale));

        // LVMT - Random keys
        let mut lvmt = setup_lvmt(scale);
        let mut stats_lvmt_random = SizeStats::default();
        for key in lvmt.keys.iter().take(sample_count) {
            let proof = lvmt.db.prove(key).unwrap();
            let depth = proof.1.len();
            let size = proof_serialized_size(&proof);
            stats_lvmt_random.add(depth, size);
        }
        stats_lvmt_random.print_table(&format!("LVMT-random ({})", scale));

        // LVMT - Deepest keys
        let mut stats_lvmt_deepest = SizeStats::default();
        let deepest_sample = std::cmp::min(sample_count, lvmt.keys_at_max_depth.len());
        if deepest_sample > 0 {
            println!(
                "   LVMT max depth: {}, keys at max depth: {}",
                lvmt.max_depth,
                lvmt.keys_at_max_depth.len()
            );
            for key in lvmt.keys_at_max_depth.iter().take(deepest_sample) {
                let proof = lvmt.db.prove(key).unwrap();
                let depth = proof.1.len();
                let size = proof_serialized_size(&proof);
                stats_lvmt_deepest.add(depth, size);
            }
            stats_lvmt_deepest.print_table(&format!("LVMT-deepest ({})", scale));
        }

        // MPT
        let mpt_setup = setup_mpt(scale);
        let mut stats_mpt = SizeStats::default();
        for key in mpt_setup.keys.iter().take(sample_count) {
            if let Some(proof) = mpt_setup.mpt.prove(key.clone()) {
                let depth = proof.proof_nodes.len();
                let size = bincode::serialize(&proof).unwrap().len();
                stats_mpt.add(depth, size);
            }
        }
        stats_mpt.print_table(&format!("MPT ({})", scale));
    }

    // Dummy benchmark to satisfy criterion
    c.bench_function("random_proof_size_analysis", |b| {
        b.iter(|| black_box(1 + 1))
    });
}

fn bench_random_prove(c: &mut Criterion) {
    let mut group = c.benchmark_group("random_prove");

    for &scale in SCALES {
        // HOT Blake3
        let hot_b3 = setup_hot::<Blake3Hasher>(scale);
        let keys_b3 = hot_b3.keys.clone();
        group.bench_with_input(BenchmarkId::new("HOT-Blake3", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let key = &keys_b3[idx % keys_b3.len()];
                idx += 1;
                black_box(hot_b3.tree.prove(key).unwrap())
            })
        });

        // HOT Keccak256
        let hot_k = setup_hot::<Keccak256Hasher>(scale);
        let keys_k = hot_k.keys.clone();
        group.bench_with_input(BenchmarkId::new("HOT-Keccak", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let key = &keys_k[idx % keys_k.len()];
                idx += 1;
                black_box(hot_k.tree.prove(key).unwrap())
            })
        });

        // LVMT - Random
        let mut lvmt = setup_lvmt(scale);
        let lvmt_keys = lvmt.keys.clone();
        group.bench_with_input(BenchmarkId::new("LVMT-random", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let key = &lvmt_keys[idx % lvmt_keys.len()];
                idx += 1;
                black_box(lvmt.db.prove(key).unwrap())
            })
        });

        // LVMT - Deepest (worst case)
        let deepest_keys = lvmt.keys_at_max_depth.clone();
        if !deepest_keys.is_empty() {
            group.bench_with_input(BenchmarkId::new("LVMT-deepest", scale), &scale, |b, _| {
                let mut idx = 0;
                b.iter(|| {
                    let key = &deepest_keys[idx % deepest_keys.len()];
                    idx += 1;
                    black_box(lvmt.db.prove(key).unwrap())
                })
            });
        }

        // MPT
        let mpt_setup = setup_mpt(scale);
        let mpt_keys = mpt_setup.keys.clone();
        group.bench_with_input(BenchmarkId::new("MPT", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let key = mpt_keys[idx % mpt_keys.len()].clone();
                idx += 1;
                black_box(mpt_setup.mpt.prove(key))
            })
        });
    }

    group.finish();
}

fn bench_random_verify(c: &mut Criterion) {
    let mut group = c.benchmark_group("random_verify");

    for &scale in SCALES {
        // HOT Blake3
        let hot_b3 = setup_hot::<Blake3Hasher>(scale);
        let proofs_b3: Vec<HOTProof> = hot_b3
            .keys
            .iter()
            .take(100)
            .map(|k| hot_b3.tree.prove(k).unwrap().unwrap())
            .collect();
        let root_b3 = hot_b3.root_id.clone();

        group.bench_with_input(BenchmarkId::new("HOT-Blake3", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_b3[idx % proofs_b3.len()];
                idx += 1;
                black_box(proof.verify::<Blake3Hasher>(&root_b3))
            })
        });

        // HOT Keccak256
        let hot_k = setup_hot::<Keccak256Hasher>(scale);
        let proofs_k: Vec<HOTProof> = hot_k
            .keys
            .iter()
            .take(100)
            .map(|k| hot_k.tree.prove(k).unwrap().unwrap())
            .collect();
        let root_k = hot_k.root_id.clone();

        group.bench_with_input(BenchmarkId::new("HOT-Keccak", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_k[idx % proofs_k.len()];
                idx += 1;
                black_box(proof.verify::<Keccak256Hasher>(&root_k))
            })
        });

        // LVMT - Random
        let mut lvmt = setup_lvmt(scale);
        let lvmt_keys: Vec<Key> = lvmt.keys.iter().take(100).cloned().collect();
        let proofs_lvmt: Vec<LvmtProof> =
            lvmt_keys.iter().map(|k| lvmt.db.prove(k).unwrap()).collect();
        let epoch_roots = lvmt.epoch_roots.clone();
        let pp = lvmt.pp.clone();

        group.bench_with_input(BenchmarkId::new("LVMT-random", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let key = &lvmt_keys[idx % lvmt_keys.len()];
                let proof = &proofs_lvmt[idx % proofs_lvmt.len()];
                idx += 1;
                black_box(LvmtDB::verify(key, proof, |epoch| epoch_roots[&epoch], &pp))
            })
        });

        // LVMT - Deepest
        let deepest_keys: Vec<Key> = lvmt.keys_at_max_depth.iter().take(100).cloned().collect();
        if !deepest_keys.is_empty() {
            let proofs_deepest: Vec<LvmtProof> = deepest_keys
                .iter()
                .map(|k| lvmt.db.prove(k).unwrap())
                .collect();
            let epoch_roots_clone = epoch_roots.clone();
            let pp_clone = pp.clone();

            group.bench_with_input(BenchmarkId::new("LVMT-deepest", scale), &scale, |b, _| {
                let mut idx = 0;
                b.iter(|| {
                    let key = &deepest_keys[idx % deepest_keys.len()];
                    let proof = &proofs_deepest[idx % proofs_deepest.len()];
                    idx += 1;
                    black_box(LvmtDB::verify(
                        key,
                        proof,
                        |epoch| epoch_roots_clone[&epoch],
                        &pp_clone,
                    ))
                })
            });
        }

        // MPT
        let mpt_setup = setup_mpt(scale);
        let mpt_keys: Vec<Vec<u8>> = mpt_setup.keys.iter().take(100).cloned().collect();
        let proofs_mpt: Vec<MPTProof> = mpt_keys
            .iter()
            .filter_map(|k| mpt_setup.mpt.prove(k.clone()))
            .collect();
        let mpt_root = mpt_setup.root;

        group.bench_with_input(BenchmarkId::new("MPT", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_mpt[idx % proofs_mpt.len()];
                idx += 1;
                black_box(proof.verify(&mpt_root))
            })
        });
    }

    group.finish();
}

// ============ Trace Scenario Benchmarks ============

fn bench_trace_proof_size(c: &mut Criterion) {
    let config = TraceConfig::from_env();

    println!("\n");
    println!("========================================");
    println!("       TRACE PROOF SIZE ANALYSIS");
    println!("   Trace dir: {}", config.trace_dir);
    println!("   Warmup epochs: {}", config.warmup_epochs);
    println!("========================================");

    // HOT Blake3
    let hot_b3: Option<HOTSetup<Blake3Hasher>> = setup_hot_trace(&config);
    if let Some(ref setup) = hot_b3 {
        let sample_count = std::cmp::min(PROOF_SAMPLE_SIZE_BENCH, setup.keys.len());
        let mut stats_b3 = SizeStats::default();
        for key in setup.keys.iter().take(sample_count) {
            if let Ok(Some(proof)) = setup.tree.prove(key) {
                let depth = proof.path.len();
                let size = proof.calc_size();
                stats_b3.add(depth, size);
            }
        }
        stats_b3.print_table(&format!(
            "HOT-Blake3 (Trace, {} keys)",
            setup.keys.len()
        ));
    } else {
        println!("WARNING: Could not load HOT trace data");
    }

    // LVMT with trace data
    if let Some(mut lvmt) = setup_lvmt_trace(&config) {
        let sample_count = std::cmp::min(PROOF_SAMPLE_SIZE_BENCH, lvmt.keys.len());
        let mut stats_lvmt_random = SizeStats::default();
        for key in lvmt.keys.iter().take(sample_count) {
            let proof = lvmt.db.prove(key).unwrap();
            let depth = proof.1.len();
            let size = proof_serialized_size(&proof);
            stats_lvmt_random.add(depth, size);
        }
        stats_lvmt_random.print_table(&format!("LVMT-trace ({} keys)", lvmt.keys.len()));

        // Deepest
        let deepest_sample = std::cmp::min(sample_count, lvmt.keys_at_max_depth.len());
        if deepest_sample > 0 {
            let mut stats_lvmt_deepest = SizeStats::default();
            for key in lvmt.keys_at_max_depth.iter().take(deepest_sample) {
                let proof = lvmt.db.prove(key).unwrap();
                let depth = proof.1.len();
                let size = proof_serialized_size(&proof);
                stats_lvmt_deepest.add(depth, size);
            }
            stats_lvmt_deepest.print_table(&format!(
                "LVMT-trace-deepest ({} keys, max_depth={})",
                lvmt.keys_at_max_depth.len(),
                lvmt.max_depth
            ));
        }

        // MPT with matching scale
        if let Some(ref hot_setup) = hot_b3 {
            let scale = std::cmp::max(hot_setup.keys.len(), lvmt.keys.len());
            let mpt_setup = setup_mpt(scale);
            let mut stats_mpt = SizeStats::default();
            for key in mpt_setup.keys.iter().take(sample_count) {
                if let Some(proof) = mpt_setup.mpt.prove(key.clone()) {
                    let depth = proof.proof_nodes.len();
                    let size = bincode::serialize(&proof).unwrap().len();
                    stats_mpt.add(depth, size);
                }
            }
            stats_mpt.print_table(&format!("MPT ({} keys)", scale));
        }
    } else {
        println!("WARNING: Could not load LVMT trace data");
    }

    // Dummy benchmark
    c.bench_function("trace_proof_size_analysis", |b| {
        b.iter(|| black_box(1 + 1))
    });
}

fn bench_trace_prove(c: &mut Criterion) {
    let config = TraceConfig::from_env();

    println!("\n");
    println!("========================================");
    println!("       TRACE PROVE PERFORMANCE");
    println!("   Warmup epochs: {}", config.warmup_epochs);
    println!("========================================");

    // HOT Blake3 - check setup first
    let hot_b3: Option<HOTSetup<Blake3Hasher>> = setup_hot_trace(&config);
    let setup = match hot_b3 {
        Some(s) => s,
        None => {
            println!("WARNING: Could not load trace data, skipping trace benchmarks");
            c.bench_function("trace_prove_skipped", |b| b.iter(|| black_box(1)));
            return;
        }
    };

    let mut group = c.benchmark_group("trace_prove");
    group.sample_size(50);

    let keys = setup.keys.clone();
    let scale = keys.len();
    println!("   HOT Blake3: {} keys", scale);

    group.bench_with_input(BenchmarkId::new("HOT-Blake3", scale), &scale, |b, _| {
        let mut idx = 0;
        b.iter(|| {
            let key = &keys[idx % keys.len()];
            idx += 1;
            black_box(setup.tree.prove(key).unwrap())
        })
    });

    // LVMT with trace data
    if let Some(mut lvmt) = setup_lvmt_trace(&config) {
        let lvmt_keys = lvmt.keys.clone();
        let lvmt_scale = lvmt_keys.len();
        group.bench_with_input(BenchmarkId::new("LVMT-trace", lvmt_scale), &lvmt_scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let key = &lvmt_keys[idx % lvmt_keys.len()];
                idx += 1;
                black_box(lvmt.db.prove(key).unwrap())
            })
        });

        let deepest_keys = lvmt.keys_at_max_depth.clone();
        if !deepest_keys.is_empty() {
            group.bench_with_input(BenchmarkId::new("LVMT-trace-deepest", lvmt_scale), &lvmt_scale, |b, _| {
                let mut idx = 0;
                b.iter(|| {
                    let key = &deepest_keys[idx % deepest_keys.len()];
                    idx += 1;
                    black_box(lvmt.db.prove(key).unwrap())
                })
            });
        }
        println!("   LVMT-trace: {} keys", lvmt_scale);
    } else {
        println!("WARNING: Could not load LVMT trace data");
    }

    // MPT
    let mpt_setup = setup_mpt(scale);
    let mpt_keys = mpt_setup.keys.clone();
    group.bench_with_input(BenchmarkId::new("MPT", scale), &scale, |b, _| {
        let mut idx = 0;
        b.iter(|| {
            let key = mpt_keys[idx % mpt_keys.len()].clone();
            idx += 1;
            black_box(mpt_setup.mpt.prove(key))
        })
    });

    group.finish();
}

fn bench_trace_verify(c: &mut Criterion) {
    let config = TraceConfig::from_env();

    println!("\n");
    println!("========================================");
    println!("       TRACE VERIFY PERFORMANCE");
    println!("   Warmup epochs: {}", config.warmup_epochs);
    println!("========================================");

    // HOT Blake3 - check setup first
    let hot_b3: Option<HOTSetup<Blake3Hasher>> = setup_hot_trace(&config);
    let setup = match hot_b3 {
        Some(s) => s,
        None => {
            println!("WARNING: Could not load trace data, skipping trace benchmarks");
            c.bench_function("trace_verify_skipped", |b| b.iter(|| black_box(1)));
            return;
        }
    };

    let mut group = c.benchmark_group("trace_verify");
    group.sample_size(50);

    let scale = setup.keys.len();
    println!("   HOT Blake3: {} keys", scale);

    let proofs_b3: Vec<HOTProof> = setup
        .keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup.tree.prove(k).ok().flatten())
        .collect();
    let root_b3 = setup.root_id.clone();

    if !proofs_b3.is_empty() {
        group.bench_with_input(BenchmarkId::new("HOT-Blake3", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_b3[idx % proofs_b3.len()];
                idx += 1;
                black_box(proof.verify::<Blake3Hasher>(&root_b3))
            })
        });
    }

    // LVMT with trace data
    if let Some(mut lvmt) = setup_lvmt_trace(&config) {
        let lvmt_keys: Vec<Key> = lvmt.keys.iter().take(PROOF_SAMPLE_SIZE).cloned().collect();
        let proofs_lvmt: Vec<LvmtProof> =
            lvmt_keys.iter().map(|k| lvmt.db.prove(k).unwrap()).collect();
        let epoch_roots = lvmt.epoch_roots.clone();
        let pp = lvmt.pp.clone();
        let lvmt_scale = lvmt.keys.len();

        if !proofs_lvmt.is_empty() {
            group.bench_with_input(BenchmarkId::new("LVMT-trace", lvmt_scale), &lvmt_scale, |b, _| {
                let mut idx = 0;
                b.iter(|| {
                    let key = &lvmt_keys[idx % lvmt_keys.len()];
                    let proof = &proofs_lvmt[idx % proofs_lvmt.len()];
                    idx += 1;
                    black_box(LvmtDB::verify(key, proof, |epoch| epoch_roots[&epoch], &pp))
                })
            });
        }

        // LVMT Trace Deepest
        let deepest_keys: Vec<Key> = lvmt
            .keys_at_max_depth
            .iter()
            .take(PROOF_SAMPLE_SIZE)
            .cloned()
            .collect();
        if !deepest_keys.is_empty() {
            let proofs_deepest: Vec<LvmtProof> = deepest_keys
                .iter()
                .map(|k| lvmt.db.prove(k).unwrap())
                .collect();
            let epoch_roots_clone = epoch_roots.clone();
            let pp_clone = pp.clone();

            group.bench_with_input(BenchmarkId::new("LVMT-trace-deepest", lvmt_scale), &lvmt_scale, |b, _| {
                let mut idx = 0;
                b.iter(|| {
                    let key = &deepest_keys[idx % deepest_keys.len()];
                    let proof = &proofs_deepest[idx % proofs_deepest.len()];
                    idx += 1;
                    black_box(LvmtDB::verify(
                        key,
                        proof,
                        |epoch| epoch_roots_clone[&epoch],
                        &pp_clone,
                    ))
                })
            });
        }
        println!("   LVMT-trace: {} keys", lvmt_scale);
    } else {
        println!("WARNING: Could not load LVMT trace data");
    }

    // MPT
    let mpt_setup = setup_mpt(scale);
    let mpt_keys: Vec<Vec<u8>> = mpt_setup
        .keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .cloned()
        .collect();
    let proofs_mpt: Vec<MPTProof> = mpt_keys
        .iter()
        .filter_map(|k| mpt_setup.mpt.prove(k.clone()))
        .collect();
    let mpt_root = mpt_setup.root;

    if !proofs_mpt.is_empty() {
        group.bench_with_input(BenchmarkId::new("MPT", scale), &scale, |b, _| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_mpt[idx % proofs_mpt.len()];
                idx += 1;
                black_box(proof.verify(&mpt_root))
            })
        });
    }

    group.finish();
}

// ============ Criterion Groups ============

criterion_group!(
    random_benches,
    bench_random_proof_size,
    bench_random_prove,
    bench_random_verify
);

criterion_group!(
    trace_benches,
    bench_trace_proof_size,
    bench_trace_prove,
    bench_trace_verify
);

criterion_main!(random_benches, trace_benches);
