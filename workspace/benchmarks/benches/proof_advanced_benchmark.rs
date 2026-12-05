//! Advanced Proof Benchmark: HOT proof types comparison
//!
//! Benchmarks for:
//! 1. Single-point membership proof
//! 2. Single-point non-membership proof
//! 3. Multi-point membership proof
//! 4. Range proof
//!
//! Scenarios:
//! - Random keys
//! - Real trace data

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::collections::BTreeMap;
use std::env;

// Shared library imports
use asb_bench_lib::setup::{setup_hot, setup_hot_trace};
use asb_bench_lib::stats::{print_proof_size_table, ProofSizeStats};
use asb_bench_lib::trace::TraceConfig;
use asb_bench_lib::{DEFAULT_GROUP_SIZE, PROOF_SAMPLE_SIZE, SEED};

use persistent_hot::hash::{Blake3Hasher, Keccak256Hasher};
use persistent_hot::proof::multi::HOTMultiProof;
use persistent_hot::proof::non_membership::HOTNonMembershipProof;
use persistent_hot::proof::range::HOTRangeProof;
use persistent_hot::proof::HOTProof;

// ============ Constants ============

const DEFAULT_TREE_SIZE: usize = 100_000;
const MULTI_POINT_SIZES: &[usize] = &[10, 100, 1000];
const RANGE_SIZES: &[usize] = &[10, 100, 1000];

// ============ Proof Size Benchmarks ============

