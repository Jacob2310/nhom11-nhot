//! Additional evaluation suites for E2, E3 (simRate), E4/E5 trace & ablation,
//! Table 4 throughput, D6 consolidation storm, Fig. 5 cache trace, and E7 sensitivity/proofs.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use kvdb::{DBKey, DBOp, DBTransaction, KeyValueDB};
use parity_journaldb::{reset_mpt_metrics, set_mpt_metrics_enabled, snapshot_mpt_metrics, Algorithm};
use persistent_hot::hash::{Hasher, Keccak256Hasher};
use persistent_hot::tree::{CommitCachePolicy, HOTTree, HashingMode};
#[cfg(feature = "parallel-commit")]
use rayon::prelude::*;
use trie_db::TrieMut;

use super::*;

// ============================================================================
// Binary trace reader (units_60m.bin / blocks_300.bin written by build_e6_units.py)
// ============================================================================

pub fn load_trace_batches(path: &Path) -> Vec<Vec<([u8; 32], [u8; 32])>> {
    let mut r = BufReader::new(File::open(path).expect("open trace bin"));
    let mut u4 = [0u8; 4];
    r.read_exact(&mut u4).expect("read num_batches");
    let count = u32::from_le_bytes(u4) as usize;
    let mut batches = Vec::with_capacity(count);
    for _ in 0..count {
        r.read_exact(&mut u4).expect("read batch len");
        let n = u32::from_le_bytes(u4) as usize;
        let mut batch = Vec::with_capacity(n);
        for _ in 0..n {
            let mut k = [0u8; 32];
            let mut v = [0u8; 32];
            r.read_exact(&mut k).expect("read k");
            r.read_exact(&mut v).expect("read v");
            batch.push((k, v));
        }
        batches.push(batch);
    }
    batches
}

fn percentile_sorted(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * pct).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

struct HotRunMetrics {
    b_total_pw: f64,
    b_crit_med: f64,
    bg_share: f64,
    p_med: f64,
    c_med: f64,
    t_med: f64,
    kops_med: f64,
    wa: f64,
    wa_wal: f64,
    bytes_written: u64,
    flush_write_bytes: u64,
    compact_write_bytes: u64,
    wal_file_bytes: u64,
}

fn run_hot_configured(
    ckpt_dir: &Path,
    work_dir: &Path,
    atk_keys: &[[u8; 32]],
    trace_batches: Option<&[Vec<([u8; 32], [u8; 32])>]>,
    wk_name: &str,
    round: usize,
    warmup_units: usize,
    units: usize,
    unit_writes: usize,
    cache_mb: usize,
    chain_l: u16,
    drop_cache: bool,
    raw_unit_file: &mut BufWriter<File>,
) -> HotRunMetrics {
    clone_rocksdb_checkpoint(ckpt_dir, work_dir);
    if drop_cache {
        drop_os_page_cache();
    }

    let (num_keys, base_ver, root_id) = load_hot_checkpoint_meta(ckpt_dir);
    let prefix16 = weth_prefix16();
    let db = open_rocksdb(work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
        .with_commit_cache_policy(CommitCachePolicy::All);
    #[cfg(feature = "d3")]
    {
        tree = tree.with_chain_limit(chain_l);
    }
    let _ = chain_l;
    tree.root_id = Some(root_id);
    tree.version = base_ver;
    tree.cost_metrics.enabled.store(false, Ordering::Relaxed);

    let mut prng: u64 = 0x9E37_79B9_7F4A_7C15u64
        ^ ((round as u64) << 32)
        ^ match wk_name {
            "uniform" => 0x1111,
            "attack" => 0x2222,
            _ => 0x3333,
        };

    let total_units = warmup_units + units;
    let mut batches: Vec<Vec<([u8; 32], [u8; 32])>> = Vec::with_capacity(total_units);
    let mut batch_sizes: Vec<usize> = Vec::with_capacity(total_units);
    for u_idx in 0..total_units {
        let tag = ((round * 31 + u_idx + 1) & 0xfe) as u8 | 1;
        let w = match wk_name {
            "uniform" => gen_uniform_writes(&mut prng, 10_000_000.min(num_keys), unit_writes, &prefix16, tag),
            "attack" => atk_keys
                .iter()
                .take(unit_writes)
                .enumerate()
                .map(|(j, k)| {
                    let mut v = [tag; 32];
                    v[0] = ((j + round + u_idx) & 0xff) as u8 | 1;
                    (*k, v)
                })
                .collect(),
            "trace" => {
                let tb = trace_batches.expect("trace_batches required for trace workload");
                let idx = (round * total_units + u_idx) % tb.len();
                tb[idx].clone()
            }
            other => panic!("Unknown workload {}", other),
        };
        batch_sizes.push(w.len().max(1));
        batches.push(w);
    }

    let mut b_crit_vec = Vec::with_capacity(units);
    let mut p_vec = Vec::with_capacity(units);
    let mut c_vec = Vec::with_capacity(units);
    let mut t_vec = Vec::with_capacity(units);
    let mut kops_vec = Vec::with_capacity(units);
    let mut total_crit_bytes: u64 = 0;
    let mut total_bg_bytes: u64 = 0;
    let mut total_writes: u64 = 0;

    for (u_idx, writes) in batches.into_iter().enumerate() {
        let is_warmup = u_idx < warmup_units;
        let w_len = batch_sizes[u_idx];
        if u_idx == warmup_units {
            #[cfg(feature = "d3")]
            tree.wait_consolidation();
            db.flush_memtables().unwrap();
            db.wait_for_compactions();
            db.reset_storage_layer_stats();
            tree.cost_metrics.enabled.store(true, Ordering::Relaxed);
        }
        tree.cost_metrics.reset();

        let t_all = Instant::now();
        for (k, v) in writes {
            tree.insert(&k, v.to_vec()).expect("insert ok");
        }
        let t_commit = Instant::now();
        tree.commit(base_ver + u_idx as u64).expect("commit ok");
        let commit_ms = t_commit.elapsed().as_secs_f64() * 1000.0;
        let total_ms = t_all.elapsed().as_secs_f64() * 1000.0;

        if !is_warmup {
            let snap = tree.cost_metrics.snapshot();
            let u = w_len as f64;
            let b_crit_pw = snap.payload_bytes as f64 / u;
            let p_pw = snap.keccak_perms as f64 / u;
            total_crit_bytes += snap.payload_bytes;
            total_bg_bytes += snap.bg_consolidated_bytes;
            total_writes += w_len as u64;
            b_crit_vec.push(b_crit_pw);
            p_vec.push(p_pw);
            c_vec.push(commit_ms);
            t_vec.push(total_ms);
            kops_vec.push(u / total_ms.max(1e-6));

            let line = format!(
                "{{\"commit\":\"{}\",\"round\":{},\"workload\":\"{}\",\"unit\":{},\"writes\":{},\"bytes_crit_per_write\":{:.3},\"bg_bytes\":{},\"perms_per_write\":{:.3},\"commit_ms\":{:.3},\"total_ms\":{:.3}}}\n",
                GIT_COMMIT, round, wk_name, u_idx, w_len, b_crit_pw, snap.bg_consolidated_bytes, p_pw, commit_ms, total_ms
            );
            raw_unit_file.write_all(line.as_bytes()).unwrap();
        }
    }

    #[cfg(feature = "d3")]
    {
        tree.wait_consolidation();
        let tail_snap = tree.cost_metrics.snapshot();
        total_bg_bytes += tail_snap.bg_consolidated_bytes;
    }

    db.flush_memtables().unwrap();
    db.wait_for_compactions();
    let st = db.get_and_reset_storage_layer_stats();
    let wa = st.write_amplification();
    let wa_wal = st.write_amplification_with_wal();
    let b_crit_med = median_f64(&b_crit_vec);
    let b_total_pw = if cfg!(feature = "d3") {
        (total_crit_bytes + total_bg_bytes) as f64 / (total_writes.max(1) as f64)
    } else {
        b_crit_med
    };
    let bg_share = if total_crit_bytes + total_bg_bytes > 0 {
        total_bg_bytes as f64 / ((total_crit_bytes + total_bg_bytes) as f64)
    } else {
        0.0
    };
    HotRunMetrics {
        b_total_pw,
        b_crit_med,
        bg_share,
        p_med: median_f64(&p_vec),
        c_med: median_f64(&c_vec),
        t_med: median_f64(&t_vec),
        kops_med: median_f64(&kops_vec),
        wa,
        wa_wal,
        bytes_written: st.bytes_written,
        flush_write_bytes: st.flush_write_bytes,
        compact_write_bytes: st.compact_write_bytes,
        wal_file_bytes: st.wal_file_bytes,
    }
}

// ============================================================================
// Subcommand: e3-simrate (L3: 16-thread address derivation + trie simulation)
// ============================================================================

pub fn run_e3_simrate(args: &[String]) {
    let mut db_dir = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/hot_k32_10m");
    let mut out_json = PathBuf::from("../results/raw/E3/simrate.json");
    let mut samples_per_run: u64 = 5_000_000;
    let mut runs: usize = 10;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--db-dir" => { db_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--samples" => { samples_per_run = args[i + 1].parse().unwrap(); i += 2; }
            "--runs" => { runs = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for e3-simrate: {}", other),
        }
    }
    if let Some(p) = out_json.parent() {
        fs::create_dir_all(p).unwrap();
    }

    let (_, ver, root_id) = load_hot_checkpoint_meta(&db_dir);
    let db = open_rocksdb(&db_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred);
    tree.root_id = Some(root_id);
    tree.version = ver;

    let (sim, _, _, _) = snapshot_tree_nodes(&tree, &root_id, true, 0);
    let prefix16 = weth_prefix16();
    let factory_addr: [u8; 20] = [0xAA; 20];
    let init_code_hash: [u8; 32] = Keccak256Hasher::hash(b"nhot_e3_holder_init");

    let mut rates = Vec::with_capacity(runs);
    for r in 0..runs {
        let base_salt = (r as u64) * samples_per_run + 1;
        let t0 = Instant::now();
        #[cfg(feature = "parallel-commit")]
        let hits: u64 = (base_salt..base_salt + samples_per_run)
            .into_par_iter()
            .map(|salt| {
                if eval_candidate(&sim, &factory_addr, &init_code_hash, &prefix16, salt, MAX_FANOUT - 1).is_some() {
                    1u64
                } else {
                    0u64
                }
            })
            .sum();
        #[cfg(not(feature = "parallel-commit"))]
        let hits: u64 = (base_salt..base_salt + samples_per_run)
            .map(|salt| if eval_candidate(&sim, &factory_addr, &init_code_hash, &prefix16, salt, MAX_FANOUT - 1).is_some() { 1u64 } else { 0u64 })
            .sum();
        let dt = t0.elapsed().as_secs_f64();
        let rate_m = (samples_per_run as f64) / 1_000_000.0 / dt;
        println!("[E3 simRate run {}/{}] hits={} in {:.3}s -> {:.3} M samples/s", r + 1, runs, hits, dt, rate_m);
        rates.push(rate_m);
    }

    let med = median_f64(&rates);
    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"samples_per_run\": {},\n  \"runs\": {},\n  \"rates_m_per_s\": {:?},\n  \"simRate\": {:.4}\n}}\n",
        GIT_COMMIT, samples_per_run, runs, rates, med
    );
    fs::write(&out_json, json).expect("write simrate.json");
    println!("[E3] median simRate = {:.4} M samples/s", med);
}

