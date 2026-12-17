//! Evaluation harness for K1, K2 (E1), K3, K4 (E4), and K5.1 (Linearity).
//! Enforces Ethereum Keccak-256 across all HOT and MPT measurements.

use std::collections::{HashMap, HashSet};
use std::convert::TryInto;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use asb_authdb::mpt_proof::{decode_node, MPTNode};
use cfx_kvdb_rocksdb::{CompactionProfile, Database, DatabaseConfig};
use ethereum_types::H256;
use hash_db::Hasher as HashDbHasher;
use kvdb::{DBKey, DBOp, DBTransaction, KeyValueDB};
use parity_journaldb::{
    reset_mpt_metrics, set_mpt_metrics_enabled, set_mpt_trace_enabled, snapshot_mpt_metrics,
    take_mpt_trace_nodes, Algorithm, DBHasher,
};
use patricia_trie_ethereum::RlpNodeCodec;
use persistent_hot::hash::{Hasher, Keccak256Hasher};
use persistent_hot::node::{
    extract_bit, find_first_differing_bit, NodeId, NodeRef, PersistentHOTNode, MAX_FANOUT,
};
use persistent_hot::tree::{CommitCachePolicy, HOTTree, HashingMode};
#[cfg(feature = "parallel-commit")]
use rayon::prelude::*;
use trie_db::{NodeCodec, TrieMut};

#[path = "../nhot_suites.rs"]
mod nhot_suites;

const UNIT_GAS_DEFAULT: u64 = 60_000_000;
const ATTACK_GAS_PER_WRITE: u64 = 7_750;
const ATTACK_WRITES_DEFAULT: usize = (UNIT_GAS_DEFAULT / ATTACK_GAS_PER_WRITE) as usize; // 7741
const GIT_COMMIT: &str = env!("NHOT_GIT_COMMIT");

type TrieDBMut<'db> = trie_db::TrieDBMut<'db, DBHasher, RlpNodeCodec<DBHasher>>;

// ============================================================================
// Account-Prefixed Key Layout & CREATE2 Derivation (Keccak-256)
// ============================================================================

#[inline]
fn weth_prefix16() -> [u8; 16] {
    let token_addr: [u8; 20] = [
        0xC0, 0x2a, 0xaA, 0x39, 0xb2, 0x23, 0xFE, 0x8D, 0x0A, 0x0e,
        0x5C, 0x4F, 0x27, 0xeA, 0xD9, 0x08, 0x3C, 0x75, 0x6C, 0xc2,
    ];
    let token_hash = Keccak256Hasher::hash(&token_addr);
    let mut p = [0u8; 16];
    p.copy_from_slice(&token_hash[0..16]);
    p
}

#[inline]
fn compose_account_slot_key(
    token_prefix16: &[u8; 16],
    holder_addr: &[u8; 20],
    slot_u64: u64,
) -> [u8; 32] {
    let mut preimage = [0u8; 64];
    preimage[12..32].copy_from_slice(holder_addr);
    preimage[56..64].copy_from_slice(&slot_u64.to_be_bytes());
    let slot_hash = Keccak256Hasher::hash(&preimage);
    let mut key = [0u8; 32];
    key[0..16].copy_from_slice(token_prefix16);
    key[16..32].copy_from_slice(&slot_hash[0..16]);
    key
}

#[inline]
fn synthetic_holder_key(prefix16: &[u8; 16], idx: u64) -> [u8; 32] {
    let h = Keccak256Hasher::hash(&idx.to_be_bytes());
    let mut addr = [0u8; 20];
    addr.copy_from_slice(&h[12..32]);
    compose_account_slot_key(prefix16, &addr, 3)
}

#[inline]
fn create2_address(factory: &[u8; 20], salt: u64, init_code_hash: &[u8; 32]) -> [u8; 20] {
    let mut buf = [0u8; 85];
    buf[0] = 0xff;
    buf[1..21].copy_from_slice(factory);
    buf[45..53].copy_from_slice(&salt.to_be_bytes());
    buf[53..85].copy_from_slice(init_code_hash);
    let h = Keccak256Hasher::hash(&buf);
    let mut addr = [0u8; 20];
    addr.copy_from_slice(&h[12..32]);
    addr
}

#[inline]
fn epoch_hash(epoch: usize) -> H256 {
    DBHasher::hash(&epoch.to_le_bytes())
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

#[inline]
fn hex_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => 10 + (b - b'a'),
        b'A'..=b'F' => 10 + (b - b'A'),
        other => panic!("Invalid hex char: {}", other),
    }
}

fn from_hex_padded(s: &str, out: &mut [u8]) {
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    out.fill(0);
    let mut bytes = Vec::with_capacity((s.len() + 1) / 2);
    let mut chars = s.as_bytes();
    if chars.len() % 2 == 1 {
        bytes.push(hex_val(chars[0]));
        chars = &chars[1..];
    }
    for pair in chars.chunks_exact(2) {
        bytes.push((hex_val(pair[0]) << 4) | hex_val(pair[1]));
    }
    if bytes.len() >= out.len() {
        let start = bytes.len() - out.len();
        out.copy_from_slice(&bytes[start..]);
    } else {
        let dst_start = out.len() - bytes.len();
        out[dst_start..].copy_from_slice(&bytes);
    }
}

// ============================================================================
// RocksDB & Checkpoint Helpers
// ============================================================================

fn open_rocksdb(db_dir: &Path, cache_mb: usize) -> Arc<Database> {
    fs::create_dir_all(db_dir).expect("create db_dir");
    let mut cfg = DatabaseConfig::with_columns(1);
    cfg.memory_budget = Some(cache_mb);
    cfg.compaction = CompactionProfile::auto(db_dir);
    cfg.disable_wal = false;
    cfg.enable_statistics = true;
    Arc::new(Database::open(&cfg, db_dir.to_str().unwrap()).expect("open RocksDB"))
}

fn clone_rocksdb_checkpoint(src: &Path, dst: &Path) {
    if dst.exists() {
        fs::remove_dir_all(dst).expect("remove old dst");
    }
    fs::create_dir_all(dst).expect("create dst");
    for entry in fs::read_dir(src).expect("read src checkpoint") {
        let entry = entry.expect("dir entry");
        let src_p = entry.path();
        let name = entry.file_name();
        if name == "LOCK" {
            continue;
        }
        let dst_p = dst.join(&name);
        if src_p.is_dir() {
            continue;
        }
        let is_sst = src_p.extension().and_then(|s| s.to_str()) == Some("sst");
        if is_sst {
            if fs::hard_link(&src_p, &dst_p).is_err() {
                fs::copy(&src_p, &dst_p).expect("copy sst fallback");
            }
        } else {
            fs::copy(&src_p, &dst_p).expect("copy checkpoint metadata");
        }
    }
}

fn read_json_str_field(content: &str, key: &str) -> String {
    let pat = format!("\"{}\":", key);
    let pos = content
        .find(&pat)
        .unwrap_or_else(|| panic!("missing key {}", key));
    let rest = &content[pos + pat.len()..];
    let q1 = rest.find('"').unwrap();
    let after = &rest[q1 + 1..];
    let q2 = after.find('"').unwrap();
    after[..q2].to_string()
}