fn bench_random_proof_size(c: &mut Criterion) {
    let tree_size = env::var("TREE_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_TREE_SIZE);

    println!("\n");
    println!("========================================");
    println!("   RANDOM PROOF SIZE ANALYSIS (Blake3)");
    println!("   Tree size: {} keys", tree_size);
    println!("========================================");

    let setup = setup_hot::<Blake3Hasher>(tree_size);
    let mut stats: BTreeMap<&str, ProofSizeStats> = BTreeMap::new();
    let mut rng = ChaCha8Rng::seed_from_u64(SEED + 1);

    // 1. Membership proof
    let mut membership_stats = ProofSizeStats::default();
    for key in setup.keys.iter().take(PROOF_SAMPLE_SIZE) {
        if let Ok(Some(proof)) = setup.tree.prove(key) {
            membership_stats.add(proof.calc_size());
        }
    }
    stats.insert("membership", membership_stats);

    // 2. Non-membership proof
    let mut non_membership_stats = ProofSizeStats::default();
    for key in setup.non_existing_keys.iter().take(PROOF_SAMPLE_SIZE) {
        if let Ok(Some(proof)) = setup.tree.prove_non_membership(key) {
            non_membership_stats.add(proof.calc_size());
        }
    }
    stats.insert("non-membership", non_membership_stats);

    // 3. Multi-point proof (different sizes)
    for &batch_size in MULTI_POINT_SIZES {
        if setup.keys.len() <= batch_size {
            continue;
        }
        let mut multi_stats = ProofSizeStats::default();
        let max_start = setup.keys.len() - batch_size;
        for _ in 0..PROOF_SAMPLE_SIZE {
            let start_idx = rng.gen_range(0..max_start);
            let batch_keys: Vec<[u8; 32]> = setup.keys[start_idx..start_idx + batch_size]
                .iter()
                .copied()
                .collect();
            if let Ok(Some(proof)) = setup.tree.prove_multi(&batch_keys) {
                multi_stats.add(proof.calc_size());
            }
        }
        stats.insert(
            match batch_size {
                10 => "multi-10",
                100 => "multi-100",
                1000 => "multi-1000",
                _ => continue,
            },
            multi_stats,
        );
    }

    // 4. Range proof (different sizes)
    for &range_size in RANGE_SIZES {
        if setup.keys.len() <= range_size + 1 {
            continue;
        }
        let mut range_stats = ProofSizeStats::default();
        let max_start = setup.keys.len() - range_size - 1;
        for _ in 0..PROOF_SAMPLE_SIZE {
            let start_idx = rng.gen_range(0..max_start);
            let first = &setup.keys[start_idx];
            let last = &setup.keys[start_idx + range_size];
            if let Ok(Some(proof)) = setup.tree.prove_range(first, last) {
                range_stats.add(proof.calc_size());
            }
        }
        stats.insert(
            match range_size {
                10 => "range-10",
                100 => "range-100",
                1000 => "range-1000",
                _ => continue,
            },
            range_stats,
        );
    }

    print_proof_size_table(
        &format!("HOT Proof Size (Blake3, Random, {} keys)", tree_size),
        &stats,
    );

    // Dummy benchmark for criterion
    c.bench_function("random_proof_size_analysis", |b| {
        b.iter(|| black_box(1 + 1))
    });
}

fn bench_trace_proof_size(c: &mut Criterion) {
    let config = TraceConfig::from_env();

    println!("\n");
    println!("========================================");
    println!("   TRACE PROOF SIZE ANALYSIS (Blake3)");
    println!("   Warmup epochs: {}", config.warmup_epochs);
    println!("========================================");

    let setup = match setup_hot_trace::<Blake3Hasher>(&config) {
        Some(s) => s,
        None => {
            println!("WARNING: Could not load trace data from {}", config.trace_dir);
            c.bench_function("trace_proof_size_skipped", |b| b.iter(|| black_box(1)));
            return;
        }
    };

    println!("   Tree keys: {}", setup.keys.len());

    let mut stats: BTreeMap<&str, ProofSizeStats> = BTreeMap::new();
    let mut rng = ChaCha8Rng::seed_from_u64(SEED + 1);

    // 1. Membership proof
    let mut membership_stats = ProofSizeStats::default();
    let sample_size = std::cmp::min(PROOF_SAMPLE_SIZE, setup.keys.len());
    for key in setup.keys.iter().take(sample_size) {
        if let Ok(Some(proof)) = setup.tree.prove(key) {
            membership_stats.add(proof.calc_size());
        }
    }
    stats.insert("membership", membership_stats);

    // 2. Non-membership proof
    let mut non_membership_stats = ProofSizeStats::default();
    for key in setup.non_existing_keys.iter().take(sample_size) {
        if let Ok(Some(proof)) = setup.tree.prove_non_membership(key) {
            non_membership_stats.add(proof.calc_size());
        }
    }
    stats.insert("non-membership", non_membership_stats);

    // 3. Multi-point proof
    for &batch_size in MULTI_POINT_SIZES {
        if setup.keys.len() < batch_size {
            continue;
        }
        let mut multi_stats = ProofSizeStats::default();
        let sample_count = std::cmp::min(PROOF_SAMPLE_SIZE, setup.keys.len() / batch_size);
        for _ in 0..sample_count {
            let start_idx = rng.gen_range(0..setup.keys.len().saturating_sub(batch_size));
            let batch_keys: Vec<[u8; 32]> = setup.keys[start_idx..start_idx + batch_size]
                .iter()
                .copied()
                .collect();
            if let Ok(Some(proof)) = setup.tree.prove_multi(&batch_keys) {
                multi_stats.add(proof.calc_size());
            }
        }
        if multi_stats.count() > 0 {
            stats.insert(
                match batch_size {
                    10 => "multi-10",
                    100 => "multi-100",
                    1000 => "multi-1000",
                    _ => continue,
                },
                multi_stats,
            );
        }
    }

    // 4. Range proof
    for &range_size in RANGE_SIZES {
        if setup.keys.len() < range_size + 1 {
            continue;
        }
        let mut range_stats = ProofSizeStats::default();
        let sample_count = std::cmp::min(PROOF_SAMPLE_SIZE, setup.keys.len() / range_size);
        for _ in 0..sample_count {
            let start_idx = rng.gen_range(0..setup.keys.len().saturating_sub(range_size + 1));
            let first = &setup.keys[start_idx];
            let last = &setup.keys[start_idx + range_size];
            if let Ok(Some(proof)) = setup.tree.prove_range(first, last) {
                range_stats.add(proof.calc_size());
            }
        }
        if range_stats.count() > 0 {
            stats.insert(
                match range_size {
                    10 => "range-10",
                    100 => "range-100",
                    1000 => "range-1000",
                    _ => continue,
                },
                range_stats,
            );
        }
    }

    print_proof_size_table(
        &format!(
            "HOT Proof Size (Blake3, Trace, {} keys)",
            setup.keys.len()
        ),
        &stats,
    );

    c.bench_function("trace_proof_size_analysis", |b| {
        b.iter(|| black_box(1 + 1))
    });
}

// ============ Prove Performance Benchmarks ============

fn bench_random_prove(c: &mut Criterion) {
    let tree_size = env::var("TREE_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_TREE_SIZE);

    let mut group = c.benchmark_group("random_prove");
    group.sample_size(DEFAULT_GROUP_SIZE);

    // Blake3 setup
    let setup_b3 = setup_hot::<Blake3Hasher>(tree_size);
    let keys_b3 = setup_b3.keys.clone();
    let non_keys_b3 = setup_b3.non_existing_keys.clone();

    // Keccak256 setup
    let setup_k = setup_hot::<Keccak256Hasher>(tree_size);
    let keys_k = setup_k.keys.clone();
    let non_keys_k = setup_k.non_existing_keys.clone();

    // === Membership Proof ===
    group.bench_function(BenchmarkId::new("membership", "Blake3"), |b| {
        let mut idx = 0;
        b.iter(|| {
            let key = &keys_b3[idx % keys_b3.len()];
            idx += 1;
            black_box(setup_b3.tree.prove(key).unwrap())
        })
    });

    group.bench_function(BenchmarkId::new("membership", "Keccak"), |b| {
        let mut idx = 0;
        b.iter(|| {
            let key = &keys_k[idx % keys_k.len()];
            idx += 1;
            black_box(setup_k.tree.prove(key).unwrap())
        })
    });

    // === Non-membership Proof ===
    if !non_keys_b3.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let key = &non_keys_b3[idx % non_keys_b3.len()];
                idx += 1;
                black_box(setup_b3.tree.prove_non_membership(key).unwrap())
            })
        });
    }

    if !non_keys_k.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let key = &non_keys_k[idx % non_keys_k.len()];
                idx += 1;
                black_box(setup_k.tree.prove_non_membership(key).unwrap())
            })
        });
    }

    // === Multi-point Proof ===
    for &batch_size in MULTI_POINT_SIZES {
        if keys_b3.len() <= batch_size {
            continue;
        }
        let batch_name = format!("multi_{}", batch_size);
        let max_start = keys_b3.len() - batch_size;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let batches_b3: Vec<Vec<[u8; 32]>> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                keys_b3[start..start + batch_size].to_vec()
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let batches_k: Vec<Vec<[u8; 32]>> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                keys_k[start..start + batch_size].to_vec()
            })
            .collect();

        group.bench_function(BenchmarkId::new(&batch_name, "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let batch = &batches_b3[idx % batches_b3.len()];
                idx += 1;
                black_box(setup_b3.tree.prove_multi(batch).unwrap())
            })
        });

        group.bench_function(BenchmarkId::new(&batch_name, "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let batch = &batches_k[idx % batches_k.len()];
                idx += 1;
                black_box(setup_k.tree.prove_multi(batch).unwrap())
            })
        });
    }

    // === Range Proof ===
    for &range_size in RANGE_SIZES {
        if keys_b3.len() <= range_size + 1 {
            continue;
        }
        let range_name = format!("range_{}", range_size);
        let max_start = keys_b3.len() - range_size - 1;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let ranges_b3: Vec<([u8; 32], [u8; 32])> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                (keys_b3[start], keys_b3[start + range_size])
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let ranges_k: Vec<([u8; 32], [u8; 32])> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                (keys_k[start], keys_k[start + range_size])
            })
            .collect();

        group.bench_function(BenchmarkId::new(&range_name, "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let (first, last) = &ranges_b3[idx % ranges_b3.len()];
                idx += 1;
                black_box(setup_b3.tree.prove_range(first, last).unwrap())
            })
        });

        group.bench_function(BenchmarkId::new(&range_name, "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let (first, last) = &ranges_k[idx % ranges_k.len()];
                idx += 1;
                black_box(setup_k.tree.prove_range(first, last).unwrap())
            })
        });
    }

    group.finish();
}