// ============================================================================
// Subcommand: e2-profile (L4: 997 Hz pprof CPU profile + csMax)
// ============================================================================

pub fn run_e2_profile(args: &[String]) {
    let mut ckpt_dir = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/hot_k32_10m");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/e2_prof");
    let mut out_json = PathBuf::from("../results/raw/E2/e2_profile.json");
    let mut pb_dir = PathBuf::from("../results/raw/E2");
    let mut warmup: usize = 10;
    let mut commits: usize = 50;
    let mut repeats: usize = 3;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-dir" => { ckpt_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--pb-dir" => { pb_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--warmup" => { warmup = args[i + 1].parse().unwrap(); i += 2; }
            "--commits" => { commits = args[i + 1].parse().unwrap(); i += 2; }
            "--repeats" => { repeats = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for e2-profile: {}", other),
        }
    }
    fs::create_dir_all(&pb_dir).unwrap();
    if let Some(p) = out_json.parent() {
        fs::create_dir_all(p).unwrap();
    }

    let prefix16 = weth_prefix16();
    let mut clone_pcts = Vec::new();
    let mut lru_pcts = Vec::new();
    let mut search_pcts = Vec::new();
    let mut hash_pcts = Vec::new();
    let mut rocksdb_pcts = Vec::new();
    let mut cs_max_uni = 0u64;
    let mut cs_max_mixed = 0u64;
    let mut rep_rows = Vec::new();

    for rep in 0..=repeats {
        clone_rocksdb_checkpoint(&ckpt_dir, &work_dir);
        if rep == 0 {
            drop_os_page_cache();
        }
        let (num_keys, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_dir);
        let db = open_rocksdb(&work_dir, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::All);
        tree.root_id = Some(root_id);
        tree.version = base_ver;
        tree.cost_metrics.enabled.store(true, Ordering::Relaxed);
        tree.cost_metrics.reset();

        let mut prng: u64 = 0xE2E2_0000u64;
        // For rep == 0 (unmeasured OS page-cache / allocator / Rayon pre-warm),
        // touch the full working set so rep 1..=repeats measure steady-state CPU profile
        // instead of cold RocksDB SST faults.
        let total = warmup + commits;
        let mut batches = Vec::with_capacity(total);
        for u_idx in 0..total {
            let tag = ((rep * 17 + u_idx + 1) & 0xfe) as u8 | 1;
            batches.push(gen_uniform_writes(&mut prng, num_keys, ATTACK_WRITES_DEFAULT, &prefix16, tag));
        }

        // Warmup commits (rep == 0 runs the full working set and exits before profiling)
        let prewarm_end = if rep == 0 { total } else { warmup };
        for u_idx in 0..prewarm_end {
            for (k, v) in &batches[u_idx] {
                tree.insert(k, v.to_vec()).unwrap();
            }
            tree.commit(base_ver + u_idx as u64).unwrap();
        }
        if rep == 0 {
            continue;
        }
        tree.cost_metrics.reset();

        // 50 measured commits under 997 Hz pprof
        let pb_path = pb_dir.join(format!("e2_rep{}.pb", rep));
        let breakdown = asb_profile::profile_commit_closure(997, Some(&pb_path), || {
            for u_idx in warmup..total {
                for (k, v) in &batches[u_idx] {
                    tree.insert(k, v.to_vec()).unwrap();
                }
                tree.commit(base_ver + u_idx as u64).unwrap();
            }
        });

        let snap = tree.cost_metrics.snapshot();
        cs_max_uni = cs_max_uni.max(snap.cs_max);

        let denom = breakdown.commit_samples.max(1) as f64;
        let p_clone = 100.0 * breakdown.clone_move_samples as f64 / denom;
        let p_lru = 100.0 * breakdown.lru_samples as f64 / denom;
        let p_search = 100.0 * breakdown.search_samples as f64 / denom;
        let p_hash = 100.0 * breakdown.hash_samples as f64 / denom;
        let p_rocksdb = 100.0 * breakdown.rocksdb_samples as f64 / denom;
        let p_other = 100.0 * breakdown.other_samples as f64 / denom;

        println!(
            "[E2 rep {}] total={}, commit={}, clone={:.2}%, lru={:.2}%, search={:.2}%, hash={:.2}%, rocksdb={:.2}%, other={:.2}%, cs_max_uni={}",
            rep, breakdown.total_samples, breakdown.commit_samples, p_clone, p_lru, p_search, p_hash, p_rocksdb, p_other, snap.cs_max
        );
        clone_pcts.push(p_clone);
        lru_pcts.push(p_lru);
        search_pcts.push(p_search);
        hash_pcts.push(p_hash);
        rocksdb_pcts.push(p_rocksdb);
        rep_rows.push(format!(
            "{{\"rep\":{},\"total_samples\":{},\"commit_samples\":{},\"clone_move_pct\":{:.2},\"lru_pct\":{:.2},\"search_pct\":{:.2},\"hash_pct\":{:.2},\"rocksdb_pct\":{:.2},\"other_pct\":{:.2}}}",
            rep, breakdown.total_samples, breakdown.commit_samples, p_clone, p_lru, p_search, p_hash, p_rocksdb, p_other
        ));

        if rep == repeats {
            // Also check mixed fresh-key insertions to exercise leaf push-down, pull-up, and splits
            tree.cost_metrics.reset();
            for j in 0..5_000u64 {
                let k = synthetic_holder_key(&prefix16, 90_000_000 + j);
                tree.insert(&k, vec![0x55u8; 32]).unwrap();
            }
            tree.commit(base_ver + total as u64 + 1).unwrap();
            cs_max_mixed = tree.cost_metrics.snapshot().cs_max;
        }
    }
    let _ = fs::remove_dir_all(&work_dir);

    let spread = |v: &[f64]| -> f64 {
        let mn = v.iter().cloned().fold(f64::INFINITY, f64::min);
        let mx = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        mx - mn
    };
    let max_spread = spread(&clone_pcts)
        .max(spread(&lru_pcts))
        .max(spread(&search_pcts))
        .max(spread(&hash_pcts))
        .max(spread(&rocksdb_pcts));
    let cs_max = cs_max_uni.max(cs_max_mixed);

    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"csMax\": {},\n  \"csMax_uniform\": {},\n  \"csMax_mixed_inserts\": {},\n  \"clone_move_pct_median\": {:.2},\n  \"lru_pct_median\": {:.2},\n  \"search_pct_median\": {:.2},\n  \"hash_pct_median\": {:.2},\n  \"rocksdb_pct_median\": {:.2},\n  \"max_repeat_spread_pp\": {:.2},\n  \"repeats\": [{}]\n}}\n",
        GIT_COMMIT,
        cs_max,
        cs_max_uni,
        cs_max_mixed,
        median_f64(&clone_pcts),
        median_f64(&lru_pcts),
        median_f64(&search_pcts),
        median_f64(&hash_pcts),
        median_f64(&rocksdb_pcts),
        max_spread,
        rep_rows.join(", ")
    );
    fs::write(&out_json, json).expect("write e2_profile.json");
}

// ============================================================================
// Subcommand: verify-equiv (I0.7: 500-epoch bit-for-bit MHOT vs N-HOT check)
// ============================================================================