fn read_json_u64_field(content: &str, key: &str) -> u64 {
    let pat = format!("\"{}\":", key);
    let pos = content
        .find(&pat)
        .unwrap_or_else(|| panic!("missing key {}", key));
    let rest = content[pos + pat.len()..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse::<u64>().unwrap()
}

fn write_hot_checkpoint_meta(db_dir: &Path, num_keys: u64, version: u64, root_id: &NodeId) {
    let json = format!(
        "{{\n  \"scheme\": \"hot\",\n  \"hash_algo\": \"keccak\",\n  \"num_keys\": {},\n  \"max_fanout\": {},\n  \"version\": {},\n  \"root_id_hex\": \"{}\"\n}}\n",
        num_keys,
        MAX_FANOUT,
        version,
        to_hex(root_id.raw_bytes())
    );
    fs::write(db_dir.join("checkpoint_meta.json"), json).expect("write hot checkpoint_meta.json");
}

fn load_hot_checkpoint_meta(db_dir: &Path) -> (u64, u64, NodeId) {
    let txt = fs::read_to_string(db_dir.join("checkpoint_meta.json"))
        .expect("read hot checkpoint_meta.json");
    let num_keys = read_json_u64_field(&txt, "num_keys");
    let version = read_json_u64_field(&txt, "version");
    let root_hex = read_json_str_field(&txt, "root_id_hex");
    let mut raw = [0u8; 40];
    from_hex_padded(&root_hex, &mut raw);
    let prefix = u64::from_be_bytes(raw[0..8].try_into().unwrap());
    let ver_from_id = (prefix & !(1u64 << 63)) >> 8;
    let height = (prefix & 0xFF) as u8;
    let mut ch = [0u8; 32];
    ch.copy_from_slice(&raw[8..40]);
    let root_id = NodeId::internal_with_height(ver_from_id, height, &ch);
    assert_eq!(root_id.raw_bytes(), &raw, "NodeId roundtrip mismatch");
    (num_keys, version, root_id)
}

fn write_mpt_checkpoint_meta(db_dir: &Path, num_keys: u64, version: u64, root: H256) {
    let json = format!(
        "{{\n  \"scheme\": \"mpt\",\n  \"hash_algo\": \"keccak\",\n  \"num_keys\": {},\n  \"version\": {},\n  \"root_hex\": \"{}\"\n}}\n",
        num_keys,
        version,
        to_hex(root.as_bytes())
    );
    fs::write(db_dir.join("checkpoint_meta.json"), json).expect("write mpt checkpoint_meta.json");
}

fn load_mpt_checkpoint_meta(db_dir: &Path) -> (u64, u64, H256) {
    let txt = fs::read_to_string(db_dir.join("checkpoint_meta.json"))
        .expect("read mpt checkpoint_meta.json");
    let num_keys = read_json_u64_field(&txt, "num_keys");
    let version = read_json_u64_field(&txt, "version");
    let root_hex = read_json_str_field(&txt, "root_hex");
    let mut raw = [0u8; 32];
    from_hex_padded(&root_hex, &mut raw);
    (num_keys, version, H256::from(raw))
}

fn drop_os_page_cache() {
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg("sync && echo 3 | sudo -n /usr/bin/tee /proc/sys/vm/drop_caches >/dev/null")
        .status()
        .expect("spawn drop_caches");
    assert!(
        status.success(),
        "drop_caches failed (status={:?}); check /etc/sudoers.d/nhot-drop-caches",
        status.code()
    );
}

#[inline]
fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn median_f64(vals: &[f64]) -> f64 {
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = s.len() / 2;
    if s.len() % 2 == 1 {
        s[mid]
    } else {
        0.5 * (s[mid - 1] + s[mid])
    }
}

// ============================================================================
// Subcommand: build-checkpoint (K2.1, K2.2)
// ============================================================================

fn run_build_checkpoint(args: &[String]) {
    let mut scheme = String::from("hot");
    let mut num_keys: u64 = 10_000_000;
    let mut db_dir = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/hot_k32_10m");
    let mut cache_mb: usize = 2048;
    let mut chunk_size: u64 = 10_000_000;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scheme" => {
                scheme = args[i + 1].clone();
                i += 2;
            }
            "--num-keys" => {
                num_keys = args[i + 1].parse().expect("num-keys");
                i += 2;
            }
            "--db-dir" => {
                db_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--cache-mb" => {
                cache_mb = args[i + 1].parse().expect("cache-mb");
                i += 2;
            }
            "--chunk-size" => {
                chunk_size = args[i + 1].parse().expect("chunk-size");
                i += 2;
            }
            other => panic!("Unknown flag for build-checkpoint: {}", other),
        }
    }

    if db_dir.exists() {
        fs::remove_dir_all(&db_dir).expect("clean old db_dir");
    }
    let db = open_rocksdb(&db_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let prefix16 = weth_prefix16();
    let t0 = Instant::now();

    match scheme.as_str() {
        "hot" => {
            if num_keys <= chunk_size {
                println!(
                    "[Checkpoint HOT k={} keccak] Building {} keys in 1 commit into {:?} (cache={}MB)...",
                    MAX_FANOUT, num_keys, db_dir, cache_mb
                );
                let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
                    .with_commit_cache_policy(CommitCachePolicy::None);
                tree.cost_metrics.enabled.store(false, Ordering::Relaxed);
                for k_id in 0..num_keys {
                    let key = synthetic_holder_key(&prefix16, k_id);
                    let mut val = [0u8; 32];
                    val[24..32].copy_from_slice(&(k_id + 1000).to_be_bytes());
                    tree.insert(&key, val.to_vec()).expect("insert ok");
                    if (k_id + 1) % 1_000_000 == 0 || k_id + 1 == num_keys {
                        println!(
                            "  [HOT] inserted {}/{} keys in {:.1}s",
                            k_id + 1,
                            num_keys,
                            t0.elapsed().as_secs_f64()
                        );
                    }
                }
                tree.commit(0).expect("commit ok");
                db.compact_all().expect("compact_all");
                let root_id = tree.root_id.expect("root_id");
                write_hot_checkpoint_meta(&db_dir, num_keys, tree.version, &root_id);
                println!(
                    "[Checkpoint HOT] Done in {:.2}s (height={}, root={})",
                    t0.elapsed().as_secs_f64(),
                    root_id.height(),
                    to_hex(&root_id.raw_bytes()[..16])
                );
            } else {
                println!(
                    "[Checkpoint HOT k={} keccak] Building {} keys in chunks of {} into {:?} (cache={}MB)...",
                    MAX_FANOUT, num_keys, chunk_size, db_dir, cache_mb
                );
                let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
                    .with_commit_cache_policy(CommitCachePolicy::NodesOnly);
                tree.cost_metrics.enabled.store(false, Ordering::Relaxed);
                let mut start = 0u64;
                let mut epoch = 0u64;
                while start < num_keys {
                    let end = (start + chunk_size).min(num_keys);
                    for k_id in start..end {
                        let key = synthetic_holder_key(&prefix16, k_id);
                        let mut val = [0u8; 32];
                        val[24..32].copy_from_slice(&(k_id + 1000).to_be_bytes());
                        tree.insert(&key, val.to_vec()).expect("insert ok");
                    }
                    tree.commit(epoch).expect("commit chunk ok");
                    db.flush_memtables().unwrap();
                    println!(
                        "  [HOT] committed chunk {}..{} ({}/{}) in {:.1}s",
                        start, end, end, num_keys, t0.elapsed().as_secs_f64()
                    );
                    start = end;
                    epoch += 1;
                }
                db.compact_all().expect("compact_all");
                let root_id = tree.root_id.expect("root_id");
                write_hot_checkpoint_meta(&db_dir, num_keys, tree.version, &root_id);
                println!(
                    "[Checkpoint HOT] Done in {:.2}s (height={}, root={})",
                    t0.elapsed().as_secs_f64(),
                    root_id.height(),
                    to_hex(&root_id.raw_bytes()[..16])
                );
            }
        }
        "mpt" => {
            println!(
                "[Checkpoint MPT keccak] Building {} keys into {:?} (cache={}MB)...",
                num_keys, db_dir, cache_mb
            );
            set_mpt_metrics_enabled(false);
            let mut jdb = parity_journaldb::new(kv, Algorithm::Archive, 0);
            let mut root = RlpNodeCodec::<DBHasher>::hashed_null_node();
            let batch_size = 100_000u64;
            let mut inserted = 0u64;
            let mut epoch = 0usize;
            while inserted < num_keys {
                let end = (inserted + batch_size).min(num_keys);
                {
                    let hash_db = jdb.as_hash_db_mut();
                    let mut trie = TrieDBMut::from_existing(hash_db, &mut root).unwrap();
                    for k_id in inserted..end {
                        let key = synthetic_holder_key(&prefix16, k_id);
                        let mut val = [0u8; 32];
                        val[24..32].copy_from_slice(&(k_id + 1000).to_be_bytes());
                        trie.insert(&key, &val).unwrap();
                    }
                }
                let mut batch = DBTransaction::new();
                jdb.journal_under(&mut batch, epoch as u64, &epoch_hash(epoch))
                    .unwrap();
                jdb.mark_canonical(&mut batch, epoch as u64, &epoch_hash(epoch))
                    .unwrap();
                jdb.backing().write(batch).unwrap();
                jdb.flush();
                epoch += 1;
                inserted = end;
                if epoch % 10 == 0 || inserted == num_keys {
                    println!(
                        "  [MPT] committed {}/{} keys in {:.1}s",
                        inserted,
                        num_keys,
                        t0.elapsed().as_secs_f64()
                    );
                }
            }
            let mut root_batch = DBTransaction::new();
            root_batch.ops.push(DBOp::Insert {
                col: 0,
                key: DBKey::from_slice(&[0u8; 256]),
                value: root.as_bytes().to_vec(),
            });
            jdb.backing().write(root_batch).unwrap();
            jdb.flush();
            db.compact_all().expect("compact_all");
            write_mpt_checkpoint_meta(&db_dir, num_keys, epoch as u64, root);
            println!(
                "[Checkpoint MPT] Done in {:.2}s (root={})",
                t0.elapsed().as_secs_f64(),
                to_hex(root.as_bytes())
            );
        }
        other => panic!("Unknown --scheme '{}'. Use 'hot' or 'mpt'", other),
    }
}

// ============================================================================
// Trie Snapshot & Candidate Evaluator (E1 + Attack Slot Mining)
// ============================================================================

struct SimNode {
    node: PersistentHOTNode,
    parent_idx: u32,
    child_sim_idx: [u32; MAX_FANOUT],
    sample_leaf_keys: [[u8; 32]; MAX_FANOUT],
    has_sample_leaf: [bool; MAX_FANOUT],
}

fn snapshot_tree_nodes(
    tree: &HOTTree<Keccak256Hasher>,
    root_id: &NodeId,
    fetch_leaves: bool,
    mine_slots: usize,
) -> (Vec<SimNode>, [u64; 16], [usize; MAX_FANOUT + 1], usize) {
    let mut id_to_idx: HashMap<NodeId, u32> = HashMap::new();
    let mut sim_nodes: Vec<SimNode> = Vec::new();
    let mut queue: Vec<(NodeId, u32)> = Vec::new();
    let mut level_counts = [0u64; 16];
    let mut bottom_m_counts = [0usize; MAX_FANOUT + 1];

    id_to_idx.insert(*root_id, 0);
    queue.push((*root_id, u32::MAX));

    let mut head = 0usize;
    while head < queue.len() {
        let (nid, parent_idx) = queue[head];
        head += 1;
        let arc_node = tree
            .get_node(&nid)
            .expect("get_node ok")
            .expect("node exists");
        let h_idx = (arc_node.height as usize).min(15);
        level_counts[h_idx] += 1;

        let len = arc_node.len();
        if arc_node.height == 1 {
            bottom_m_counts[len.min(MAX_FANOUT)] += 1;
        }
        let mut child_sim_idx = [u32::MAX; MAX_FANOUT];

        for i in 0..len {
            if let NodeRef::Real(cid) = arc_node.children[i] {
                if cid.is_internal() {
                    let c_idx = if let Some(&idx) = id_to_idx.get(&cid) {
                        idx
                    } else {
                        let idx = id_to_idx.len() as u32;
                        id_to_idx.insert(cid, idx);
                        queue.push((cid, (head - 1) as u32));
                        idx
                    };
                    child_sim_idx[i] = c_idx;
                }
            }
        }

        sim_nodes.push(SimNode {
            node: (*arc_node).clone(),
            parent_idx,
            child_sim_idx,
            sample_leaf_keys: [[0u8; 32]; MAX_FANOUT],
            has_sample_leaf: [false; MAX_FANOUT],
        });
    }

    let mut leaf_min_m = MAX_FANOUT - 1;
    if fetch_leaves && mine_slots > 0 && bottom_m_counts[MAX_FANOUT - 1] < mine_slots {
        let mut avail = 0usize;
        for m in (2..=MAX_FANOUT - 1).rev() {
            avail += bottom_m_counts[m];
            leaf_min_m = m;
            if avail >= (mine_slots * 2).max(mine_slots + 2048) {
                break;
            }
        }
        println!(
            "[E1 Walk] bottom nodes at m={}: {} (< {}); lowering leaf fetch/mining threshold to m>={} ({} nodes)",
            MAX_FANOUT - 1,
            bottom_m_counts[MAX_FANOUT - 1],
            mine_slots,
            leaf_min_m,
            avail
        );
    }

    if fetch_leaves {
        for sn in &mut sim_nodes {
            let len = sn.node.len();
            if sn.node.height == 1 && len >= leaf_min_m && len < MAX_FANOUT {
                for i in 0..len {
                    if let NodeRef::Real(cid) = sn.node.children[i] {
                        if !cid.is_internal() {
                            if let Ok(Some(leaf)) = tree.get_leaf(&cid) {
                                sn.sample_leaf_keys[i] = leaf.key;
                                sn.has_sample_leaf[i] = true;
                            }
                        }
                    }
                }
            }
        }
    }

    (sim_nodes, level_counts, bottom_m_counts, leaf_min_m)
}