// ============ Verify Performance Benchmarks ============

fn bench_random_verify(c: &mut Criterion) {
    let tree_size = env::var("TREE_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_TREE_SIZE);

    let mut group = c.benchmark_group("random_verify");
    group.sample_size(DEFAULT_GROUP_SIZE);

    // Blake3 setup
    let setup_b3 = setup_hot::<Blake3Hasher>(tree_size);
    let root_b3 = setup_b3.root_id.clone();

    // Keccak256 setup
    let setup_k = setup_hot::<Keccak256Hasher>(tree_size);
    let root_k = setup_k.root_id.clone();

    // === Membership Proof ===
    let proofs_membership_b3: Vec<HOTProof> = setup_b3
        .keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_b3.tree.prove(k).ok().flatten())
        .collect();

    let proofs_membership_k: Vec<HOTProof> = setup_k
        .keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_k.tree.prove(k).ok().flatten())
        .collect();

    group.bench_function(BenchmarkId::new("membership", "Blake3"), |b| {
        let mut idx = 0;
        b.iter(|| {
            let proof = &proofs_membership_b3[idx % proofs_membership_b3.len()];
            idx += 1;
            black_box(proof.verify::<Blake3Hasher>(&root_b3))
        })
    });

    group.bench_function(BenchmarkId::new("membership", "Keccak"), |b| {
        let mut idx = 0;
        b.iter(|| {
            let proof = &proofs_membership_k[idx % proofs_membership_k.len()];
            idx += 1;
            black_box(proof.verify::<Keccak256Hasher>(&root_k))
        })
    });

    // === Non-membership Proof ===
    let proofs_non_membership_b3: Vec<HOTNonMembershipProof> = setup_b3
        .non_existing_keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_b3.tree.prove_non_membership(k).ok().flatten())
        .collect();

    let proofs_non_membership_k: Vec<HOTNonMembershipProof> = setup_k
        .non_existing_keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_k.tree.prove_non_membership(k).ok().flatten())
        .collect();

    if !proofs_non_membership_b3.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_non_membership_b3[idx % proofs_non_membership_b3.len()];
                idx += 1;
                black_box(proof.verify::<Blake3Hasher>(Some(&root_b3)))
            })
        });
    }

    if !proofs_non_membership_k.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_non_membership_k[idx % proofs_non_membership_k.len()];
                idx += 1;
                black_box(proof.verify::<Keccak256Hasher>(Some(&root_k)))
            })
        });
    }

    // === Multi-point Proof ===
    for &batch_size in MULTI_POINT_SIZES {
        if setup_b3.keys.len() <= batch_size {
            continue;
        }
        let batch_name = format!("multi_{}", batch_size);
        let max_start = setup_b3.keys.len() - batch_size;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let proofs_multi_b3: Vec<HOTMultiProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let batch: Vec<[u8; 32]> = setup_b3.keys[start..start + batch_size].to_vec();
                setup_b3.tree.prove_multi(&batch).ok().flatten()
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let proofs_multi_k: Vec<HOTMultiProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let batch: Vec<[u8; 32]> = setup_k.keys[start..start + batch_size].to_vec();
                setup_k.tree.prove_multi(&batch).ok().flatten()
            })
            .collect();

        if !proofs_multi_b3.is_empty() {
            let proofs_b3 = proofs_multi_b3;
            group.bench_function(BenchmarkId::new(&batch_name, "Blake3"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_b3[idx % proofs_b3.len()];
                    idx += 1;
                    black_box(proof.verify::<Blake3Hasher>(&root_b3))
                })
            });
        }

        if !proofs_multi_k.is_empty() {
            let proofs_k = proofs_multi_k;
            group.bench_function(BenchmarkId::new(&batch_name, "Keccak"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_k[idx % proofs_k.len()];
                    idx += 1;
                    black_box(proof.verify::<Keccak256Hasher>(&root_k))
                })
            });
        }
    }

    // === Range Proof ===
    for &range_size in RANGE_SIZES {
        if setup_b3.keys.len() <= range_size + 1 {
            continue;
        }
        let range_name = format!("range_{}", range_size);
        let max_start = setup_b3.keys.len() - range_size - 1;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let proofs_range_b3: Vec<HOTRangeProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let first = &setup_b3.keys[start];
                let last = &setup_b3.keys[start + range_size];
                setup_b3.tree.prove_range(first, last).ok().flatten()
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let proofs_range_k: Vec<HOTRangeProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let first = &setup_k.keys[start];
                let last = &setup_k.keys[start + range_size];
                setup_k.tree.prove_range(first, last).ok().flatten()
            })
            .collect();

        if !proofs_range_b3.is_empty() {
            let proofs_b3 = proofs_range_b3;
            group.bench_function(BenchmarkId::new(&range_name, "Blake3"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_b3[idx % proofs_b3.len()];
                    idx += 1;
                    black_box(proof.verify::<Blake3Hasher>(&root_b3))
                })
            });
        }

        if !proofs_range_k.is_empty() {
            let proofs_k = proofs_range_k;
            group.bench_function(BenchmarkId::new(&range_name, "Keccak"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_k[idx % proofs_k.len()];
                    idx += 1;
                    black_box(proof.verify::<Keccak256Hasher>(&root_k))
                })
            });
        }
    }

    group.finish();
}