pub fn run_verify_equiv(args: &[String]) {
    let mut ckpt_dir = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/hot_k32_1m");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/equiv_work");
    let mut ref_file = PathBuf::from("/home/unean/kiet_nhot_work/tmp/mhot_500_roots.bin");
    let mut out_json = PathBuf::from("../results/raw/E5/equiv_500.json");
    let mut mode = String::from("dump");
    let mut epochs: usize = 500;
    let mut cache_mb: usize = 512;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-dir" => { ckpt_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--ref-file" => { ref_file = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--mode" => { mode = args[i + 1].clone(); i += 2; }
            "--epochs" => { epochs = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for verify-equiv: {}", other),
        }
    }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }
    if let Some(p) = ref_file.parent() { fs::create_dir_all(p).unwrap(); }

    clone_rocksdb_checkpoint(&ckpt_dir, &work_dir);
    let (num_keys, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_dir);
    let prefix16 = weth_prefix16();
    let db = open_rocksdb(&work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
        .with_commit_cache_policy(CommitCachePolicy::All);
    tree.root_id = Some(root_id);
    tree.version = base_ver;
    tree.cost_metrics.enabled.store(true, Ordering::Relaxed);

    let mut prng: u64 = 0x500E_901Fu64;
    let mut collected: Vec<([u8; 40], Vec<u8>)> = Vec::with_capacity(epochs);

    for ep in 0..epochs {
        let tag = ((ep + 1) & 0xfe) as u8 | 1;
        // 150 modifications + 50 fresh keys per epoch -> exercises updates, normal inserts, pushdowns, splits, and D3 chains > L
        for j in 0..150usize {
            let kid = xorshift64(&mut prng) % num_keys;
            let key = synthetic_holder_key(&prefix16, kid);
            let mut val = [tag; 32];
            val[0] = (j & 0xff) as u8 | 1;
            tree.insert(&key, val.to_vec()).unwrap();
        }
        for j in 0..50usize {
            let kid = num_keys + (ep as u64) * 50 + j as u64;
            let key = synthetic_holder_key(&prefix16, kid);
            tree.insert(&key, vec![tag; 32]).unwrap();
        }
        tree.commit(base_ver + ep as u64).unwrap();
        let rid = tree.root_id.expect("root_id");
        let probe_key = synthetic_holder_key(&prefix16, (ep as u64 * 13) % num_keys);
        let proof = tree.prove(&probe_key).expect("prove ok").expect("proof exists");
        let proof_bytes = bincode::serialize(&proof).unwrap();
        collected.push((*rid.raw_bytes(), proof_bytes));
    }

    #[cfg(feature = "d3")]
    tree.wait_consolidation();

    // Verify all written fresh keys reconstruct identically via get()
    for check_ep in (0..epochs).step_by(25) {
        let k = synthetic_holder_key(&prefix16, num_keys + (check_ep as u64) * 50);
        assert!(tree.lookup(&k).unwrap().is_some(), "missing key from ep {}", check_ep);
    }

    let snap = tree.cost_metrics.snapshot();
    let _ = fs::remove_dir_all(&work_dir);

    if mode == "dump" {
        let mut w = BufWriter::new(File::create(&ref_file).unwrap());
        w.write_all(&(collected.len() as u64).to_le_bytes()).unwrap();
        for (rbytes, pbytes) in &collected {
            w.write_all(rbytes).unwrap();
            w.write_all(&(pbytes.len() as u32).to_le_bytes()).unwrap();
            w.write_all(pbytes).unwrap();
        }
        w.flush().unwrap();
        println!("[Equiv] Dumped {} MHOT roots + proofs -> {:?}", collected.len(), ref_file);
    } else {
        let mut r = BufReader::new(File::open(&ref_file).expect("open mhot ref file"));
        let mut u8b = [0u8; 8];
        let mut u4b = [0u8; 4];
        r.read_exact(&mut u8b).unwrap();
        let n = u64::from_le_bytes(u8b) as usize;
        assert_eq!(n, epochs);
        let mut root_matches = 0usize;
        let mut proof_matches = 0usize;
        for ep in 0..epochs {
            let mut ref_root = [0u8; 40];
            r.read_exact(&mut ref_root).unwrap();
            r.read_exact(&mut u4b).unwrap();
            let plen = u32::from_le_bytes(u4b) as usize;
            let mut ref_proof = vec![0u8; plen];
            r.read_exact(&mut ref_proof).unwrap();
            if collected[ep].0 == ref_root {
                root_matches += 1;
            } else {
                panic!("ROOT MISMATCH at epoch {}!", ep);
            }
            if collected[ep].1 == ref_proof {
                proof_matches += 1;
            } else {
                panic!("PROOF MISMATCH at epoch {}!", ep);
            }
        }
        let json = format!(
            "{{\n  \"commit\": \"{}\",\n  \"rootMatchEpochs\": {},\n  \"proofMatchEpochs\": {},\n  \"totalEpochs\": {},\n  \"csMax\": {}\n}}\n",
            GIT_COMMIT, root_matches, proof_matches, epochs, snap.cs_max
        );
        fs::write(&out_json, json).unwrap();
        println!("[Equiv] PASS: {}/{} roots bit-for-bit identical, {}/{} proofs identical!", root_matches, epochs, proof_matches, epochs);
    }
}

// ============================================================================
// Subcommand: run-hot-only (E4 MHOT trace, E5 N-HOT, Table 5 Ablation)
// ============================================================================