#[derive(Clone, Copy)]
struct CandidateMatch {
    salt: u64,
    key: [u8; 32],
    l1: u32,
    l2: u32,
    bottom_m: u8,
    is_normal_insert: bool,
    fills_bottom_without_split: bool,
}

#[inline]
fn eval_candidate(
    sim_nodes: &[SimNode],
    factory: &[u8; 20],
    init_code_hash: &[u8; 32],
    token_prefix16: &[u8; 16],
    salt: u64,
    min_m: usize,
) -> Option<CandidateMatch> {
    let addr = create2_address(factory, salt, init_code_hash);
    let key = compose_account_slot_key(token_prefix16, &addr, 3);
    let mut cur_idx = 0usize;
    loop {
        let sn = &sim_nodes[cur_idx];
        let res = sn.node.search(&key);
        let child_idx = sn.child_sim_idx[res.index];
        if child_idx == u32::MAX {
            let len = sn.node.len();
            if sn.node.height == 1
                && len >= min_m
                && len < MAX_FANOUT
                && sn.has_sample_leaf[res.index]
            {
                let existing = &sn.sample_leaf_keys[res.index];
                if let Some(diff_bit) = find_first_differing_bit(existing, &key) {
                    let new_bit = extract_bit(&key, diff_bit);
                    let info = sn.node.get_insert_information(res.index, diff_bit, new_bit);
                    let is_normal = !info.is_single_entry();
                    let fills_any = diff_bit > sn.node.first_disc_bit;
                    if is_normal || fills_any {
                        return Some(CandidateMatch {
                            salt,
                            key,
                            l1: cur_idx as u32,
                            l2: sn.parent_idx,
                            bottom_m: len as u8,
                            is_normal_insert: is_normal,
                            fills_bottom_without_split: fills_any,
                        });
                    }
                }
            }
            return None;
        }
        cur_idx = child_idx as usize;
    }
}

// ============================================================================
// Subcommand: e1-walk (K2.3 - K2.6, K4.3 mining, K4.7 piFull)
// ============================================================================