// ============ Trace Prove Performance Benchmarks ============

fn bench_trace_prove(c: &mut Criterion) {
    let config = TraceConfig::from_env();

    println!("\n");
    println!("========================================");
    println!("   TRACE PROVE PERFORMANCE");
    println!("   Warmup epochs: {}", config.warmup_epochs);
    println!("========================================");

    // Blake3 setup
    let setup_b3 = match setup_hot_trace::<Blake3Hasher>(&config) {
        Some(s) => s,
        None => {
            println!("WARNING: Could not load trace data from {}", config.trace_dir);
            c.bench_function("trace_prove_skipped", |b| b.iter(|| black_box(1)));
            return;
        }
    };

    // Keccak256 setup
    let setup_k = match setup_hot_trace::<Keccak256Hasher>(&config) {
        Some(s) => s,
        None => {
            println!("WARNING: Could not load Keccak trace data");
            c.bench_function("trace_prove_keccak_skipped", |b| b.iter(|| black_box(1)));
            return;
        }
    };

    println!(
        "   Blake3 keys: {}, Keccak keys: {}",
        setup_b3.keys.len(),
        setup_k.keys.len()
    );

    let mut group = c.benchmark_group("trace_prove");
    group.sample_size(DEFAULT_GROUP_SIZE);

    let keys_b3 = setup_b3.keys.clone();
    let non_keys_b3 = setup_b3.non_existing_keys.clone();
    let keys_k = setup_k.keys.clone();
    let non_keys_k = setup_k.non_existing_keys.clone();

    // === Membership Proof ===
    group.bench_function(BenchmarkId::new("membership", "Blake3"), |b| {
        let mut idx = 0;
        b.iter(|| {
            let key = &keys_b3[idx % keys_b3.len()];
            idx += 1;
            black_box(setup_b3.tree.prove(key).unwrap())
        })
    });

    group.bench_function(BenchmarkId::new("membership", "Keccak"), |b| {
        let mut idx = 0;
        b.iter(|| {
            let key = &keys_k[idx % keys_k.len()];
            idx += 1;
            black_box(setup_k.tree.prove(key).unwrap())
        })
    });

    // === Non-membership Proof ===
    if !non_keys_b3.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let key = &non_keys_b3[idx % non_keys_b3.len()];
                idx += 1;
                black_box(setup_b3.tree.prove_non_membership(key).unwrap())
            })
        });
    }

    if !non_keys_k.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let key = &non_keys_k[idx % non_keys_k.len()];
                idx += 1;
                black_box(setup_k.tree.prove_non_membership(key).unwrap())
            })
        });
    }

    // === Multi-point Proof ===
    for &batch_size in MULTI_POINT_SIZES {
        if keys_b3.len() <= batch_size {
            continue;
        }
        let batch_name = format!("multi_{}", batch_size);
        let max_start = keys_b3.len() - batch_size;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let batches_b3: Vec<Vec<[u8; 32]>> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                keys_b3[start..start + batch_size].to_vec()
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let batches_k: Vec<Vec<[u8; 32]>> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                keys_k[start..start + batch_size].to_vec()
            })
            .collect();

        group.bench_function(BenchmarkId::new(&batch_name, "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let batch = &batches_b3[idx % batches_b3.len()];
                idx += 1;
                black_box(setup_b3.tree.prove_multi(batch).unwrap())
            })
        });

        group.bench_function(BenchmarkId::new(&batch_name, "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let batch = &batches_k[idx % batches_k.len()];
                idx += 1;
                black_box(setup_k.tree.prove_multi(batch).unwrap())
            })
        });
    }

    // === Range Proof ===
    for &range_size in RANGE_SIZES {
        if keys_b3.len() <= range_size + 1 {
            continue;
        }
        let range_name = format!("range_{}", range_size);
        let max_start = keys_b3.len() - range_size - 1;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let ranges_b3: Vec<([u8; 32], [u8; 32])> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                (keys_b3[start], keys_b3[start + range_size])
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let ranges_k: Vec<([u8; 32], [u8; 32])> = (0..PROOF_SAMPLE_SIZE)
            .map(|_| {
                let start = rng.gen_range(0..max_start);
                (keys_k[start], keys_k[start + range_size])
            })
            .collect();

        group.bench_function(BenchmarkId::new(&range_name, "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let (first, last) = &ranges_b3[idx % ranges_b3.len()];
                idx += 1;
                black_box(setup_b3.tree.prove_range(first, last).unwrap())
            })
        });

        group.bench_function(BenchmarkId::new(&range_name, "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let (first, last) = &ranges_k[idx % ranges_k.len()];
                idx += 1;
                black_box(setup_k.tree.prove_range(first, last).unwrap())
            })
        });
    }

    group.finish();
}