pub fn run_hot_only(args: &[String]) {
    let mut scheme_name = String::from("nhot");
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut hot_uni_dir: Option<PathBuf> = None;
    let mut hot_atk_dir: Option<PathBuf> = None;
    let mut hot_trace_dir: Option<PathBuf> = None;
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut trace_bin: Option<PathBuf> = None;
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/hot_suite");
    let mut out_dir = PathBuf::from("../results/raw/E5");
    let mut workloads = vec![String::from("uniform"), String::from("attack")];
    let mut rounds: usize = 10;
    let mut round_only: Option<usize> = None;
    let mut append = false;
    let mut warmup_units: usize = 1;
    let mut warm = false;
    let mut units: usize = 20;
    let mut cache_mb: usize = 2048;
    let mut chain_l: u16 = 8;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scheme-name" => { scheme_name = args[i + 1].clone(); i += 2; }
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--hot-uni-dir" => { hot_uni_dir = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--hot-atk-dir" => { hot_atk_dir = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--hot-trace-dir" => { hot_trace_dir = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--attack-bin" => { attack_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--trace-bin" => { trace_bin = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-dir" => { out_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--workloads" => { workloads = args[i + 1].split(',').map(|s| s.to_string()).collect(); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().unwrap(); i += 2; }
            "--round-only" => { round_only = Some(args[i + 1].parse().unwrap()); i += 2; }
            "--append" => { append = true; i += 1; }
            "--warmup-units" => { warmup_units = args[i + 1].parse().unwrap(); i += 2; }
            "--warm" => { warm = true; i += 1; }
            "--units" => { units = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            "--chain-l" => { chain_l = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-hot-only: {}", other),
        }
    }
    fs::create_dir_all(&out_dir).unwrap();

    let atk_keys = load_attack_slots(&attack_bin);
    let trace_batches = trace_bin.as_ref().map(|p| load_trace_batches(p));
    let mut raw_u = open_out_file(&out_dir.join(format!("{}_units.jsonl", scheme_name)), append);
    let mut round_f = open_out_file(&out_dir.join(format!("{}_rounds.jsonl", scheme_name)), append);

    let r_start = round_only.unwrap_or(1);
    let r_end = round_only.unwrap_or(rounds);
    for round in r_start..=r_end {
        let mut order = workloads.clone();
        let mut rng = 0x5EED_CAFE_0000u64 ^ (round as u64);
        for idx in (1..order.len()).rev() {
            let j = (xorshift64(&mut rng) as usize) % (idx + 1);
            order.swap(idx, j);
        }
        println!("[{} Round {}/{}] Order: {:?}", scheme_name, round, rounds, order);
        for wk in order {
            let ckpt_dir = match wk.as_str() {
                "uniform" => hot_uni_dir.clone().unwrap_or_else(|| ckpt_root.join("hot_k32_10m")),
                "attack" => hot_atk_dir.clone().unwrap_or_else(|| ckpt_root.join("hot_k32_10m_atk")),
                "trace" => hot_trace_dir.clone().unwrap_or_else(|| ckpt_root.join("hot_k32_trace")),
                other => panic!("Bad workload {}", other),
            };
            let m = run_hot_configured(
                &ckpt_dir,
                &work_dir,
                &atk_keys,
                trace_batches.as_deref(),
                &wk,
                round,
                warmup_units,
                units,
                ATTACK_WRITES_DEFAULT,
                cache_mb,
                chain_l,
                !warm,
                &mut raw_u,
            );
            let line = format!(
                "{{\"commit\":\"{}\",\"round\":{},\"scheme\":\"{}\",\"workload\":\"{}\",\"units\":{},\"bytes_per_write\":{:.3},\"bytes_crit_per_write\":{:.3},\"bg_share\":{:.4},\"perms_per_write\":{:.3},\"commit_ms\":{:.3},\"total_ms\":{:.3},\"wa\":{:.4},\"wa_with_wal\":{:.4},\"bytes_written\":{},\"flush_write_bytes\":{},\"compact_write_bytes\":{},\"wal_file_bytes\":{}}}\n",
                GIT_COMMIT, round, scheme_name, wk, units, m.b_total_pw, m.b_crit_med, m.bg_share, m.p_med, m.c_med, m.t_med, m.wa, m.wa_wal, m.bytes_written, m.flush_write_bytes, m.compact_write_bytes, m.wal_file_bytes
            );
            round_f.write_all(line.as_bytes()).unwrap();
            println!("  -> r={:2} {} {}: b={:.1} (crit={:.1}, bg={:.3}) B/w, h={:.2} perms/w, c={:.2} ms, wa={:.3} (wal={:.3})",
                round, scheme_name, wk, m.b_total_pw, m.b_crit_med, m.bg_share, m.p_med, m.c_med, m.wa, m.wa_wal);
        }
        raw_u.flush().unwrap();
        round_f.flush().unwrap();
    }
    let _ = fs::remove_dir_all(&work_dir);
}

// ============================================================================
// Subcommand: run-mpt-trace (MPT on 60M-gas E6 trace units)
// ============================================================================

pub fn run_mpt_trace(args: &[String]) {
    let mut ckpt_dir = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/mpt_trace");
    let mut trace_bin = PathBuf::from("/home/unean/kiet_nhot_work/trace_e6/units_60m.bin");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/mpt_trace_run");
    let mut out_jsonl = PathBuf::from("../results/raw/E4/mpt_trace_rounds.jsonl");
    let mut rounds: usize = 10;
    let mut round_only: Option<usize> = None;
    let mut append = false;
    let mut warmup_units: usize = 1;
    let mut warm = false;
    let mut units: usize = 20;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-dir" => { ckpt_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--trace-bin" => { trace_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-jsonl" => { out_jsonl = PathBuf::from(&args[i + 1]); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().unwrap(); i += 2; }
            "--round-only" => { round_only = Some(args[i + 1].parse().unwrap()); i += 2; }
            "--append" => { append = true; i += 1; }
            "--warmup-units" => { warmup_units = args[i + 1].parse().unwrap(); i += 2; }
            "--warm" => { warm = true; i += 1; }
            "--units" => { units = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-mpt-trace: {}", other),
        }
    }
    if let Some(p) = out_jsonl.parent() { fs::create_dir_all(p).unwrap(); }
    let trace_batches = load_trace_batches(&trace_bin);
    let mut out_f = open_out_file(&out_jsonl, append);

    let r_start = round_only.unwrap_or(1);
    let r_end = round_only.unwrap_or(rounds);
    for round in r_start..=r_end {
        clone_rocksdb_checkpoint(&ckpt_dir, &work_dir);
        if !warm {
            drop_os_page_cache();
        }
        let (_num_keys, base_ver, mut root) = load_mpt_checkpoint_meta(&ckpt_dir);
        let db = open_rocksdb(&work_dir, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut jdb = parity_journaldb::new(kv, Algorithm::OverlayRecent, 0);

        let total_units = warmup_units + units;
        let mut b_vec = Vec::with_capacity(units);
        let mut p_vec = Vec::with_capacity(units);
        let mut c_vec = Vec::with_capacity(units);

        for u_idx in 0..total_units {
            let is_warmup = u_idx < warmup_units;
            if u_idx == warmup_units {
                db.flush_memtables().unwrap();
                db.wait_for_compactions();
                db.reset_storage_layer_stats();
            }
            let writes = &trace_batches[(round * total_units + u_idx) % trace_batches.len()];
            reset_mpt_metrics();
            set_mpt_metrics_enabled(!is_warmup);

            let t0 = Instant::now();
            {
                let hash_db = jdb.as_hash_db_mut();
                let mut trie = TrieDBMut::from_existing(hash_db, &mut root).expect("TrieDBMut");
                for (k, v) in writes {
                    trie.insert(k, v).expect("mpt insert");
                }
            }
            set_mpt_metrics_enabled(false);
            let epoch = base_ver as usize + u_idx;
            let mut batch = DBTransaction::new();
            jdb.journal_under(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
            jdb.mark_canonical(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
            jdb.backing().write(batch).unwrap();
            jdb.flush();
            let commit_ms = t0.elapsed().as_secs_f64() * 1000.0;

            if !is_warmup {
                let (bytes, perms) = snapshot_mpt_metrics();
                let u = writes.len().max(1) as f64;
                b_vec.push(bytes as f64 / u);
                p_vec.push(perms as f64 / u);
                c_vec.push(commit_ms);
            }
        }
        db.flush_memtables().unwrap();
        db.wait_for_compactions();
        let st = db.get_and_reset_storage_layer_stats();
        let wa = st.write_amplification();
        let wa_wal = st.write_amplification_with_wal();
        let line = format!(
            "{{\"commit\":\"{}\",\"round\":{},\"scheme\":\"mpt\",\"workload\":\"trace\",\"units\":{},\"bytes_per_write\":{:.3},\"perms_per_write\":{:.3},\"commit_ms\":{:.3},\"total_ms\":{:.3},\"wa\":{:.4},\"wa_with_wal\":{:.4},\"bytes_written\":{},\"flush_write_bytes\":{},\"compact_write_bytes\":{},\"wal_file_bytes\":{}}}\n",
            GIT_COMMIT, round, units, median_f64(&b_vec), median_f64(&p_vec), median_f64(&c_vec), median_f64(&c_vec), wa, wa_wal, st.bytes_written, st.flush_write_bytes, st.compact_write_bytes, st.wal_file_bytes
        );
        out_f.write_all(line.as_bytes()).unwrap();
        out_f.flush().unwrap();
        println!("[MPT trace r={}] b={:.1}, h={:.2}, c={:.2}ms, wa={:.3} (wal={:.3})",
            round, median_f64(&b_vec), median_f64(&p_vec), median_f64(&c_vec), wa, wa_wal);
    }
    let _ = fs::remove_dir_all(&work_dir);
}

// ============================================================================
// Subcommand: run-throughput (Table 4: 1M, 10M, Trace K ops/s)
// ============================================================================

pub fn run_throughput(args: &[String]) {
    let mut scheme_name = String::from("nhot"); // mpt | mhot | d1 | nhot
    let mut mode = String::from("warm"); // warm | cold
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut trace_bin: Option<PathBuf> = None;
    let mut scales_opt: Option<Vec<String>> = None;
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/tp_run");
    let mut out_json = PathBuf::from("../results/raw/E5/throughput_nhot.json");
    let mut out_jsonl_opt: Option<PathBuf> = None;
    let mut rounds: usize = 10;
    let mut round_only: Option<usize> = None;
    let mut append = false;
    let mut warmup_units_opt: Option<usize> = None;
    let mut units: usize = 20;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scheme-name" => { scheme_name = args[i + 1].clone(); i += 2; }
            "--mode" => { mode = args[i + 1].clone(); i += 2; }
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--trace-bin" => { trace_bin = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--scales" => { scales_opt = Some(args[i + 1].split(',').map(|s| s.to_string()).collect()); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-jsonl" => { out_jsonl_opt = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().unwrap(); i += 2; }
            "--round-only" => { round_only = Some(args[i + 1].parse().unwrap()); i += 2; }
            "--append" => { append = true; i += 1; }
            "--warmup-units" => { warmup_units_opt = Some(args[i + 1].parse().unwrap()); i += 2; }
            "--units" => { units = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-throughput: {}", other),
        }
    }
    let is_warm = match mode.as_str() {
        "warm" => true,
        "cold" => false,
        other => panic!("Unknown --mode {} (expected warm|cold)", other),
    };
    let warmup_units = warmup_units_opt.unwrap_or(if is_warm { 20 } else { 1 });
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }
    let out_jsonl = out_jsonl_opt.unwrap_or_else(|| out_json.with_extension("rounds.jsonl"));
    if let Some(p) = out_jsonl.parent() { fs::create_dir_all(p).unwrap(); }
    let mut round_jsonl_f = open_out_file(&out_jsonl, append);

    let trace_batches = trace_bin.as_ref().map(|p| load_trace_batches(p));
    let mut dummy = BufWriter::new(File::create(work_dir.with_extension("tp_units.tmp")).unwrap());

    let scale_names: Vec<String> = scales_opt.unwrap_or_else(|| {
        let mut s = vec![String::from("1m"), String::from("10m")];
        if trace_batches.is_some() {
            s.push(String::from("trace"));
        }
        s
    });
    let scales: Vec<(String, PathBuf, &str)> = scale_names
        .into_iter()
        .map(|label| match label.as_str() {
            "1m" => {
                let ck = if scheme_name == "mpt" { ckpt_root.join("mpt_1m") } else { ckpt_root.join("hot_k32_1m") };
                (label, ck, "uniform")
            }
            "10m" => {
                let ck = if scheme_name == "mpt" { ckpt_root.join("mpt_10m") } else { ckpt_root.join("hot_k32_10m") };
                (label, ck, "uniform")
            }
            "trace" => {
                assert!(trace_batches.is_some(), "trace scale requested without --trace-bin");
                let ck = if scheme_name == "mpt" { ckpt_root.join("mpt_trace") } else { ckpt_root.join("hot_k32_trace") };
                (label, ck, "trace")
            }
            other => panic!("Unknown throughput scale: {}", other),
        })
        .collect();

    let r_start = round_only.unwrap_or(1);
    let r_end = round_only.unwrap_or(rounds);
    let mut entries = Vec::new();
    for (label, ckpt_dir, wk) in scales {
        let mut kops_rounds = Vec::with_capacity(rounds);
        for r in r_start..=r_end {
            let kops = if scheme_name == "mpt" {
                clone_rocksdb_checkpoint(&ckpt_dir, &work_dir);
                if !is_warm {
                    drop_os_page_cache();
                }
                let (num_keys, base_ver, mut root) = load_mpt_checkpoint_meta(&ckpt_dir);
                let db = open_rocksdb(&work_dir, cache_mb);
                let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
                let mut jdb = parity_journaldb::new(kv, Algorithm::OverlayRecent, 0);
                let prefix16 = weth_prefix16();
                let mut prng = 0x7777_0000u64 ^ (r as u64);
                let mut t_vec = Vec::with_capacity(units);
                let total_u = warmup_units + units;
                for u_idx in 0..total_u {
                    let writes = if wk == "trace" {
                        let tb = trace_batches.as_ref().unwrap();
                        tb[(r * total_u + u_idx) % tb.len()].clone()
                    } else {
                        gen_uniform_writes(&mut prng, num_keys, ATTACK_WRITES_DEFAULT, &prefix16, (u_idx as u8) | 1)
                    };
                    let n_w = writes.len();
                    let t0 = Instant::now();
                    {
                        let hash_db = jdb.as_hash_db_mut();
                        let mut trie = TrieDBMut::from_existing(hash_db, &mut root).unwrap();
                        for (k, v) in &writes {
                            trie.insert(k, v).unwrap();
                        }
                    }
                    let epoch = base_ver as usize + u_idx;
                    let mut batch = DBTransaction::new();
                    jdb.journal_under(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
                    jdb.mark_canonical(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
                    jdb.backing().write(batch).unwrap();
                    jdb.flush();
                    let secs = t0.elapsed().as_secs_f64();
                    if u_idx >= warmup_units {
                        t_vec.push((n_w as f64) / 1000.0 / secs);
                    }
                }
                median_f64(&t_vec)
            } else {
                let m = run_hot_configured(
                    &ckpt_dir,
                    &work_dir,
                    &[],
                    trace_batches.as_deref(),
                    wk,
                    r,
                    warmup_units,
                    units,
                    ATTACK_WRITES_DEFAULT,
                    cache_mb,
                    8,
                    !is_warm,
                    &mut dummy,
                );
                m.kops_med
            };
            kops_rounds.push(kops);
            let rline = format!(
                "{{\"commit\":\"{}\",\"round\":{},\"scheme\":\"{}\",\"mode\":\"{}\",\"scale\":\"{}\",\"warmup_units\":{},\"units\":{},\"kops\":{:.3}}}\n",
                GIT_COMMIT, r, scheme_name, mode, label, warmup_units, units, kops
            );
            round_jsonl_f.write_all(rline.as_bytes()).unwrap();
            round_jsonl_f.flush().unwrap();
            println!("[TP {} {} {} r={}] {:.2} K ops/s", scheme_name, mode, label, r, kops);
        }
        entries.push(format!("\"{}\": {{\"runs_kops\": {:?}, \"median_kops\": {:.3}}}", label, kops_rounds, median_f64(&kops_rounds)));
    }
    let _ = fs::remove_dir_all(&work_dir);
    let _ = fs::remove_file(work_dir.with_extension("tp_units.tmp"));
    if round_only.is_none() {
        let json = format!(
            "{{\n  \"commit\": \"{}\",\n  \"mode\": \"{}\",\n  \"warmup_units\": {},\n  \"scheme\": \"{}\",\n  {}\n}}\n",
            GIT_COMMIT, mode, warmup_units, scheme_name, entries.join(",\n  ")
        );
        fs::write(&out_json, json).unwrap();
    }
}

// ============================================================================
// Subcommand: run-storm (D6: prime L-1 blocks, then trigger storm block, 10 rounds)
// ============================================================================

pub fn run_storm(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/storm_work");
    let mut out_json = PathBuf::from("../results/raw/E5/storm.json");
    let mut rounds: usize = 10;
    let mut chain_l: u16 = 8;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--attack-bin" => { attack_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().unwrap(); i += 2; }
            "--chain-l" => { chain_l = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-storm: {}", other),
        }
    }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }
    let atk_keys = load_attack_slots(&attack_bin);

    let mut storm_commit_runs = Vec::with_capacity(rounds);
    let mut storm_inline_runs = Vec::with_capacity(rounds);
    let mut storm_chain_max_runs = Vec::with_capacity(rounds);
    let mut storm_read_p99_runs = Vec::with_capacity(rounds);
    let mut cons_rate_s_runs = Vec::with_capacity(rounds);
    let mut cons_rate_blk_runs = Vec::with_capacity(rounds);
    let mut bg_share_runs = Vec::with_capacity(rounds);

    for r in 1..=rounds {
        // Deferred background consolidator
        let (storm_commit_ms, storm_chain_max, storm_read_p99_us, cons_rate_per_s, bg_share) = {
            clone_rocksdb_checkpoint(&ckpt_root.join("hot_k32_10m_atk"), &work_dir);
            drop_os_page_cache();
            let (_n, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_root.join("hot_k32_10m_atk"));
            let db = open_rocksdb(&work_dir, cache_mb);
            let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
            let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
                .with_commit_cache_policy(CommitCachePolicy::All);
            #[cfg(feature = "d3")]
            {
                tree = tree.with_chain_limit(chain_l).with_inline_consolidate(false);
            }
            tree.root_id = Some(root_id);
            tree.version = base_ver;
            tree.cost_metrics.enabled.store(false, Ordering::Relaxed);

            for b in 0..(chain_l as usize - 1) {
                let tag = (((r * 13 + b + 11) & 0xfe) as u8) | 1;
                for (j, k) in atk_keys.iter().enumerate() {
                    let mut v = [tag; 32];
                    v[0] = ((j + r) & 0xff) as u8 | 1;
                    tree.insert(k, v.to_vec()).unwrap();
                }
                tree.commit(base_ver + b as u64).unwrap();
            }
            #[cfg(feature = "d3")]
            tree.wait_consolidation();

            tree.cost_metrics.reset();
            tree.cost_metrics.enabled.store(true, Ordering::Relaxed);

            let tag_l = (((r * 17 + 0x77) & 0xfe) as u8) | 1;
            for (j, k) in atk_keys.iter().enumerate() {
                let mut v = [tag_l; 32];
                v[0] = ((j + r) & 0xff) as u8 | 1;
                tree.insert(k, v.to_vec()).unwrap();
            }
            let tc = Instant::now();
            tree.commit(base_ver + (chain_l as u64 - 1)).unwrap();
            let commit_ms = tc.elapsed().as_secs_f64() * 1000.0;

            let t_drain = Instant::now();
            tree.node_cache.borrow_mut().clear();
            let mut read_lats = Vec::with_capacity(500);
            for k in atk_keys.iter().take(500) {
                let tr = Instant::now();
                let _ = tree.lookup(k).unwrap();
                read_lats.push(tr.elapsed().as_secs_f64() * 1_000_000.0);
            }
            #[cfg(feature = "d3")]
            tree.wait_consolidation();
            let drain_s = t_drain.elapsed().as_secs_f64().max(1e-6);

            read_lats.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let p99 = percentile_sorted(&read_lats, 0.99);
            let snap = tree.cost_metrics.snapshot();
            let cons_rate = (snap.consolidated_nodes as f64) / drain_s;
            let crit_b = snap.payload_bytes as f64;
            let bg_b = snap.bg_consolidated_bytes as f64;
            let bgs = if crit_b + bg_b > 0.0 { bg_b / (crit_b + bg_b) } else { 0.0 };
            println!(
                "[Storm deferred r={}] commit={:.2}ms, consolidated={} in {:.3}s ({:.0} nodes/s), chain_max={}, read_p99={:.1}us, bgShare={:.4}",
                r, commit_ms, snap.consolidated_nodes, drain_s, cons_rate, snap.max_chain_seen, p99, bgs
            );
            (commit_ms, snap.max_chain_seen.max(chain_l as u64) as f64, p99, cons_rate, bgs)
        };

        // Inline consolidation variant
        let storm_inline_ms = {
            clone_rocksdb_checkpoint(&ckpt_root.join("hot_k32_10m_atk"), &work_dir);
            drop_os_page_cache();
            let (_n, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_root.join("hot_k32_10m_atk"));
            let db = open_rocksdb(&work_dir, cache_mb);
            let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
            let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
                .with_commit_cache_policy(CommitCachePolicy::All);
            #[cfg(feature = "d3")]
            {
                tree = tree.with_chain_limit(chain_l).with_inline_consolidate(true);
            }
            tree.root_id = Some(root_id);
            tree.version = base_ver;
            tree.cost_metrics.enabled.store(false, Ordering::Relaxed);

            for b in 0..(chain_l as usize - 1) {
                let tag = (((r * 13 + b + 11) & 0xfe) as u8) | 1;
                for (j, k) in atk_keys.iter().enumerate() {
                    let mut v = [tag; 32];
                    v[0] = ((j + r) & 0xff) as u8 | 1;
                    tree.insert(k, v.to_vec()).unwrap();
                }
                tree.commit(base_ver + b as u64).unwrap();
            }
            let tag_l = (((r * 17 + 0x77) & 0xfe) as u8) | 1;
            for (j, k) in atk_keys.iter().enumerate() {
                let mut v = [tag_l; 32];
                v[0] = ((j + r) & 0xff) as u8 | 1;
                tree.insert(k, v.to_vec()).unwrap();
            }
            let tc = Instant::now();
            tree.commit(base_ver + (chain_l as u64 - 1)).unwrap();
            let inline_ms = tc.elapsed().as_secs_f64() * 1000.0;
            println!("[Storm inline r={}] commit={:.2}ms", r, inline_ms);
            inline_ms
        };

        storm_commit_runs.push(storm_commit_ms);
        storm_inline_runs.push(storm_inline_ms);
        storm_chain_max_runs.push(storm_chain_max);
        storm_read_p99_runs.push(storm_read_p99_us);
        cons_rate_s_runs.push(cons_rate_per_s);
        cons_rate_blk_runs.push(cons_rate_per_s * 12.0);
        bg_share_runs.push(bg_share);
    }
    let _ = fs::remove_dir_all(&work_dir);

    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"rounds\": {},\n  \"stormCommitN\": {:.3},\n  \"stormCommitN_runs\": {:?},\n  \"stormInline\": {:.3},\n  \"stormInline_runs\": {:?},\n  \"stormChainMax\": {:.0},\n  \"stormChainMax_runs\": {:?},\n  \"stormReadP99\": {:.2},\n  \"stormReadP99_runs\": {:?},\n  \"consRate_nodes_per_s\": {:.1},\n  \"consRate_nodes_per_s_runs\": {:?},\n  \"consRate\": {:.1},\n  \"consRate_runs\": {:?},\n  \"bgShare\": {:.4},\n  \"bgShare_runs\": {:?}\n}}\n",
        GIT_COMMIT,
        rounds,
        median_f64(&storm_commit_runs), storm_commit_runs,
        median_f64(&storm_inline_runs), storm_inline_runs,
        median_f64(&storm_chain_max_runs), storm_chain_max_runs,
        median_f64(&storm_read_p99_runs), storm_read_p99_runs,
        median_f64(&cons_rate_s_runs), cons_rate_s_runs,
        median_f64(&cons_rate_blk_runs), cons_rate_blk_runs,
        median_f64(&bg_share_runs), bg_share_runs,
    );
    fs::write(&out_json, json).unwrap();
}

// ============================================================================
// Subcommands: build-trace-ckpts, run-stillfull, run-fig5, run-e7-l, run-e7-misc
// ============================================================================

pub fn run_build_trace_ckpts(args: &[String]) {
    let mut trace_bin = PathBuf::from("/home/unean/kiet_nhot_work/trace_e6/units_60m.bin");
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--trace-bin" => { trace_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag: {}", other),
        }
    }

    let units = load_trace_batches(&trace_bin);
    let mut uniq_keys: HashSet<[u8; 32]> = HashSet::new();
    for u in &units {
        for (k, _) in u {
            uniq_keys.insert(*k);
        }
    }
    let mut all_keys: Vec<[u8; 32]> = uniq_keys.into_iter().collect();
    all_keys.sort_unstable();
    println!("[TraceCkpt] {} units, {} unique trace keys", units.len(), all_keys.len());

    // HOT trace checkpoint
    let hot_dir = ckpt_root.join("hot_k32_trace");
    if hot_dir.exists() { fs::remove_dir_all(&hot_dir).unwrap(); }
    {
        let db = open_rocksdb(&hot_dir, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::NodesOnly);
        for (idx, chunk) in all_keys.chunks(100_000).enumerate() {
            let base_id = (idx as u64) * 100_000;
            for (j, k) in chunk.iter().enumerate() {
                let mut val = [0x11u8; 32];
                val[24..32].copy_from_slice(&(base_id + (j as u64) + 1000).to_be_bytes());
                tree.insert(k, val.to_vec()).unwrap();
            }
            tree.commit(idx as u64).unwrap();
        }
        db.flush_memtables().unwrap();
        db.compact_all().unwrap();
        write_hot_checkpoint_meta(&hot_dir, all_keys.len() as u64, tree.version, &tree.root_id.unwrap());
        println!("[TraceCkpt] HOT built ({} keys, height={})", all_keys.len(), tree.root_id.unwrap().height());
    }

    // MPT trace checkpoint
    let mpt_dir = ckpt_root.join("mpt_trace");
    if mpt_dir.exists() { fs::remove_dir_all(&mpt_dir).unwrap(); }
    {
        let db = open_rocksdb(&mpt_dir, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        set_mpt_metrics_enabled(false);
        let mut jdb = parity_journaldb::new(kv, Algorithm::OverlayRecent, 0);
        let mut root = RlpNodeCodec::<DBHasher>::hashed_null_node();
        let mut epoch = 0usize;
        for chunk in all_keys.chunks(100_000) {
            let base_id = (epoch as u64) * 100_000;
            {
                let hash_db = jdb.as_hash_db_mut();
                let mut trie = TrieDBMut::from_existing(hash_db, &mut root).unwrap();
                for (j, k) in chunk.iter().enumerate() {
                    let mut val = [0x11u8; 32];
                    val[24..32].copy_from_slice(&(base_id + (j as u64) + 1000).to_be_bytes());
                    trie.insert(k, &val).unwrap();
                }
            }
            let mut batch = DBTransaction::new();
            jdb.journal_under(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
            jdb.mark_canonical(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
            jdb.backing().write(batch).unwrap();
            jdb.flush();
            epoch += 1;
        }
        let mut root_batch = DBTransaction::new();
        root_batch.ops.push(DBOp::Insert {
            col: 0,
            key: DBKey::from_slice(&[0u8; 256]),
            value: root.as_bytes().to_vec(),
        });
        jdb.backing().write(root_batch).unwrap();
        jdb.flush();
        db.flush_memtables().unwrap();
        db.compact_all().unwrap();
        write_mpt_checkpoint_meta(&mpt_dir, all_keys.len() as u64, epoch as u64, root);
        println!("[TraceCkpt] MPT built ({} keys)", all_keys.len());
    }
}

// ============================================================================
// Subcommand: run-stillfull (K4.9: 100 trace blocks interleaved with attack)
// ============================================================================

pub fn run_stillfull(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut trace_blocks_bin = PathBuf::from("/home/unean/kiet_nhot_work/trace_e6/blocks_300.bin");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/stillfull_work");
    let mut out_json = PathBuf::from("../results/raw/E4/stillfull.json");
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--attack-bin" => { attack_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--blocks-bin" => { trace_blocks_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-stillfull: {}", other),
        }
    }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }

    let atk_keys = load_attack_slots(&attack_bin);
    let blocks = load_trace_batches(&trace_blocks_bin);
    clone_rocksdb_checkpoint(&ckpt_root.join("hot_k32_10m_atk"), &work_dir);
    let (_n, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_root.join("hot_k32_10m_atk"));
    let db = open_rocksdb(&work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
        .with_commit_cache_policy(CommitCachePolicy::All);
    tree.root_id = Some(root_id);
    tree.version = base_ver;
    tree.cost_metrics.enabled.store(false, Ordering::Relaxed);

    // Pre-insert trace keys if not yet present before the 100-block replay (per 7_eval.tex setup)
    for (idx, blk) in blocks.iter().take(100).enumerate() {
        for (k, v) in blk {
            tree.insert(k, v.to_vec()).unwrap();
        }
        if idx % 10 == 0 {
            for (j, k) in atk_keys.iter().enumerate() {
                let mut v = [0x42u8; 32];
                v[0] = ((j + idx) & 0xff) as u8 | 1;
                tree.insert(k, v.to_vec()).unwrap();
            }
        }
        tree.commit(base_ver + idx as u64).unwrap();
    }

    let still_count = atk_keys
        .iter()
        .filter(|k| leaf_parent_len(&tree, k) == Some(MAX_FANOUT))
        .count();
    let still_full = (still_count as f64) / (atk_keys.len().max(1) as f64);
    let _ = fs::remove_dir_all(&work_dir);

    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"still_count\": {},\n  \"total_targets\": {},\n  \"stillFull\": {:.6}\n}}\n",
        GIT_COMMIT, still_count, atk_keys.len(), still_full
    );
    fs::write(&out_json, json).unwrap();
    println!("[StillFull] {}/{} -> stillFull={:.6}", still_count, atk_keys.len(), still_full);
}

// ============================================================================
// Subcommand: run-fig5 (K4.8 / D6: 300 trace blocks, attack blocks 100..199)
// ============================================================================

pub fn run_fig5(args: &[String]) {
    let mut scheme_name = String::from("mhot"); // mhot | mhot_s3fifo | nhot
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut blocks_bin = PathBuf::from("/home/unean/kiet_nhot_work/trace_e6/blocks_300.bin");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/fig5_work");
    let mut out_csv = PathBuf::from("../results/raw/E4/fig5_mhot.csv");
    let mut out_json = PathBuf::from("../results/raw/E4/fig5_mhot_summary.json");
    let mut node_cap: usize = 16_384;
    let mut rounds: usize = 10;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scheme-name" => { scheme_name = args[i + 1].clone(); i += 2; }
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--attack-bin" => { attack_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--blocks-bin" => { blocks_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-csv" => { out_csv = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--node-cap" => { node_cap = args[i + 1].parse().unwrap(); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-fig5: {}", other),
        }
    }
    if let Some(p) = out_csv.parent() { fs::create_dir_all(p).unwrap(); }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }

    let atk_keys = load_attack_slots(&attack_bin);
    let blocks = load_trace_batches(&blocks_bin);
    assert!(blocks.len() >= 300, "Need >= 300 trace blocks, got {}", blocks.len());

    // Build full 300-block trace read_pool (preserving real access frequency, no 2000-key cap)
    let mut uniq_map: HashMap<[u8; 32], [u8; 32]> = HashMap::new();
    let mut read_pool: Vec<[u8; 32]> = Vec::new();
    for blk in blocks.iter().take(300) {
        for (k, v) in blk {
            read_pool.push(*k);
            uniq_map.entry(*k).or_insert(*v);
        }
    }
    let mut uniq_pairs: Vec<([u8; 32], [u8; 32])> = uniq_map.into_iter().collect();
    uniq_pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let unique_trace_keys = uniq_pairs.len();

    let mut per_blk_hits: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); 300];
    let mut per_blk_p99s: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); 300];
    let mut hit_b_runs = Vec::with_capacity(rounds);
    let mut hit_a_runs = Vec::with_capacity(rounds);
    let mut p99_b_runs = Vec::with_capacity(rounds);
    let mut p99_a_runs = Vec::with_capacity(rounds);

    for r in 1..=rounds {
        clone_rocksdb_checkpoint(&ckpt_root.join("hot_k32_10m_atk"), &work_dir);
        drop_os_page_cache();
        let (_n, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_root.join("hot_k32_10m_atk"));
        let db = open_rocksdb(&work_dir, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::All)
            .with_node_cache_cap(node_cap);
        tree.root_id = Some(root_id);
        tree.version = base_ver;
        tree.cost_metrics.enabled.store(false, Ordering::Relaxed);

        for chunk in uniq_pairs.chunks(10_000) {
            for (k, v) in chunk {
                tree.insert(k, v.to_vec()).unwrap();
            }
        }
        tree.commit(base_ver).unwrap();
        let mut ver_cursor = base_ver + 1;

        for (k, _) in &uniq_pairs {
            let _ = tree.lookup(k).unwrap();
        }

        let mut benign_hits: Vec<f64> = Vec::new();
        let mut attack_hits: Vec<f64> = Vec::new();
        let mut benign_p99s: Vec<f64> = Vec::new();
        let mut attack_p99s: Vec<f64> = Vec::new();
        let mut prng: u64 = 0xF165_0300u64 ^ ((r as u64) << 16);

        for b in 0..300usize {
            tree.cost_metrics.enabled.store(false, Ordering::Relaxed);
            for (k, v) in &blocks[b] {
                tree.insert(k, v.to_vec()).unwrap();
            }
            tree.commit(ver_cursor).unwrap();
            ver_cursor += 1;

            if (100..200).contains(&b) {
                let tag = (((b + r) & 0xfe) as u8) | 1;
                for (j, k) in atk_keys.iter().enumerate() {
                    let mut v = [tag; 32];
                    v[0] = ((j + r) & 0xff) as u8 | 1;
                    tree.insert(k, v.to_vec()).unwrap();
                }
                tree.commit(ver_cursor).unwrap();
                ver_cursor += 1;
            }

            tree.cost_metrics.reset();
            tree.cost_metrics.enabled.store(true, Ordering::Relaxed);
            let mut lats = Vec::with_capacity(400);
            for _ in 0..400usize {
                let ridx = (xorshift64(&mut prng) as usize) % read_pool.len();
                let k = &read_pool[ridx];
                let tr = Instant::now();
                let _ = tree.lookup(k).unwrap();
                lats.push(tr.elapsed().as_secs_f64() * 1_000_000.0);
            }
            tree.cost_metrics.enabled.store(false, Ordering::Relaxed);
            let snap = tree.cost_metrics.snapshot();
            let total_acc = (snap.cache_hits + snap.cache_misses).max(1) as f64;
            let hit_r = (snap.cache_hits as f64) / total_acc;
            lats.sort_by(|a, c| a.partial_cmp(c).unwrap());
            let p99 = percentile_sorted(&lats, 0.99);
            per_blk_hits[b].push(hit_r);
            per_blk_p99s[b].push(p99);

            if (100..200).contains(&b) {
                attack_hits.push(hit_r);
                attack_p99s.push(p99);
            } else {
                benign_hits.push(hit_r);
                benign_p99s.push(p99);
            }
        }
        let hb = median_f64(&benign_hits);
        let ha = median_f64(&attack_hits);
        let pb = median_f64(&benign_p99s);
        let pa = median_f64(&attack_p99s);
        println!("[Fig5 {} cap={} r={}] hitB={:.4}, hitA={:.4}, p99B={:.1}us, p99A={:.1}us", scheme_name, node_cap, r, hb, ha, pb, pa);
        hit_b_runs.push(hb);
        hit_a_runs.push(ha);
        p99_b_runs.push(pb);
        p99_a_runs.push(pa);
    }
    let _ = fs::remove_dir_all(&work_dir);

    let mut csv_lines = String::from("block,hit_ratio,p99_us\n");
    for b in 0..300usize {
        csv_lines.push_str(&format!("{},{:.6},{:.3}\n", b, median_f64(&per_blk_hits[b]), median_f64(&per_blk_p99s[b])));
    }
    fs::write(&out_csv, csv_lines).unwrap();

    let hit_b = median_f64(&hit_b_runs);
    let hit_a = median_f64(&hit_a_runs);
    let p99_b = median_f64(&p99_b_runs);
    let p99_a = median_f64(&p99_a_runs);
    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"scheme\": \"{}\",\n  \"node_cap\": {},\n  \"rounds\": {},\n  \"read_pool_len\": {},\n  \"unique_trace_keys\": {},\n  \"hitBenign\": {:.6},\n  \"hitBenign_runs\": {:?},\n  \"hitAttack\": {:.6},\n  \"hitAttack_runs\": {:?},\n  \"pNineNineBenign\": {:.3},\n  \"pNineNineBenign_runs\": {:?},\n  \"pNineNineAttack\": {:.3},\n  \"pNineNineAttack_runs\": {:?}\n}}\n",
        GIT_COMMIT, scheme_name, node_cap, rounds, read_pool.len(), unique_trace_keys,
        hit_b, hit_b_runs, hit_a, hit_a_runs, p99_b, p99_b_runs, p99_a, p99_a_runs
    );
    fs::write(&out_json, json).unwrap();
    println!(
        "[Fig5 {} DONE] cap={}, hitBenign={:.4}, hitAttack={:.4}, p99Benign={:.1}us, p99Attack={:.1}us",
        scheme_name, node_cap, hit_b, hit_a, p99_b, p99_a
    );
}