fn run_e1_walk(args: &[String]) {
    let mut db_dir = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/hot_k32_10m");
    let mut out_json = PathBuf::from("../results/raw/E1/e1_hot_k32_10m.json");
    let mut out_csv = PathBuf::from("../results/raw/E1/e1_level_comparison.csv");
    let mut pi_samples: u64 = 2_000_000;
    let mut mine_slots: usize = 0;
    let mut attack_out = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--db-dir" => {
                db_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--out-json" => {
                out_json = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--out-csv" => {
                out_csv = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--pi-samples" => {
                pi_samples = args[i + 1].parse().expect("pi-samples");
                i += 2;
            }
            "--mine-attack-slots" => {
                mine_slots = args[i + 1].parse().expect("mine-attack-slots");
                i += 2;
            }
            "--attack-out" => {
                attack_out = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--cache-mb" => {
                cache_mb = args[i + 1].parse().expect("cache-mb");
                i += 2;
            }
            other => panic!("Unknown flag for e1-walk: {}", other),
        }
    }

    if let Some(p) = out_json.parent() {
        fs::create_dir_all(p).unwrap();
    }
    if let Some(p) = out_csv.parent() {
        fs::create_dir_all(p).unwrap();
    }

    let (num_keys, ver, root_id) = load_hot_checkpoint_meta(&db_dir);
    let db = open_rocksdb(&db_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred);
    tree.root_id = Some(root_id);
    tree.version = ver;

    let want_leaves = pi_samples > 0 || mine_slots > 0;
    let t0 = Instant::now();
    println!(
        "[E1 Walk] Traversing HOTTree ({} keys, root height={}, want_leaves={})...",
        num_keys,
        root_id.height(),
        want_leaves
    );
    let (sim, level_counts, bottom_m_counts, leaf_min_m) =
        snapshot_tree_nodes(&tree, &root_id, want_leaves, mine_slots);

    let mut sum_m = 0u64;
    let mut bottom_total = 0u64;
    let mut bins = [0u64; 7]; // occA..occG: 2-15, 16-19, 20-23, 24-27, 28-30, 31, 32
    let mut key_weighted_m31 = 0u64;
    let mut total_bottom_keys = 0u64;

    for sn in &sim {
        let m = sn.node.len();
        sum_m += m as u64;
        if sn.node.height == 1 {
            bottom_total += 1;
            total_bottom_keys += m as u64;
            if m == MAX_FANOUT - 1 {
                key_weighted_m31 += m as u64;
            }
            let bin = match m {
                0..=15 => 0,
                16..=19 => 1,
                20..=23 => 2,
                24..=27 => 3,
                28..=30 => 4,
                31 => 5,
                _ => 6,
            };
            bins[bin] += 1;
        }
    }

    let h_meas = root_id.height() as usize;
    let phi = sum_m as f64 / (sim.len() as f64 * MAX_FANOUT as f64);
    let occ: Vec<f64> = bins
        .iter()
        .map(|&b| b as f64 / bottom_total.max(1) as f64)
        .collect();
    let occ_sum: f64 = occ.iter().sum();
    let hist_key_weighted_m31 = key_weighted_m31 as f64 / total_bottom_keys.max(1) as f64;

    let prefix16 = weth_prefix16();
    let factory_addr: [u8; 20] = [0xAA; 20];
    let init_code_hash: [u8; 32] = Keccak256Hasher::hash(b"nhot_e3_holder_init");

    let (pi_full_strict, pi_full_any) = if pi_samples > 0 {
        let t_pi = Instant::now();
        #[cfg(feature = "parallel-commit")]
        let (strict_hits, any_hits): (u64, u64) = (0..pi_samples)
            .into_par_iter()
            .map(|salt| {
                if let Some(m) = eval_candidate(
                    &sim,
                    &factory_addr,
                    &init_code_hash,
                    &prefix16,
                    salt + 1,
                    MAX_FANOUT - 1,
                ) {
                    (
                        u64::from(m.is_normal_insert),
                        u64::from(m.fills_bottom_without_split),
                    )
                } else {
                    (0, 0)
                }
            })
            .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        #[cfg(not(feature = "parallel-commit"))]
        let (strict_hits, any_hits): (u64, u64) = {
            let mut s = 0u64;
            let mut a = 0u64;
            for salt in 0..pi_samples {
                if let Some(m) = eval_candidate(
                    &sim,
                    &factory_addr,
                    &init_code_hash,
                    &prefix16,
                    salt + 1,
                    MAX_FANOUT - 1,
                ) {
                    s += u64::from(m.is_normal_insert);
                    a += u64::from(m.fills_bottom_without_split);
                }
            }
            (s, a)
        };
        let p_strict = strict_hits as f64 / pi_samples as f64;
        let p_any = any_hits as f64 / pi_samples as f64;
        println!(
            "[E1 Walk] piFull_strict={:.6} ({}/{}), piFull_any_fill={:.6} ({}/{}), hist_key_weighted_m31={:.6} in {:.2}s",
            p_strict,
            strict_hits,
            pi_samples,
            p_any,
            any_hits,
            pi_samples,
            hist_key_weighted_m31,
            t_pi.elapsed().as_secs_f64()
        );
        (p_strict, p_any)
    } else {
        (0.0, 0.0)
    };

    if mine_slots > 0 {
        let t_m = Instant::now();
        let enforce_disjoint_l2 = (level_counts[2] as usize) >= mine_slots;
        let max_per_l2 = if enforce_disjoint_l2 || level_counts[2] == 0 {
            1usize
        } else {
            ((mine_slots as u64 + level_counts[2] - 1) / level_counts[2]) as usize
        };
        let mut accepted: Vec<(u64, [u8; 32], u32, u32)> = Vec::with_capacity(mine_slots);
        let mut used_l1: HashSet<u32> = HashSet::with_capacity(mine_slots * 2);
        let mut l2_counts: HashMap<u32, usize> = HashMap::with_capacity(mine_slots * 2);

        let batch = 250_000u64;
        let mut cursor = 10_000_000u64;
        if bottom_m_counts[MAX_FANOUT - 1] >= mine_slots {
            while accepted.len() < mine_slots && cursor < 500_000_000 {
                #[cfg(feature = "parallel-commit")]
                let cands: Vec<CandidateMatch> = (cursor..cursor + batch)
                    .into_par_iter()
                    .filter_map(|salt| {
                        eval_candidate(
                            &sim,
                            &factory_addr,
                            &init_code_hash,
                            &prefix16,
                            salt,
                            MAX_FANOUT - 1,
                        )
                        .filter(|m| m.is_normal_insert)
                    })
                    .collect();
                #[cfg(not(feature = "parallel-commit"))]
                let cands: Vec<CandidateMatch> = (cursor..cursor + batch)
                    .filter_map(|salt| {
                        eval_candidate(
                            &sim,
                            &factory_addr,
                            &init_code_hash,
                            &prefix16,
                            salt,
                            MAX_FANOUT - 1,
                        )
                        .filter(|m| m.is_normal_insert)
                    })
                    .collect();

                for m in cands {
                    let l2_cur = l2_counts.get(&m.l2).copied().unwrap_or(0);
                    if !used_l1.contains(&m.l1) && (m.l2 == u32::MAX || l2_cur < max_per_l2) {
                        used_l1.insert(m.l1);
                        if m.l2 != u32::MAX {
                            l2_counts.insert(m.l2, l2_cur + 1);
                        }
                        accepted.push((m.salt, m.key, m.l1, m.l2));
                        if accepted.len() >= mine_slots {
                            break;
                        }
                    }
                }
                cursor += batch;
            }
        } else {
            let mut best_by_l1: HashMap<u32, CandidateMatch> =
                HashMap::with_capacity(mine_slots * 3);
            while (cursor < 20_000_000 || best_by_l1.len() < mine_slots + 1024)
                && cursor < 200_000_000
            {
                #[cfg(feature = "parallel-commit")]
                let cands: Vec<CandidateMatch> = (cursor..cursor + batch)
                    .into_par_iter()
                    .filter_map(|salt| {
                        eval_candidate(
                            &sim,
                            &factory_addr,
                            &init_code_hash,
                            &prefix16,
                            salt,
                            leaf_min_m,
                        )
                        .filter(|m| m.is_normal_insert)
                    })
                    .collect();
                #[cfg(not(feature = "parallel-commit"))]
                let cands: Vec<CandidateMatch> = (cursor..cursor + batch)
                    .filter_map(|salt| {
                        eval_candidate(
                            &sim,
                            &factory_addr,
                            &init_code_hash,
                            &prefix16,
                            salt,
                            leaf_min_m,
                        )
                        .filter(|m| m.is_normal_insert)
                    })
                    .collect();

                for m in cands {
                    best_by_l1.entry(m.l1).or_insert(m);
                }
                cursor += batch;
            }

            let mut pool: Vec<CandidateMatch> = best_by_l1.into_values().collect();
            pool.sort_by_key(|m| (std::cmp::Reverse(m.bottom_m), m.salt));

            let mut picked_m_sum = 0u64;
            let mut picked_min_m = MAX_FANOUT as u8;
            let mut picked_max_m = 0u8;
            let mut cap_l2 = max_per_l2;
            while accepted.len() < mine_slots && cap_l2 <= mine_slots {
                let mut added_any = false;
                for m in &pool {
                    if used_l1.contains(&m.l1) {
                        continue;
                    }
                    let l2_cur = l2_counts.get(&m.l2).copied().unwrap_or(0);
                    if m.l2 == u32::MAX || l2_cur < cap_l2 {
                        used_l1.insert(m.l1);
                        if m.l2 != u32::MAX {
                            l2_counts.insert(m.l2, l2_cur + 1);
                        }
                        accepted.push((m.salt, m.key, m.l1, m.l2));
                        picked_m_sum += m.bottom_m as u64;
                        picked_min_m = picked_min_m.min(m.bottom_m);
                        picked_max_m = picked_max_m.max(m.bottom_m);
                        added_any = true;
                        if accepted.len() >= mine_slots {
                            break;
                        }
                    }
                }
                if !added_any && accepted.len() < mine_slots {
                    cap_l2 += 1;
                } else {
                    cap_l2 += 1;
                }
            }
            let mean_m = picked_m_sum as f64 / accepted.len().max(1) as f64;
            println!(
                "[E1 Walk] Greedy-m mining: count(m=k-1)={}, leaf_min_m={}, selected_m_range=[{}..{}], selected_mean_m={:.2}, unique_L1={}, unique_L2={}",
                bottom_m_counts[MAX_FANOUT - 1],
                leaf_min_m,
                picked_min_m,
                picked_max_m,
                mean_m,
                used_l1.len(),
                l2_counts.len()
            );
        }

        assert_eq!(
            accepted.len(),
            mine_slots,
            "Failed to mine {} disjoint attack slots (got {})",
            mine_slots,
            accepted.len()
        );
        if let Some(p) = attack_out.parent() {
            fs::create_dir_all(p).unwrap();
        }
        let mut w = BufWriter::new(File::create(&attack_out).expect("create attack_out"));
        w.write_all(&(accepted.len() as u64).to_le_bytes()).unwrap();
        for (slt, key, l1, l2) in &accepted {
            w.write_all(&slt.to_le_bytes()).unwrap();
            w.write_all(key).unwrap();
            w.write_all(&l1.to_le_bytes()).unwrap();
            w.write_all(&l2.to_le_bytes()).unwrap();
        }
        w.flush().unwrap();
        println!(
            "[E1 Walk] Mined {} disjoint slots (disjoint_l2={}, unique_L1={}, unique_L2={}) in {:.2}s -> {:?}",
            accepted.len(),
            enforce_disjoint_l2,
            used_l1.len(),
            l2_counts.len(),
            t_m.elapsed().as_secs_f64(),
            attack_out
        );
    }

    let lvl_slice: Vec<String> = (1..=h_meas)
        .map(|h| format!("{}", level_counts[h]))
        .collect();
    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"num_keys\": {},\n  \"max_fanout\": {},\n  \"hMeas\": {},\n  \"phiMeas\": {:.6},\n  \"occA\": {:.6},\n  \"occB\": {:.6},\n  \"occC\": {:.6},\n  \"occD\": {:.6},\n  \"occE\": {:.6},\n  \"occF\": {:.6},\n  \"occG\": {:.6},\n  \"histFull\": {:.6},\n  \"occ_sum\": {:.6},\n  \"piFull_strict\": {:.6},\n  \"piFull_any_fill\": {:.6},\n  \"hist_key_weighted_m31\": {:.6},\n  \"total_internal_nodes\": {},\n  \"bottom_nodes\": {},\n  \"bottom_bins\": {:?},\n  \"n_by_height\": [{}]\n}}\n",
        GIT_COMMIT,
        num_keys,
        MAX_FANOUT,
        h_meas,
        phi,
        occ[0],
        occ[1],
        occ[2],
        occ[3],
        occ[4],
        occ[5],
        occ[6],
        occ[5],
        occ_sum,
        pi_full_strict,
        pi_full_any,
        hist_key_weighted_m31,
        sim.len(),
        bottom_total,
        bins,
        lvl_slice.join(", ")
    );
    fs::write(&out_json, json).expect("write E1 json");

    let theory = [(1usize, 416_667u64), (2, 17_362), (3, 724)];
    let mut csv = String::from("level,measured_nodes,theory_nodes,rel_diff\n");
    for &(lvl, th) in &theory {
        let meas = level_counts[lvl];
        let diff = (meas as f64 - th as f64) / (th as f64);
        csv.push_str(&format!("{},{},{},{:.6}\n", lvl, meas, th, diff));
    }
    fs::write(&out_csv, csv).expect("write level comparison csv");
    println!(
        "[E1 Walk] Complete in {:.2}s: hMeas={}, phiMeas={:.4}, histFull={:.4}, levels=[{}]",
        t0.elapsed().as_secs_f64(),
        h_meas,
        phi,
        occ[5],
        lvl_slice.join(", ")
    );
}

// ============================================================================
// Subcommand: prepare-attack (C6, K4.3 setupFull, K4.6 dirtyL*)
// ============================================================================

fn load_attack_slots(path: &Path) -> Vec<[u8; 32]> {
    let mut r = BufReader::new(File::open(path).expect("open attack bin"));
    let mut u8_buf = [0u8; 8];
    r.read_exact(&mut u8_buf).unwrap();
    let count = u64::from_le_bytes(u8_buf) as usize;
    let mut keys = Vec::with_capacity(count);
    let mut u4_buf = [0u8; 4];
    for _ in 0..count {
        r.read_exact(&mut u8_buf).unwrap();
        let mut k = [0u8; 32];
        r.read_exact(&mut k).unwrap();
        r.read_exact(&mut u4_buf).unwrap();
        r.read_exact(&mut u4_buf).unwrap();
        keys.push(k);
    }
    keys
}

fn leaf_parent_len(tree: &HOTTree<Keccak256Hasher>, key: &[u8; 32]) -> Option<usize> {
    let mut cur = tree.root_id?;
    loop {
        let node = tree.get_node(&cur).ok()??;
        let res = node.search(key);
        match node.children[res.index] {
            NodeRef::Real(cid) if cid.is_internal() => cur = cid,
            NodeRef::Real(_) => return Some(node.len()),
            NodeRef::Temp(_) => return None,
        }
    }
}