// ============ Trace Verify Performance Benchmarks ============

fn bench_trace_verify(c: &mut Criterion) {
    let config = TraceConfig::from_env();

    println!("\n");
    println!("========================================");
    println!("   TRACE VERIFY PERFORMANCE");
    println!("   Warmup epochs: {}", config.warmup_epochs);
    println!("========================================");

    // Blake3 setup
    let setup_b3 = match setup_hot_trace::<Blake3Hasher>(&config) {
        Some(s) => s,
        None => {
            println!("WARNING: Could not load trace data from {}", config.trace_dir);
            c.bench_function("trace_verify_skipped", |b| b.iter(|| black_box(1)));
            return;
        }
    };
    let root_b3 = setup_b3.root_id.clone();

    // Keccak256 setup
    let setup_k = match setup_hot_trace::<Keccak256Hasher>(&config) {
        Some(s) => s,
        None => {
            println!("WARNING: Could not load Keccak trace data");
            c.bench_function("trace_verify_keccak_skipped", |b| b.iter(|| black_box(1)));
            return;
        }
    };
    let root_k = setup_k.root_id.clone();

    println!(
        "   Blake3 keys: {}, Keccak keys: {}",
        setup_b3.keys.len(),
        setup_k.keys.len()
    );

    let mut group = c.benchmark_group("trace_verify");
    group.sample_size(DEFAULT_GROUP_SIZE);

    // === Membership Proof ===
    let proofs_membership_b3: Vec<HOTProof> = setup_b3
        .keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_b3.tree.prove(k).ok().flatten())
        .collect();

    let proofs_membership_k: Vec<HOTProof> = setup_k
        .keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_k.tree.prove(k).ok().flatten())
        .collect();

    if !proofs_membership_b3.is_empty() {
        group.bench_function(BenchmarkId::new("membership", "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_membership_b3[idx % proofs_membership_b3.len()];
                idx += 1;
                black_box(proof.verify::<Blake3Hasher>(&root_b3))
            })
        });
    }

    if !proofs_membership_k.is_empty() {
        group.bench_function(BenchmarkId::new("membership", "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_membership_k[idx % proofs_membership_k.len()];
                idx += 1;
                black_box(proof.verify::<Keccak256Hasher>(&root_k))
            })
        });
    }

    // === Non-membership Proof ===
    let proofs_non_membership_b3: Vec<HOTNonMembershipProof> = setup_b3
        .non_existing_keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_b3.tree.prove_non_membership(k).ok().flatten())
        .collect();

    let proofs_non_membership_k: Vec<HOTNonMembershipProof> = setup_k
        .non_existing_keys
        .iter()
        .take(PROOF_SAMPLE_SIZE)
        .filter_map(|k| setup_k.tree.prove_non_membership(k).ok().flatten())
        .collect();

    if !proofs_non_membership_b3.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Blake3"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_non_membership_b3[idx % proofs_non_membership_b3.len()];
                idx += 1;
                black_box(proof.verify::<Blake3Hasher>(Some(&root_b3)))
            })
        });
    }

    if !proofs_non_membership_k.is_empty() {
        group.bench_function(BenchmarkId::new("non_membership", "Keccak"), |b| {
            let mut idx = 0;
            b.iter(|| {
                let proof = &proofs_non_membership_k[idx % proofs_non_membership_k.len()];
                idx += 1;
                black_box(proof.verify::<Keccak256Hasher>(Some(&root_k)))
            })
        });
    }

    // === Multi-point Proof ===
    for &batch_size in MULTI_POINT_SIZES {
        if setup_b3.keys.len() <= batch_size {
            continue;
        }
        let batch_name = format!("multi_{}", batch_size);
        let max_start = setup_b3.keys.len() - batch_size;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let proofs_multi_b3: Vec<HOTMultiProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let batch: Vec<[u8; 32]> = setup_b3.keys[start..start + batch_size].to_vec();
                setup_b3.tree.prove_multi(&batch).ok().flatten()
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 2);
        let proofs_multi_k: Vec<HOTMultiProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let batch: Vec<[u8; 32]> = setup_k.keys[start..start + batch_size].to_vec();
                setup_k.tree.prove_multi(&batch).ok().flatten()
            })
            .collect();

        if !proofs_multi_b3.is_empty() {
            let proofs_b3 = proofs_multi_b3;
            group.bench_function(BenchmarkId::new(&batch_name, "Blake3"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_b3[idx % proofs_b3.len()];
                    idx += 1;
                    black_box(proof.verify::<Blake3Hasher>(&root_b3))
                })
            });
        }

        if !proofs_multi_k.is_empty() {
            let proofs_k = proofs_multi_k;
            group.bench_function(BenchmarkId::new(&batch_name, "Keccak"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_k[idx % proofs_k.len()];
                    idx += 1;
                    black_box(proof.verify::<Keccak256Hasher>(&root_k))
                })
            });
        }
    }

    // === Range Proof ===
    for &range_size in RANGE_SIZES {
        if setup_b3.keys.len() <= range_size + 1 {
            continue;
        }
        let range_name = format!("range_{}", range_size);
        let max_start = setup_b3.keys.len() - range_size - 1;

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let proofs_range_b3: Vec<HOTRangeProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let first = &setup_b3.keys[start];
                let last = &setup_b3.keys[start + range_size];
                setup_b3.tree.prove_range(first, last).ok().flatten()
            })
            .collect();

        let mut rng = ChaCha8Rng::seed_from_u64(SEED + 3);
        let proofs_range_k: Vec<HOTRangeProof> = (0..PROOF_SAMPLE_SIZE)
            .filter_map(|_| {
                let start = rng.gen_range(0..max_start);
                let first = &setup_k.keys[start];
                let last = &setup_k.keys[start + range_size];
                setup_k.tree.prove_range(first, last).ok().flatten()
            })
            .collect();

        if !proofs_range_b3.is_empty() {
            let proofs_b3 = proofs_range_b3;
            group.bench_function(BenchmarkId::new(&range_name, "Blake3"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_b3[idx % proofs_b3.len()];
                    idx += 1;
                    black_box(proof.verify::<Blake3Hasher>(&root_b3))
                })
            });
        }

        if !proofs_range_k.is_empty() {
            let proofs_k = proofs_range_k;
            group.bench_function(BenchmarkId::new(&range_name, "Keccak"), |b| {
                let mut idx = 0;
                b.iter(|| {
                    let proof = &proofs_k[idx % proofs_k.len()];
                    idx += 1;
                    black_box(proof.verify::<Keccak256Hasher>(&root_k))
                })
            });
        }
    }

    group.finish();
}

// ============ Criterion Groups ============

criterion_group!(
    proof_size,
    bench_random_proof_size,
    bench_trace_proof_size
);

criterion_group!(prove_perf, bench_random_prove, bench_trace_prove);

criterion_group!(verify_perf, bench_random_verify, bench_trace_verify);

criterion_main!(proof_size, prove_perf, verify_perf);