// ============================================================================
// Subcommands: run-e7-l (L in {2,4,8,16,32}, 10 rounds) & run-e7-misc (10 rounds)
// ============================================================================

pub fn run_e7_l(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/e7_l_work");
    let mut out_json = PathBuf::from("../results/raw/E7/e7_chain_l.json");
    let mut rounds: usize = 10;
    let mut units: usize = 20;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--attack-bin" => { attack_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().unwrap(); i += 2; }
            "--units" => { units = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-e7-l: {}", other),
        }
    }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }
    let atk_keys = load_attack_slots(&attack_bin);
    let mut dummy = BufWriter::new(File::create(work_dir.with_extension("e7l.tmp")).unwrap());

    let l_values: [u16; 5] = [2, 4, 8, 16, 32];
    let mut rows = Vec::new();
    for l_val in l_values {
        let mut b_rounds = Vec::with_capacity(rounds);
        let mut p99_rounds = Vec::with_capacity(rounds);
        for r in 1..=rounds {
            let m = run_hot_configured(
                &ckpt_root.join("hot_k32_10m_atk"),
                &work_dir,
                &atk_keys,
                None,
                "attack",
                r,
                1,
                units.max(l_val as usize),
                ATTACK_WRITES_DEFAULT,
                cache_mb,
                l_val,
                true,
                &mut dummy,
            );
            b_rounds.push(m.b_total_pw);

            clone_rocksdb_checkpoint(&ckpt_root.join("hot_k32_10m_atk"), &work_dir);
            drop_os_page_cache();
            let (_n, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_root.join("hot_k32_10m_atk"));
            let db = open_rocksdb(&work_dir, cache_mb);
            let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
            let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
                .with_commit_cache_policy(CommitCachePolicy::All);
            #[cfg(feature = "d3")]
            {
                tree = tree.with_chain_limit(l_val).with_inline_consolidate(false);
            }
            tree.root_id = Some(root_id);
            tree.version = base_ver;
            for step in 0..(l_val as usize - 1) {
                let tag = (((r * 7 + step + 5) & 0xfe) as u8) | 1;
                for (j, k) in atk_keys.iter().enumerate() {
                    let mut v = [tag; 32];
                    v[0] = ((j + r) & 0xff) as u8 | 1;
                    tree.insert(k, v.to_vec()).unwrap();
                }
                tree.commit(base_ver + step as u64).unwrap();
            }
            tree.node_cache.borrow_mut().clear();
            let mut lats = Vec::with_capacity(500);
            for k in atk_keys.iter().take(500) {
                let tr = Instant::now();
                let _ = tree.lookup(k).unwrap();
                lats.push(tr.elapsed().as_secs_f64() * 1_000_000.0);
            }
            lats.sort_by(|a, b| a.partial_cmp(b).unwrap());
            p99_rounds.push(percentile_sorted(&lats, 0.99));
        }
        let b_med = median_f64(&b_rounds);
        let cold_p99 = median_f64(&p99_rounds);
        println!("[E7 L={}] b={:.2} B/w, cold_p99={:.2} us", l_val, b_med, cold_p99);
        rows.push(format!(
            "{{\"L\": {}, \"bytes_per_write\": {:.3}, \"bytes_runs\": {:?}, \"cold_read_p99_us\": {:.3}, \"cold_read_p99_us_runs\": {:?}}}",
            l_val, b_med, b_rounds, cold_p99, p99_rounds
        ));
    }
    let _ = fs::remove_dir_all(&work_dir);
    let _ = fs::remove_file(work_dir.with_extension("e7l.tmp"));
    let json = format!("{{\n  \"commit\": \"{}\",\n  \"rounds\": {},\n  \"series\": [{}]\n}}\n", GIT_COMMIT, rounds, rows.join(", "));
    fs::write(&out_json, json).unwrap();
}