fn run_prepare_attack(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut hot_dir_override: Option<PathBuf> = None;
    let mut hot_atk_override: Option<PathBuf> = None;
    let mut hot_only: bool = false;
    let mut probe_only: bool = false;
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut out_json = PathBuf::from("../results/raw/E4/setup_and_dirty.json");
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => {
                ckpt_root = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--hot-dir" => {
                hot_dir_override = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--hot-atk-dir" => {
                hot_atk_override = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--hot-only" => {
                hot_only = true;
                i += 1;
            }
            "--probe-only" => {
                probe_only = true;
                i += 1;
            }
            "--attack-bin" => {
                attack_bin = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--out-json" => {
                out_json = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--cache-mb" => {
                cache_mb = args[i + 1].parse().expect("cache-mb");
                i += 2;
            }
            other => panic!("Unknown flag for prepare-attack: {}", other),
        }
    }

    if let Some(p) = out_json.parent() {
        fs::create_dir_all(p).unwrap();
    }
    let atk_keys = load_attack_slots(&attack_bin);

    // 1) HOT setup checkpoint (or read-only setup_full probe if --probe-only)
    let hot_10m_dir = hot_dir_override.unwrap_or_else(|| ckpt_root.join("hot_k32_10m"));
    let hot_10m_atk_dir = hot_atk_override.unwrap_or_else(|| ckpt_root.join("hot_k32_10m_atk"));
    let (setup_full, new_ver, new_rid) = if probe_only {
        assert!(
            hot_10m_atk_dir.exists(),
            "--probe-only requires existing checkpoint {:?}",
            hot_10m_atk_dir
        );
        let (_n_atk, ver_atk, rid_atk) = load_hot_checkpoint_meta(&hot_10m_atk_dir);
        let tmp_setup = ckpt_root
            .parent()
            .unwrap_or(&ckpt_root)
            .join("tmp")
            .join("setup_probe");
        if let Some(p) = tmp_setup.parent() {
            fs::create_dir_all(p).unwrap();
        }
        clone_rocksdb_checkpoint(&hot_10m_atk_dir, &tmp_setup);
        let sf = {
            let db = open_rocksdb(&tmp_setup, cache_mb);
            let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
            let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
                .with_commit_cache_policy(CommitCachePolicy::All);
            tree.root_id = Some(rid_atk);
            tree.version = ver_atk;
            tree.cost_metrics.enabled.store(false, Ordering::Relaxed);
            let mut full = 0usize;
            for k in &atk_keys {
                if leaf_parent_len(&tree, k) == Some(MAX_FANOUT) {
                    full += 1;
                }
            }
            full as f64 / atk_keys.len().max(1) as f64
        };
        let _ = fs::remove_dir_all(&tmp_setup);
        (sf, ver_atk, rid_atk)
    } else {
        clone_rocksdb_checkpoint(&hot_10m_dir, &hot_10m_atk_dir);
        let (n10, v10, rid10) = load_hot_checkpoint_meta(&hot_10m_dir);
        let db = open_rocksdb(&hot_10m_atk_dir, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::All);
        tree.root_id = Some(rid10);
        tree.version = v10;
        tree.cost_metrics.enabled.store(false, Ordering::Relaxed);
        for k in &atk_keys {
            tree.insert(k, Keccak256Hasher::hash(k).to_vec()).unwrap();
        }
        tree.commit(v10).unwrap();
        db.compact_all().unwrap();
        let rid = tree.root_id.unwrap();
        write_hot_checkpoint_meta(&hot_10m_atk_dir, n10 + atk_keys.len() as u64, tree.version, &rid);

        let mut full = 0usize;
        for k in &atk_keys {
            if leaf_parent_len(&tree, k) == Some(MAX_FANOUT) {
                full += 1;
            }
        }
        let sf = full as f64 / atk_keys.len().max(1) as f64;
        (sf, tree.version, rid)
    };

    // 2) Probe 1 clean MHOT attack unit for dirtyLOne, dirtyLTwo, dirtyLThree + unit sanity check
    let tmp_dirty = ckpt_root
        .parent()
        .unwrap_or(&ckpt_root)
        .join("tmp")
        .join("dirty_probe");
    if let Some(p) = tmp_dirty.parent() {
        fs::create_dir_all(p).unwrap();
    }
    clone_rocksdb_checkpoint(&hot_10m_atk_dir, &tmp_dirty);
    let (dirty_l1, dirty_l2, dirty_l3, probe_b, probe_p) = {
        let db = open_rocksdb(&tmp_dirty, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::All);
        tree.root_id = Some(new_rid);
        tree.version = new_ver;
        tree.cost_metrics.reset();
        tree.cost_metrics.enabled.store(true, Ordering::Relaxed);
        for k in &atk_keys {
            tree.insert(k, vec![0x33u8; 32]).unwrap();
        }
        tree.commit(new_ver).unwrap();
        let snap = tree.cost_metrics.snapshot();
        let u = atk_keys.len() as f64;
        (
            snap.dirty_by_level[1],
            snap.dirty_by_level[2],
            snap.dirty_by_level[3],
            snap.payload_bytes as f64 / u,
            snap.keccak_perms as f64 / u,
        )
    };
    let _ = fs::remove_dir_all(&tmp_dirty);

    // 3) MPT setup checkpoint (skip when --hot-only or --probe-only is set)
    if !hot_only && !probe_only {
        let mpt_10m_dir = ckpt_root.join("mpt_10m");
        let mpt_10m_atk_dir = ckpt_root.join("mpt_10m_atk");
        clone_rocksdb_checkpoint(&mpt_10m_dir, &mpt_10m_atk_dir);
        let (mn10, mv10, mut mroot) = load_mpt_checkpoint_meta(&mpt_10m_dir);
        {
            set_mpt_metrics_enabled(false);
            let db = open_rocksdb(&mpt_10m_atk_dir, cache_mb);
            let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
            let mut jdb = parity_journaldb::new(kv, Algorithm::Archive, 0);
            {
                let hash_db = jdb.as_hash_db_mut();
                let mut trie = TrieDBMut::from_existing(hash_db, &mut mroot).unwrap();
                for k in &atk_keys {
                    trie.insert(k, &Keccak256Hasher::hash(k)).unwrap();
                }
            }
            let mut batch = DBTransaction::new();
            jdb.journal_under(&mut batch, mv10, &epoch_hash(mv10 as usize))
                .unwrap();
            jdb.mark_canonical(&mut batch, mv10, &epoch_hash(mv10 as usize))
                .unwrap();
            jdb.backing().write(batch).unwrap();
            jdb.flush();
            let mut root_batch = DBTransaction::new();
            root_batch.ops.push(DBOp::Insert {
                col: 0,
                key: DBKey::from_slice(&[0u8; 256]),
                value: mroot.as_bytes().to_vec(),
            });
            jdb.backing().write(root_batch).unwrap();
            jdb.flush();
            db.compact_all().unwrap();
            write_mpt_checkpoint_meta(
                &mpt_10m_atk_dir,
                mn10 + atk_keys.len() as u64,
                mv10 + 1,
                mroot,
            );
        }
    }

    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"max_fanout\": {},\n  \"setupFull\": {:.6},\n  \"dirtyLOne\": {},\n  \"dirtyLTwo\": {},\n  \"dirtyLThree\": {},\n  \"probe_bMAdv\": {:.3},\n  \"probe_hMAdv\": {:.3}\n}}\n",
        GIT_COMMIT, MAX_FANOUT, setup_full, dirty_l1, dirty_l2, dirty_l3, probe_b, probe_p
    );
    fs::write(&out_json, &json).expect("write setup_and_dirty.json");
    println!("[PrepareAttack] {}", json.trim());
}

// ============================================================================
// Subcommand: run-e4 (K4.4, K4.5, K4.10, K4.11)
// ============================================================================

#[derive(Clone, Copy, Debug)]
enum Scheme {
    Mpt,
    Mhot,
}

#[derive(Clone, Copy, Debug)]
enum Wk {
    Uniform,
    Attack,
}

fn gen_uniform_writes(
    prng: &mut u64,
    num_keys: u64,
    u: usize,
    prefix16: &[u8; 16],
    unit_tag: u8,
) -> Vec<([u8; 32], [u8; 32])> {
    let mut seen = HashSet::with_capacity(u * 2);
    let mut out = Vec::with_capacity(u);
    while out.len() < u {
        let kid = xorshift64(prng) % num_keys;
        if seen.insert(kid) {
            let key = synthetic_holder_key(prefix16, kid);
            let val = [unit_tag.wrapping_add((kid & 0x7f) as u8).max(1); 32];
            out.push((key, val));
        }
    }
    out
}