pub fn run_e7_misc(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/e7_misc_work");
    let mut out_json = PathBuf::from("../results/raw/E7/e7_misc_nhot.json");
    let mut rounds: usize = 10;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().unwrap(); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-e7-misc: {}", other),
        }
    }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }
    let (num_keys, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_root.join("hot_k32_10m"));
    let prefix16 = weth_prefix16();

    let mut proof_runs = Vec::with_capacity(rounds);
    let mut verify_runs = Vec::with_capacity(rounds);
    let mut warm_read_runs = Vec::with_capacity(rounds);
    let mut cold_read_runs = Vec::with_capacity(rounds);
    let mut mem_over_runs = Vec::with_capacity(rounds);
    let mut max_chain_seen = 0u64;
    let mut mem_over_nodes = 0usize;

    for r in 1..=rounds {
        clone_rocksdb_checkpoint(&ckpt_root.join("hot_k32_10m"), &work_dir);
        drop_os_page_cache();
        let db = open_rocksdb(&work_dir, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::All);
        tree.root_id = Some(root_id);
        tree.version = base_ver;
        tree.cost_metrics.enabled.store(true, Ordering::Relaxed);

        let mut prng: u64 = 0xE711_0001u64 ^ ((r as u64) << 24);
        for ep in 0..12usize {
            let writes = gen_uniform_writes(&mut prng, 100_000.min(num_keys), 2000, &prefix16, (((r + ep) & 0xfe) as u8) | 1);
            for (k, v) in writes {
                tree.insert(&k, v.to_vec()).unwrap();
            }
            tree.commit(base_ver + ep as u64).unwrap();
        }
        #[cfg(feature = "d3")]
        tree.wait_consolidation();

        let committed_root = tree.root_id.unwrap();
        let mut proof_sizes = Vec::with_capacity(500);
        let mut verify_times = Vec::with_capacity(500);
        let mut read_times = Vec::with_capacity(1000);
        for idx in 0..1000u64 {
            let k = synthetic_holder_key(&prefix16, (idx * 997 + (r as u64) * 131) % num_keys);
            if idx < 500 {
                let p = tree.prove(&k).unwrap().unwrap();
                let pb = bincode::serialize(&p).unwrap();
                proof_sizes.push(pb.len() as f64);
                let tv = Instant::now();
                let ok = p.verify::<Keccak256Hasher>(&committed_root);
                verify_times.push(tv.elapsed().as_secs_f64() * 1_000_000.0);
                assert!(ok, "proof verification failed!");
            }
            let tr = Instant::now();
            let _ = tree.lookup(&k).unwrap();
            read_times.push(tr.elapsed().as_secs_f64() * 1_000_000.0);
        }

        // Sample CMR memory overhead across ALL nodes currently populated in node_cache
        #[cfg(feature = "d2")]
        let (mem_over, sampled_nodes) = {
            let (total_cmr_b, total_node_b, count) = tree.sample_cache_cmr_overhead();
            (total_cmr_b as f64 / (total_node_b.max(1) as f64), count)
        };
        #[cfg(not(feature = "d2"))]
        let (mem_over, sampled_nodes) = (0.0f64, 0usize);
        mem_over_nodes = sampled_nodes;

        tree.node_cache.borrow_mut().clear();
        let mut cold_reads = Vec::with_capacity(500);
        for idx in 0..500u64 {
            let k = synthetic_holder_key(&prefix16, (idx * 313 + (r as u64) * 17) % 100_000);
            let tr = Instant::now();
            let _ = tree.lookup(&k).unwrap();
            cold_reads.push(tr.elapsed().as_secs_f64() * 1_000_000.0);
        }

        let snap = tree.cost_metrics.snapshot();
        max_chain_seen = max_chain_seen.max(snap.max_chain_seen);
        proof_runs.push(median_f64(&proof_sizes));
        verify_runs.push(median_f64(&verify_times));
        warm_read_runs.push(median_f64(&read_times));
        cold_read_runs.push(median_f64(&cold_reads));
        mem_over_runs.push(mem_over);
        println!(
            "[E7 Misc r={}] proofB={:.1}, verifyUs={:.2}, cold_read={:.2}us, memOver={:.4} (nodes={})",
            r, proof_runs.last().unwrap(), verify_runs.last().unwrap(), cold_read_runs.last().unwrap(), mem_over, sampled_nodes
        );
    }
    let _ = fs::remove_dir_all(&work_dir);

    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"rounds\": {},\n  \"proofB\": {:.1},\n  \"proofB_runs\": {:?},\n  \"verifyUs\": {:.3},\n  \"verifyUs_runs\": {:?},\n  \"warm_read_us_median\": {:.3},\n  \"warm_read_us_runs\": {:?},\n  \"cold_read_us_median\": {:.3},\n  \"cold_read_us_runs\": {:?},\n  \"maxChainSeen\": {},\n  \"memOver\": {:.6},\n  \"memOver_runs\": {:?},\n  \"memOver_nodes_sampled\": {}\n}}\n",
        GIT_COMMIT, rounds,
        median_f64(&proof_runs), proof_runs,
        median_f64(&verify_runs), verify_runs,
        median_f64(&warm_read_runs), warm_read_runs,
        median_f64(&cold_read_runs), cold_read_runs,
        max_chain_seen,
        median_f64(&mem_over_runs), mem_over_runs, mem_over_nodes
    );
    fs::write(&out_json, json).unwrap();
}