fn run_single_hot(
    ckpt_dir: &Path,
    work_dir: &Path,
    atk_keys: &[[u8; 32]],
    wk: Wk,
    round: usize,
    units: usize,
    unit_writes: usize,
    cache_mb: usize,
    raw_unit_file: &mut BufWriter<File>,
) -> (f64, f64, f64, f64, f64, f64, u64, u64, u64, u64) {
    clone_rocksdb_checkpoint(ckpt_dir, work_dir);
    drop_os_page_cache();

    let (num_keys, base_ver, root_id) = load_hot_checkpoint_meta(ckpt_dir);
    let prefix16 = weth_prefix16();
    let db = open_rocksdb(work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
        .with_commit_cache_policy(CommitCachePolicy::All);
    tree.root_id = Some(root_id);
    tree.version = base_ver;
    tree.cost_metrics.enabled.store(false, Ordering::Relaxed);

    let mut prng: u64 = 0x9E37_79B9_7F4A_7C15u64
        ^ ((round as u64) << 32)
        ^ match wk {
            Wk::Uniform => 0x1111,
            Wk::Attack => 0x2222,
        };

    // Pre-generate unit workloads outside timing
    let total_units = 1 + units; // unit 0 is warmup
    let mut batches: Vec<Vec<([u8; 32], [u8; 32])>> = Vec::with_capacity(total_units);
    for u_idx in 0..total_units {
        let tag = ((round * 31 + u_idx + 1) & 0xfe) as u8 | 1;
        let w = match wk {
            Wk::Uniform => gen_uniform_writes(&mut prng, 10_000_000.min(num_keys), unit_writes, &prefix16, tag),
            Wk::Attack => atk_keys
                .iter()
                .take(unit_writes)
                .enumerate()
                .map(|(j, k)| {
                    let mut v = [tag; 32];
                    v[0] = ((j + round + u_idx) & 0xff) as u8 | 1;
                    (*k, v)
                })
                .collect(),
        };
        batches.push(w);
    }

    let mut b_vec = Vec::with_capacity(units);
    let mut p_vec = Vec::with_capacity(units);
    let mut c_vec = Vec::with_capacity(units);
    let mut t_vec = Vec::with_capacity(units);

    for (u_idx, writes) in batches.into_iter().enumerate() {
        let is_warmup = u_idx == 0;
        if u_idx == 1 {
            db.flush_memtables().unwrap();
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
            let u = unit_writes as f64;
            let b_pw = snap.payload_bytes as f64 / u;
            let p_pw = snap.keccak_perms as f64 / u;
            b_vec.push(b_pw);
            p_vec.push(p_pw);
            c_vec.push(commit_ms);
            t_vec.push(total_ms);

            let line = format!(
                "{{\"commit\":\"{}\",\"round\":{},\"scheme\":\"mhot\",\"workload\":\"{:?}\",\"unit\":{},\"writes\":{},\"bytes_per_write\":{:.3},\"perms_per_write\":{:.3},\"commit_ms\":{:.3},\"total_ms\":{:.3}}}\n",
                GIT_COMMIT, round, wk, u_idx, unit_writes, b_pw, p_pw, commit_ms, total_ms
            );
            raw_unit_file.write_all(line.as_bytes()).unwrap();
        }
    }

    db.flush_memtables().unwrap();
    db.wait_for_compactions();
    let st = db.get_and_reset_storage_layer_stats();
    let wa = st.write_amplification();
    let wa_wal = st.write_amplification_with_wal();
    (
        median_f64(&b_vec),
        median_f64(&p_vec),
        median_f64(&c_vec),
        median_f64(&t_vec),
        wa,
        wa_wal,
        st.bytes_written,
        st.flush_write_bytes,
        st.compact_write_bytes,
        st.wal_file_bytes,
    )
}

fn run_single_mpt(
    ckpt_dir: &Path,
    work_dir: &Path,
    atk_keys: &[[u8; 32]],
    wk: Wk,
    round: usize,
    units: usize,
    unit_writes: usize,
    cache_mb: usize,
    raw_unit_file: &mut BufWriter<File>,
) -> (f64, f64, f64, f64, f64, f64, u64, u64, u64, u64) {
    clone_rocksdb_checkpoint(ckpt_dir, work_dir);
    drop_os_page_cache();

    let (num_keys, base_ver, mut root) = load_mpt_checkpoint_meta(ckpt_dir);
    let prefix16 = weth_prefix16();
    let db = open_rocksdb(work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut jdb = parity_journaldb::new(kv, Algorithm::Archive, 0);

    let mut prng: u64 = 0x9E37_79B9_7F4A_7C15u64
        ^ ((round as u64) << 32)
        ^ match wk {
            Wk::Uniform => 0x1111,
            Wk::Attack => 0x2222,
        };

    let total_units = 1 + units;
    let mut batches: Vec<Vec<([u8; 32], [u8; 32])>> = Vec::with_capacity(total_units);
    for u_idx in 0..total_units {
        let tag = ((round * 31 + u_idx + 1) & 0xfe) as u8 | 1;
        let w = match wk {
            Wk::Uniform => gen_uniform_writes(&mut prng, 10_000_000.min(num_keys), unit_writes, &prefix16, tag),
            Wk::Attack => atk_keys
                .iter()
                .take(unit_writes)
                .enumerate()
                .map(|(j, k)| {
                    let mut v = [tag; 32];
                    v[0] = ((j + round + u_idx) & 0xff) as u8 | 1;
                    (*k, v)
                })
                .collect(),
        };
        batches.push(w);
    }

    let mut b_vec = Vec::with_capacity(units);
    let mut p_vec = Vec::with_capacity(units);
    let mut c_vec = Vec::with_capacity(units);

    for (u_idx, writes) in batches.into_iter().enumerate() {
        let is_warmup = u_idx == 0;
        if u_idx == 1 {
            db.flush_memtables().unwrap();
            db.reset_storage_layer_stats();
        }
        reset_mpt_metrics();
        set_mpt_metrics_enabled(!is_warmup);

        let t0 = Instant::now();
        {
            let hash_db = jdb.as_hash_db_mut();
            let mut trie = TrieDBMut::from_existing(hash_db, &mut root).expect("TrieDBMut");
            for (k, v) in &writes {
                trie.insert(k, v).expect("mpt insert");
            }
        }
        set_mpt_metrics_enabled(false);
        let epoch = base_ver as usize + u_idx;
        let mut batch = DBTransaction::new();
        jdb.journal_under(&mut batch, epoch as u64, &epoch_hash(epoch))
            .unwrap();
        jdb.mark_canonical(&mut batch, epoch as u64, &epoch_hash(epoch))
            .unwrap();
        jdb.backing().write(batch).unwrap();
        jdb.flush();
        let commit_ms = t0.elapsed().as_secs_f64() * 1000.0;

        if !is_warmup {
            let (bytes, perms) = snapshot_mpt_metrics();
            let u = unit_writes as f64;
            let b_pw = bytes as f64 / u;
            let p_pw = perms as f64 / u;
            b_vec.push(b_pw);
            p_vec.push(p_pw);
            c_vec.push(commit_ms);

            let line = format!(
                "{{\"commit\":\"{}\",\"round\":{},\"scheme\":\"mpt\",\"workload\":\"{:?}\",\"unit\":{},\"writes\":{},\"bytes_per_write\":{:.3},\"perms_per_write\":{:.3},\"commit_ms\":{:.3},\"total_ms\":{:.3}}}\n",
                GIT_COMMIT, round, wk, u_idx, unit_writes, b_pw, p_pw, commit_ms, commit_ms
            );
            raw_unit_file.write_all(line.as_bytes()).unwrap();
        }
    }

    db.flush_memtables().unwrap();
    db.wait_for_compactions();
    let st = db.get_and_reset_storage_layer_stats();
    let wa = st.write_amplification();
    let wa_wal = st.write_amplification_with_wal();
    let c_med = median_f64(&c_vec);
    (
        median_f64(&b_vec),
        median_f64(&p_vec),
        c_med,
        c_med,
        wa,
        wa_wal,
        st.bytes_written,
        st.flush_write_bytes,
        st.compact_write_bytes,
        st.wal_file_bytes,
    )
}

fn open_out_file(path: &Path, append: bool) -> BufWriter<File> {
    if append {
        BufWriter::new(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .expect("open append jsonl"),
        )
    } else {
        BufWriter::new(File::create(path).expect("create jsonl"))
    }
}

fn run_e4(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut attack_bin = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints/attack_7741_k32_10m.bin");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/e4_run");
    let mut out_dir = PathBuf::from("../results/raw/E4");
    let mut rounds: usize = 10;
    let mut units: usize = 20;
    let mut cache_mb: usize = 2048;
    let mut round_only: Option<usize> = None;
    let mut append = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => {
                ckpt_root = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--attack-bin" => {
                attack_bin = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--work-dir" => {
                work_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--out-dir" => {
                out_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--rounds" => {
                rounds = args[i + 1].parse().expect("rounds");
                i += 2;
            }
            "--units" => {
                units = args[i + 1].parse().expect("units");
                i += 2;
            }
            "--cache-mb" => {
                cache_mb = args[i + 1].parse().expect("cache-mb");
                i += 2;
            }
            "--round-only" => {
                round_only = Some(args[i + 1].parse().expect("round-only"));
                i += 2;
            }
            "--append" => {
                append = true;
                i += 1;
            }
            other => panic!("Unknown flag for run-e4: {}", other),
        }
    }

    fs::create_dir_all(&out_dir).unwrap();
    let atk_keys = load_attack_slots(&attack_bin);
    let mut raw_unit_file = open_out_file(&out_dir.join("e4_units_raw.jsonl"), append);
    let mut round_file = open_out_file(&out_dir.join("e4_rounds_summary.jsonl"), append);

    let configs = [
        (Scheme::Mpt, Wk::Uniform),
        (Scheme::Mpt, Wk::Attack),
        (Scheme::Mhot, Wk::Uniform),
        (Scheme::Mhot, Wk::Attack),
    ];

    let r_start = round_only.unwrap_or(1);
    let r_end = round_only.unwrap_or(rounds);
    for round in r_start..=r_end {
        // Interleaved round-by-round order with deterministic seed = round (Supp S5)
        let mut order = configs.to_vec();
        let mut rng = 0x5EED_0000_0000u64 ^ (round as u64);
        for idx in (1..order.len()).rev() {
            let j = (xorshift64(&mut rng) as usize) % (idx + 1);
            order.swap(idx, j);
        }

        println!("[E4 Round {}/{}] Order: {:?}", round, rounds, order);
        for (scheme, wk) in order {
            let (b, p, c, t_ms, wa, wa_wal, bw, fb, cb, wb) = match (scheme, wk) {
                (Scheme::Mhot, Wk::Uniform) => run_single_hot(
                    &ckpt_root.join("hot_k32_10m"),
                    &work_dir,
                    &atk_keys,
                    wk,
                    round,
                    units,
                    ATTACK_WRITES_DEFAULT,
                    cache_mb,
                    &mut raw_unit_file,
                ),
                (Scheme::Mhot, Wk::Attack) => run_single_hot(
                    &ckpt_root.join("hot_k32_10m_atk"),
                    &work_dir,
                    &atk_keys,
                    wk,
                    round,
                    units,
                    ATTACK_WRITES_DEFAULT,
                    cache_mb,
                    &mut raw_unit_file,
                ),
                (Scheme::Mpt, Wk::Uniform) => run_single_mpt(
                    &ckpt_root.join("mpt_10m"),
                    &work_dir,
                    &atk_keys,
                    wk,
                    round,
                    units,
                    ATTACK_WRITES_DEFAULT,
                    cache_mb,
                    &mut raw_unit_file,
                ),
                (Scheme::Mpt, Wk::Attack) => run_single_mpt(
                    &ckpt_root.join("mpt_10m_atk"),
                    &work_dir,
                    &atk_keys,
                    wk,
                    round,
                    units,
                    ATTACK_WRITES_DEFAULT,
                    cache_mb,
                    &mut raw_unit_file,
                ),
            };
            let sname = match scheme {
                Scheme::Mpt => "mpt",
                Scheme::Mhot => "mhot",
            };
            let wname = match wk {
                Wk::Uniform => "uniform",
                Wk::Attack => "attack",
            };
            let line = format!(
                "{{\"commit\":\"{}\",\"round\":{},\"scheme\":\"{}\",\"workload\":\"{}\",\"bytes_per_write\":{:.3},\"perms_per_write\":{:.3},\"commit_ms\":{:.3},\"total_ms\":{:.3},\"wa\":{:.4},\"wa_with_wal\":{:.4},\"bytes_written\":{},\"flush_write_bytes\":{},\"compact_write_bytes\":{},\"wal_file_bytes\":{}}}\n",
                GIT_COMMIT, round, sname, wname, b, p, c, t_ms, wa, wa_wal, bw, fb, cb, wb
            );
            round_file.write_all(line.as_bytes()).unwrap();
            println!(
                "  -> r={:2} {:4} {:7}: b={:.1} B/w, h={:.2} perms/w, c={:.2} ms, total={:.2} ms, wa={:.3} (with_wal={:.3})",
                round, sname, wname, b, p, c, t_ms, wa, wa_wal
            );
        }
        round_file.flush().unwrap();
        raw_unit_file.flush().unwrap();
    }
    let _ = fs::remove_dir_all(&work_dir);
}

// ============================================================================
// Subcommand: audit-single-write (VĐ-03 hand audit MPT vs MHOT on 1M state)
// ============================================================================

fn run_audit_single_write(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/audit_sw");
    let mut out_json = PathBuf::from("../results/raw/E4/audit_single_write.json");
    let mut cache_mb: usize = 512;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().unwrap(); i += 2; }
            other => panic!("Unknown flag for audit-single-write: {}", other),
        }
    }
    if let Some(p) = out_json.parent() { fs::create_dir_all(p).unwrap(); }
    let prefix16 = weth_prefix16();
    let target_key = synthetic_holder_key(&prefix16, 42);
    let new_val = [0xABu8; 32];

    // 1) MPT single existing-key write audit
    let mpt_work = work_dir.join("mpt");
    clone_rocksdb_checkpoint(&ckpt_root.join("mpt_1m"), &mpt_work);
    let (mpt_nodes_json, mpt_manual_b, mpt_manual_p, mpt_ctr_b, mpt_ctr_p) = {
        let (_n, mv, mut mroot) = load_mpt_checkpoint_meta(&ckpt_root.join("mpt_1m"));
        let db = open_rocksdb(&mpt_work, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut jdb = parity_journaldb::new(kv, Algorithm::Archive, 0);

        reset_mpt_metrics();
        set_mpt_trace_enabled(true);
        set_mpt_metrics_enabled(true);
        {
            let hash_db = jdb.as_hash_db_mut();
            let mut trie = TrieDBMut::from_existing(hash_db, &mut mroot).unwrap();
            trie.insert(&target_key, &new_val).unwrap();
        }
        set_mpt_metrics_enabled(false);
        set_mpt_trace_enabled(false);
        let traced = take_mpt_trace_nodes();
        let (ctr_b, ctr_p) = snapshot_mpt_metrics();

        let mut batch = DBTransaction::new();
        jdb.journal_under(&mut batch, mv, &epoch_hash(mv as usize)).unwrap();
        jdb.mark_canonical(&mut batch, mv, &epoch_hash(mv as usize)).unwrap();
        let _ = batch;

        let mut manual_b = 0u64;
        let mut manual_p = 0u64;
        let mut node_entries = Vec::new();
        for (idx, raw) in traced.iter().enumerate() {
            let rlp_len = raw.len() as u64;
            let moved = 3 * rlp_len;
            let perms = (rlp_len + 136) / 136;
            manual_b += moved;
            manual_p += perms;
            let kind = match decode_node(raw) {
                Ok(MPTNode::Empty) => "Empty",
                Ok(MPTNode::Leaf { .. }) => "Leaf",
                Ok(MPTNode::Extension { .. }) => "Extension",
                Ok(MPTNode::Branch { .. }) => "Branch",
                Err(_) => "Invalid",
            };
            node_entries.push(format!(
                "{{\"idx\":{},\"kind\":\"{}\",\"rlp_len\":{},\"moved_bytes_3x\":{},\"perms\":{}}}",
                idx, kind, rlp_len, moved, perms
            ));
        }
        assert_eq!(manual_b, ctr_b, "MPT manual bytes != counter bytes");
        assert_eq!(manual_p, ctr_p, "MPT manual perms != counter perms");
        println!(
            "[AuditSingleWrite MPT] {} hashed nodes, manual={} B / {} perms == counter={} B / {} perms",
            traced.len(), manual_b, manual_p, ctr_b, ctr_p
        );
        (node_entries.join(", "), manual_b, manual_p, ctr_b, ctr_p)
    };

    // 2) MHOT single existing-key write audit on 1M state
    let hot_work = work_dir.join("hot");
    clone_rocksdb_checkpoint(&ckpt_root.join("hot_k32_1m"), &hot_work);
    let (hot_nodes_json, hot_manual_b, hot_manual_p, hot_ctr_b, hot_ctr_p) = {
        let (_n, hv, hrid) = load_hot_checkpoint_meta(&ckpt_root.join("hot_k32_1m"));
        let db = open_rocksdb(&hot_work, cache_mb);
        let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
        let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::All);
        tree.root_id = Some(hrid);
        tree.version = hv;

        // Walk path before write to capture (height, m) of every node along the path
        let mut path_info: Vec<(u8, usize)> = Vec::new();
        {
            let mut cur = hrid;
            loop {
                let n = tree.get_node(&cur).unwrap().unwrap();
                path_info.push((n.height, n.len()));
                let res = n.search(&target_key);
                match n.children[res.index] {
                    NodeRef::Real(cid) if cid.is_internal() => cur = cid,
                    _ => break,
                }
            }
        }
        path_info.reverse(); // bottom-to-top, matching commit order

        tree.cost_metrics.reset();
        tree.cost_metrics.enabled.store(true, Ordering::Relaxed);
        tree.insert(&target_key, new_val.to_vec()).unwrap();
        tree.commit(hv).unwrap();
        let snap = tree.cost_metrics.snapshot();

        let mut manual_b = 0u64;
        let mut manual_p = 0u64;
        let mut entries = Vec::new();
        let spk_stride = std::mem::size_of::<persistent_hot::node::PartialKey>();
        for (h, m) in &path_info {
            let bm = 80 + 48 * (*m as u64);
            let moved = 3 * bm;
            let cmr_p = (m.next_power_of_two() - 1) as u64;
            let content_len = 64 + (spk_stride + 4) * (*m);
            let cont_p = ((content_len as u64) + 136) / 136;
            let perms = cmr_p + cont_p;
            manual_b += moved;
            manual_p += perms;
            entries.push(format!(
                "{{\"height\":{},\"m\":{},\"B_m\":{},\"moved_bytes_3x\":{},\"cmr_perms\":{},\"content_perms\":{},\"total_perms\":{}}}",
                h, m, bm, moved, cmr_p, cont_p, perms
            ));
        }
        assert_eq!(manual_b, snap.payload_bytes, "MHOT manual bytes != counter bytes");
        assert_eq!(manual_p, snap.keccak_perms, "MHOT manual perms != counter perms");
        println!(
            "[AuditSingleWrite MHOT] {} dirty nodes, manual={} B / {} perms == counter={} B / {} perms",
            path_info.len(), manual_b, manual_p, snap.payload_bytes, snap.keccak_perms
        );
        (entries.join(", "), manual_b, manual_p, snap.payload_bytes, snap.keccak_perms)
    };
    let _ = fs::remove_dir_all(&work_dir);

    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"mpt\": {{\"nodes\": [{}], \"manual_bytes\": {}, \"manual_perms\": {}, \"counter_bytes\": {}, \"counter_perms\": {}}},\n  \"mhot\": {{\"nodes\": [{}], \"manual_bytes\": {}, \"manual_perms\": {}, \"counter_bytes\": {}, \"counter_perms\": {}}}\n}}\n",
        GIT_COMMIT, mpt_nodes_json, mpt_manual_b, mpt_manual_p, mpt_ctr_b, mpt_ctr_p, hot_nodes_json, hot_manual_b, hot_manual_p, hot_ctr_b, hot_ctr_p
    );
    fs::write(&out_json, json).unwrap();
}

// ============================================================================
// Subcommand: run-linearity (K5.1: 0.5x, 1x, 2x writes across all schemes, warm)
// ============================================================================