// ============================================================================
// Subcommand: run-phase-profile (VD-10 Attack & VD-11 Benign phase breakdown)
// ============================================================================

pub fn run_phase_profile(args: &[String]) {
    let mut mode = String::from("attack"); // attack | benign
    let mut variant = String::from("nhot_default"); // mhot | d1 | nhot_default | nhot_paused | nhot_pinned
    let mut workload = String::from("attack"); // attack | uniform | trace
    let mut ckpt_dir = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/hot_k32_10m_atk");
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut trace_bin: Option<PathBuf> = None;
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/phase_prof");
    let mut out_json = PathBuf::from("../results/raw/E5/phase_profile.json");
    let mut pb_path: Option<PathBuf> = None;
    let mut pin_core: usize = 15;
    let mut chain_l: u16 = 8;
    let mut warmup_units: usize = 1;
    let mut units: usize = 20;
    let mut warm = false;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => { mode = args[i + 1].clone(); i += 2; }
            "--variant" => { variant = args[i + 1].clone(); i += 2; }
            "--workload" => { workload = args[i + 1].clone(); i += 2; }
            "--ckpt-dir" => { ckpt_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--attack-bin" => { attack_bin = PathBuf::from(&args[i + 1]); i += 2; }
            "--trace-bin" => { trace_bin = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--pb-path" => { pb_path = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--pin-core" => { pin_core = args[i + 1].parse().unwrap(); i += 2; }
            "--chain-l" => { chain_l = args[i + 1].parse().unwrap(); i += 2; }
            "--warmup-units" => { warmup_units = args[i + 1].parse().unwrap(); i += 2; }
            "--units" => { units = args[i + 1].parse().unwrap(); i += 2; }
            "--warm" => { warm = true; i += 1; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for run-phase-profile: {}", other),
        }
    }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }
    if let Some(ref p) = pb_path {
        if let Some(par) = p.parent() { fs::create_dir_all(par).unwrap(); }
    }

    let atk_keys = if workload == "attack" { load_attack_slots(&attack_bin) } else { Vec::new() };
    let trace_batches = trace_bin.as_ref().map(|p| load_trace_batches(p));

    clone_rocksdb_checkpoint(&ckpt_dir, &work_dir);
    if !warm {
        drop_os_page_cache();
    }
    let (num_keys, base_ver, root_id) = load_hot_checkpoint_meta(&ckpt_dir);
    let prefix16 = weth_prefix16();
    let db = open_rocksdb(&work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
        .with_commit_cache_policy(CommitCachePolicy::All);
    #[cfg(feature = "d3")]
    {
        if variant == "nhot_pinned" {
            tree = tree.with_consolidator_core(Some(pin_core));
        }
        tree = tree.with_chain_limit(chain_l);
        if variant == "nhot_paused" {
            tree.set_consolidator_paused(true);
        }
    }
    let _ = pin_core;
    let _ = chain_l;
    tree.root_id = Some(root_id);
    tree.version = base_ver;
    tree.cost_metrics.enabled.store(false, Ordering::Relaxed);
    tree.cost_metrics.phase_timing_enabled.store(false, Ordering::Relaxed);

    let total_units = warmup_units + units;
    let mut prng: u64 = 0x51A5_E001u64;
    let mut batches: Vec<Vec<([u8; 32], [u8; 32])>> = Vec::with_capacity(total_units);
    for u_idx in 0..total_units {
        let tag = ((u_idx + 1) & 0xfe) as u8 | 1;
        let w = match workload.as_str() {
            "uniform" => gen_uniform_writes(&mut prng, 10_000_000.min(num_keys), ATTACK_WRITES_DEFAULT, &prefix16, tag),
            "attack" => atk_keys
                .iter()
                .take(ATTACK_WRITES_DEFAULT)
                .enumerate()
                .map(|(j, k)| {
                    let mut v = [tag; 32];
                    v[0] = ((j + u_idx) & 0xff) as u8 | 1;
                    (*k, v)
                })
                .collect(),
            "trace" => {
                let tb = trace_batches.as_ref().expect("--trace-bin required");
                tb[u_idx % tb.len()].clone()
            }
            other => panic!("Unknown workload {}", other),
        };
        batches.push(w);
    }

    for (u_idx, writes) in batches.iter().take(warmup_units).enumerate() {
        for (k, v) in writes {
            tree.insert(k, v.to_vec()).unwrap();
        }
        tree.commit(base_ver + u_idx as u64).unwrap();
    }
    #[cfg(feature = "d3")]
    if variant != "nhot_paused" {
        tree.wait_consolidation();
    }
    db.flush_memtables().unwrap();
    db.wait_for_compactions();

    tree.cost_metrics.enabled.store(true, Ordering::Relaxed);
    tree.cost_metrics.phase_timing_enabled.store(true, Ordering::Relaxed);

    let mut ins_ms = Vec::with_capacity(units);
    let mut com_ms = Vec::with_capacity(units);
    let mut tot_ms = Vec::with_capacity(units);
    let mut p_leaves_ms = Vec::with_capacity(units);
    let mut p_prep_ms = Vec::with_capacity(units);
    let mut p_hash_ms = Vec::with_capacity(units);
    let mut p_enc_ms = Vec::with_capacity(units);
    let mut p_db_ms = Vec::with_capacity(units);
    let mut p_cache_ms = Vec::with_capacity(units);
    let mut p_enq_ms = Vec::with_capacity(units);

    let breakdown = asb_profile::profile_commit_closure(997, pb_path.as_deref(), || {
        for (off, writes) in batches.iter().skip(warmup_units).enumerate() {
            let u_idx = warmup_units + off;
            tree.cost_metrics.reset();
            let t0 = Instant::now();
            for (k, v) in writes {
                tree.insert(k, v.to_vec()).unwrap();
            }
            let t1 = Instant::now();
            tree.commit(base_ver + u_idx as u64).unwrap();
            let t2 = Instant::now();
            let snap = tree.cost_metrics.snapshot();
            ins_ms.push((t1 - t0).as_secs_f64() * 1000.0);
            com_ms.push((t2 - t1).as_secs_f64() * 1000.0);
            tot_ms.push((t2 - t0).as_secs_f64() * 1000.0);
            p_leaves_ms.push(snap.phase_leaves_ns as f64 / 1e6);
            p_prep_ms.push(snap.phase_prepare_levels_ns as f64 / 1e6);
            p_hash_ms.push(snap.phase_merkle_hash_ns as f64 / 1e6);
            p_enc_ms.push(snap.phase_encode_ns as f64 / 1e6);
            p_db_ms.push(snap.phase_db_write_ns as f64 / 1e6);
            p_cache_ms.push(snap.phase_cache_update_ns as f64 / 1e6);
            p_enq_ms.push(snap.phase_consolidator_enq_ns as f64 / 1e6);
        }
    });

    #[cfg(feature = "d3")]
    {
        if variant == "nhot_paused" {
            tree.set_consolidator_paused(false);
        }
        tree.wait_consolidation();
    }
    let _ = fs::remove_dir_all(&work_dir);

    let denom = breakdown.commit_samples.max(1) as f64;
    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"mode\": \"{}\",\n  \"variant\": \"{}\",\n  \"workload\": \"{}\",\n  \"warm\": {},\n  \"insert_ms_median\": {:.3},\n  \"commit_ms_median\": {:.3},\n  \"total_ms_median\": {:.3},\n  \"phase_leaves_ms\": {:.3},\n  \"phase_prepare_levels_ms\": {:.3},\n  \"phase_merkle_hash_ms\": {:.3},\n  \"phase_encode_ms\": {:.3},\n  \"phase_db_write_ms\": {:.3},\n  \"phase_cache_update_ms\": {:.3},\n  \"phase_consolidator_enq_ms\": {:.3},\n  \"pprof_total_samples\": {},\n  \"pprof_commit_samples\": {},\n  \"clone_move_pct\": {:.2},\n  \"lru_pct\": {:.2},\n  \"search_pct\": {:.2},\n  \"hash_pct\": {:.2},\n  \"rocksdb_pct\": {:.2},\n  \"other_pct\": {:.2}\n}}\n",
        GIT_COMMIT, mode, variant, workload, warm,
        median_f64(&ins_ms), median_f64(&com_ms), median_f64(&tot_ms),
        median_f64(&p_leaves_ms), median_f64(&p_prep_ms), median_f64(&p_hash_ms),
        median_f64(&p_enc_ms), median_f64(&p_db_ms), median_f64(&p_cache_ms), median_f64(&p_enq_ms),
        breakdown.total_samples, breakdown.commit_samples,
        100.0 * breakdown.clone_move_samples as f64 / denom,
        100.0 * breakdown.lru_samples as f64 / denom,
        100.0 * breakdown.search_samples as f64 / denom,
        100.0 * breakdown.hash_samples as f64 / denom,
        100.0 * breakdown.rocksdb_samples as f64 / denom,
        100.0 * breakdown.other_samples as f64 / denom,
    );
    fs::write(&out_json, json).unwrap();
    println!(
        "[PhaseProfile {} {} {}] insert={:.2}ms commit={:.2}ms (prep={:.2} hash={:.2} enc={:.2} db={:.2} cache={:.2} enq={:.2})",
        mode, variant, workload,
        median_f64(&ins_ms), median_f64(&com_ms),
        median_f64(&p_prep_ms), median_f64(&p_hash_ms), median_f64(&p_enc_ms),
        median_f64(&p_db_ms), median_f64(&p_cache_ms), median_f64(&p_enq_ms)
    );
}