fn run_single_hot_warm_linearity(
    ckpt_dir: &Path,
    work_dir: &Path,
    round: usize,
    units: usize,
    unit_writes: usize,
    cache_mb: usize,
) -> f64 {
    clone_rocksdb_checkpoint(ckpt_dir, work_dir);
    let (num_keys, base_ver, root_id) = load_hot_checkpoint_meta(ckpt_dir);
    let prefix16 = weth_prefix16();
    let db = open_rocksdb(work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut tree = HOTTree::<Keccak256Hasher>::with_mode(kv, 0, HashingMode::Deferred)
        .with_commit_cache_policy(CommitCachePolicy::All);
    #[cfg(feature = "d3")]
    {
        tree = tree.with_chain_limit(8);
    }
    tree.root_id = Some(root_id);
    tree.version = base_ver;
    tree.cost_metrics.enabled.store(false, Ordering::Relaxed);

    // Warm full working set / internal nodes before timing 0.5x, 1x, 2x units
    let warmup_units = 20usize;
    let total_units = warmup_units + units;
    let mut prng: u64 = 0x9E37_79B9_7F4A_7C15u64 ^ ((round as u64) << 32) ^ 0x4444;
    let mut batches: Vec<Vec<([u8; 32], [u8; 32])>> = Vec::with_capacity(total_units);
    for u_idx in 0..total_units {
        let tag = ((round * 31 + u_idx + 1) & 0xfe) as u8 | 1;
        batches.push(gen_uniform_writes(&mut prng, 10_000_000.min(num_keys), unit_writes, &prefix16, tag));
    }

    let mut c_vec = Vec::with_capacity(units);
    for (u_idx, writes) in batches.into_iter().enumerate() {
        for (k, v) in writes {
            tree.insert(&k, v.to_vec()).expect("insert ok");
        }
        let tc = Instant::now();
        tree.commit(base_ver + u_idx as u64).expect("commit ok");
        let cms = tc.elapsed().as_secs_f64() * 1000.0;
        if u_idx >= warmup_units {
            c_vec.push(cms);
        }
    }
    #[cfg(feature = "d3")]
    tree.wait_consolidation();
    median_f64(&c_vec)
}

fn run_single_mpt_warm_linearity(
    ckpt_dir: &Path,
    work_dir: &Path,
    round: usize,
    units: usize,
    unit_writes: usize,
    cache_mb: usize,
) -> f64 {
    clone_rocksdb_checkpoint(ckpt_dir, work_dir);
    let (num_keys, base_ver, mut root) = load_mpt_checkpoint_meta(ckpt_dir);
    let prefix16 = weth_prefix16();
    let db = open_rocksdb(work_dir, cache_mb);
    let kv: Arc<dyn KeyValueDB> = Arc::clone(&db) as Arc<dyn KeyValueDB>;
    let mut jdb = parity_journaldb::new(kv, Algorithm::Archive, 0);
    set_mpt_metrics_enabled(false);

    let warmup_units = 20usize;
    let total_units = warmup_units + units;
    let mut prng: u64 = 0x9E37_79B9_7F4A_7C15u64 ^ ((round as u64) << 32) ^ 0x4444;
    let mut batches: Vec<Vec<([u8; 32], [u8; 32])>> = Vec::with_capacity(total_units);
    for u_idx in 0..total_units {
        let tag = ((round * 31 + u_idx + 1) & 0xfe) as u8 | 1;
        batches.push(gen_uniform_writes(&mut prng, 10_000_000.min(num_keys), unit_writes, &prefix16, tag));
    }

    let mut c_vec = Vec::with_capacity(units);
    for (u_idx, writes) in batches.into_iter().enumerate() {
        let t0 = Instant::now();
        {
            let hash_db = jdb.as_hash_db_mut();
            let mut trie = TrieDBMut::from_existing(hash_db, &mut root).expect("TrieDBMut");
            for (k, v) in &writes {
                trie.insert(k, v).expect("mpt insert");
            }
        }
        let epoch = base_ver as usize + u_idx;
        let mut batch = DBTransaction::new();
        jdb.journal_under(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
        jdb.mark_canonical(&mut batch, epoch as u64, &epoch_hash(epoch)).unwrap();
        jdb.backing().write(batch).unwrap();
        jdb.flush();
        let cms = t0.elapsed().as_secs_f64() * 1000.0;
        if u_idx >= warmup_units {
            c_vec.push(cms);
        }
    }
    median_f64(&c_vec)
}

fn run_linearity(args: &[String]) {
    let mut ckpt_root = PathBuf::from("/home/unean/kiet_nhot_work/checkpoints");
    let mut work_dir = PathBuf::from("/home/unean/kiet_nhot_work/tmp/lin_run");
    let mut out_json = PathBuf::from("../results/raw/E4/linearity.json");
    let mut mode = String::from("mhot_mpt"); // mhot_mpt | nhot
    let mut rounds: usize = 5;
    let mut units: usize = 10;
    let mut cache_mb: usize = 2048;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ckpt-root" => { ckpt_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--work-dir" => { work_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--out-json" => { out_json = PathBuf::from(&args[i + 1]); i += 2; }
            "--mode" => { mode = args[i + 1].clone(); i += 2; }
            "--rounds" => { rounds = args[i + 1].parse().expect("rounds"); i += 2; }
            "--units" => { units = args[i + 1].parse().expect("units"); i += 2; }
            "--cache-mb" => { cache_mb = args[i + 1].parse().expect("cache-mb"); i += 2; }
            other => panic!("Unknown flag for run-linearity: {}", other),
        }
    }

    if let Some(p) = out_json.parent() {
        fs::create_dir_all(p).unwrap();
    }
    let scales = [
        ("0.5x", ATTACK_WRITES_DEFAULT / 2),
        ("1x", ATTACK_WRITES_DEFAULT),
        ("2x", ATTACK_WRITES_DEFAULT * 2),
    ];

    let dev = |arr: &[f64]| -> f64 {
        let d_half = (arr[0] / (0.5 * arr[1]) - 1.0).abs();
        let d_two = (arr[2] / (2.0 * arr[1]) - 1.0).abs();
        d_half.max(d_two)
    };

    if mode == "nhot" {
        let mut nhot_c = Vec::new();
        for (idx, (label, u)) in scales.iter().enumerate() {
            let mut rvals = Vec::with_capacity(rounds);
            for r in 1..=rounds {
                rvals.push(run_single_hot_warm_linearity(
                    &ckpt_root.join("hot_k32_10m"),
                    &work_dir,
                    100 + r * 10 + idx,
                    units,
                    *u,
                    cache_mb,
                ));
            }
            let cn = median_f64(&rvals);
            println!("[Linearity N-HOT {} u={}] c={:.3} ms", label, u, cn);
            nhot_c.push(cn);
        }
        let _ = fs::remove_dir_all(&work_dir);
        let lin_n = dev(&nhot_c);
        let json = format!(
            "{{\n  \"commit\": \"{}\",\n  \"u_values\": [{}, {}, {}],\n  \"nhot_commit_ms\": [{:.3}, {:.3}, {:.3}],\n  \"linDev_nhot\": {:.6}\n}}\n",
            GIT_COMMIT, scales[0].1, scales[1].1, scales[2].1, nhot_c[0], nhot_c[1], nhot_c[2], lin_n
        );
        fs::write(&out_json, json).expect("write linearity_nhot.json");
        return;
    }

    let mut mhot_c = Vec::new();
    let mut mpt_c = Vec::new();
    for (idx, (label, u)) in scales.iter().enumerate() {
        let mut mvals = Vec::with_capacity(rounds);
        let mut pvals = Vec::with_capacity(rounds);
        for r in 1..=rounds {
            mvals.push(run_single_hot_warm_linearity(
                &ckpt_root.join("hot_k32_10m"),
                &work_dir,
                100 + r * 10 + idx,
                units,
                *u,
                cache_mb,
            ));
            pvals.push(run_single_mpt_warm_linearity(
                &ckpt_root.join("mpt_10m"),
                &work_dir,
                100 + r * 10 + idx,
                units,
                *u,
                cache_mb,
            ));
        }
        let cm = median_f64(&mvals);
        let cp = median_f64(&pvals);
        println!("[Linearity {} u={}] mhot_c={:.3} ms, mpt_c={:.3} ms", label, u, cm, cp);
        mhot_c.push(cm);
        mpt_c.push(cp);
    }
    let _ = fs::remove_dir_all(&work_dir);

    let lin_mhot = dev(&mhot_c);
    let lin_mpt = dev(&mpt_c);
    let lin_max = lin_mhot.max(lin_mpt);

    let json = format!(
        "{{\n  \"commit\": \"{}\",\n  \"u_values\": [{}, {}, {}],\n  \"mhot_commit_ms\": [{:.3}, {:.3}, {:.3}],\n  \"mpt_commit_ms\": [{:.3}, {:.3}, {:.3}],\n  \"linDev_mhot\": {:.6},\n  \"linDev_mpt\": {:.6},\n  \"linDev\": {:.6}\n}}\n",
        GIT_COMMIT,
        scales[0].1, scales[1].1, scales[2].1,
        mhot_c[0], mhot_c[1], mhot_c[2],
        mpt_c[0], mpt_c[1], mpt_c[2],
        lin_mhot, lin_mpt, lin_max
    );
    fs::write(&out_json, json).expect("write linearity.json");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: nhot-eval <build-checkpoint|e1-walk|prepare-attack|run-e4|run-linearity> [options]");
        std::process::exit(1);
    }
    match args[1].as_str() {
        "build-checkpoint" => run_build_checkpoint(&args[2..]),
        "e1-walk" => run_e1_walk(&args[2..]),
        "prepare-attack" => run_prepare_attack(&args[2..]),
        "audit-single-write" => run_audit_single_write(&args[2..]),
        "run-e4" => run_e4(&args[2..]),
        "run-linearity" => run_linearity(&args[2..]),
        "e3-simrate" => nhot_suites::run_e3_simrate(&args[2..]),
        "e2-profile" => nhot_suites::run_e2_profile(&args[2..]),
        "verify-equiv" => nhot_suites::run_verify_equiv(&args[2..]),
        "run-hot-only" => nhot_suites::run_hot_only(&args[2..]),
        "run-mpt-trace" => nhot_suites::run_mpt_trace(&args[2..]),
        "run-throughput" => nhot_suites::run_throughput(&args[2..]),
        "run-storm" => nhot_suites::run_storm(&args[2..]),
        "build-trace-ckpts" => nhot_suites::run_build_trace_ckpts(&args[2..]),
        "run-stillfull" => nhot_suites::run_stillfull(&args[2..]),
        "run-fig5" => nhot_suites::run_fig5(&args[2..]),
        "run-e7-l" => nhot_suites::run_e7_l(&args[2..]),
        "run-e7-misc" => nhot_suites::run_e7_misc(&args[2..]),
        "run-phase-profile" => nhot_suites::run_phase_profile(&args[2..]),
        other => {
            eprintln!("Unknown subcommand: {}", other);
            std::process::exit(1);
        }
    }
}
