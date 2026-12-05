use authdb_evm_bench::block_meta::{
    deserialize_file, serialize_file, BlockMetaAux, UncleInfo,
};
use authdb_evm_bench::types::B256;
use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;
use structopt::StructOpt;

#[derive(StructOpt, Debug)]
#[structopt(name = "block-meta-aux")]
struct Opts {
    #[structopt(long, default_value = "/home/ubuntu/sipeng/bench_mainnet_13m_data")]
    bench_dir: PathBuf,
    #[structopt(long, env = "ALCHEMY_URL")]
    rpc_url: String,
    #[structopt(long, default_value = "12999744")]
    start: u64,
    #[structopt(long, default_value = "13009999")]
    end: u64,
    #[structopt(long, default_value = "4")]
    threads: u64,
    #[structopt(long, default_value = "1000")]
    backoff_base_ms: u64,
    #[structopt(long, default_value = "8")]
    max_retries: u32,
    #[structopt(long, default_value = "30")]
    consecutive_failure_abort: u32,
}

fn main() {
    tracing_subscriber::fmt().json().init();
    let opts: Opts = Opts::from_args();

    if !opts.bench_dir.exists() {
        std::fs::create_dir_all(&opts.bench_dir).expect("create bench_dir");
    }

    let out_path = opts.bench_dir.join("block_meta_aux.bin");
    let err_path = opts.bench_dir.join("block_meta_aux_errors.log");

    // Load existing v2 entries if present. A v1 file at this path will fail
    // deserialization via `deserialize_file` (VersionMismatch); we then treat
    // the file as absent — user wanted to regenerate anyway.
    let existing: Vec<(u64, BlockMetaAux)> = if out_path.exists() {
        let mut f = File::open(&out_path).expect("read existing");
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).unwrap();
        match deserialize_file(&buf) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "existing block_meta_aux.bin not v2 — starting fresh");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let have: std::collections::HashSet<u64> = existing.iter().map(|(n, _)| *n).collect();
    let missing: Vec<u64> = (opts.start..=opts.end).filter(|n| !have.contains(n)).collect();
    let total_existing = existing.len();
    let total_missing = missing.len();

    tracing::info!(
        total_existing,
        total_missing,
        start = opts.start,
        end = opts.end,
        threads = opts.threads,
        "starting aux fetch"
    );

    let client = Arc::new(
        Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap(),
    );
    let err_file = Arc::new(Mutex::new(
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&err_path)
            .unwrap(),
    ));
    let results: Arc<Mutex<Vec<(u64, BlockMetaAux)>>> = Arc::new(Mutex::new(existing));
    let consecutive_failures = Arc::new(Mutex::new(0u32));

    // Partition missing blocks round-robin across threads so retry storms
    // are spread out over the range.
    let threads = opts.threads.max(1) as usize;
    std::thread::scope(|s| {
        for tid in 0..threads {
            let my_blocks: Vec<u64> = missing
                .iter()
                .enumerate()
                .filter_map(|(i, n)| (i % threads == tid).then_some(*n))
                .collect();
            let client = Arc::clone(&client);
            let results = Arc::clone(&results);
            let err_file = Arc::clone(&err_file);
            let consecutive_failures = Arc::clone(&consecutive_failures);
            let rpc_url = opts.rpc_url.clone();
            let out_path = out_path.clone();
            let backoff_base_ms = opts.backoff_base_ms;
            let max_retries = opts.max_retries;
            let abort_after = opts.consecutive_failure_abort;

            s.spawn(move || {
                for block_n in my_blocks {
                    match fetch_block_meta(
                        &client,
                        &rpc_url,
                        block_n,
                        backoff_base_ms,
                        max_retries,
                    ) {
                        Ok(aux) => {
                            let mut guard = results.lock().unwrap();
                            guard.push((block_n, aux));
                            let count = guard.len();
                            *consecutive_failures.lock().unwrap() = 0;
                            if count % 500 == 0 {
                                tracing::info!(count, "progress");
                                atomic_write(&out_path, &guard);
                            }
                        }
                        Err(e) => {
                            let mut fails = consecutive_failures.lock().unwrap();
                            *fails += 1;
                            let cur = *fails;
                            drop(fails);
                            let mut ef = err_file.lock().unwrap();
                            writeln!(ef, "{block_n}\t{e}").ok();
                            drop(ef);
                            if cur >= abort_after {
                                tracing::error!(
                                    block_n,
                                    consecutive = cur,
                                    "aborting after consecutive failures"
                                );
                                atomic_write(&out_path, &results.lock().unwrap());
                                std::process::exit(1);
                            }
                        }
                    }
                }
            });
        }
    });

    let mut final_list = results.lock().unwrap().clone();
    final_list.sort_by_key(|(n, _)| *n);
    atomic_write(&out_path, &final_list);
    tracing::info!(count = final_list.len(), "done");
}

/// Fetch canonical block metadata AND per-uncle miner/depth data. Returns a
/// `BlockMetaAux` with `uncles` populated. The canonical call already returns
/// the list of uncle hashes; for each we issue one additional RPC to obtain
/// the uncle header's `miner` and `number`.
fn fetch_block_meta(
    client: &Client,
    url: &str,
    n: u64,
    backoff_ms: u64,
    max_retries: u32,
) -> Result<BlockMetaAux, String> {
    let hex_n = format!("0x{:x}", n);
    let (hash, gas_used, uncle_count) =
        rpc_get_block_by_number(client, url, &hex_n, backoff_ms, max_retries)?;

    let mut uncles = Vec::with_capacity(uncle_count);
    for i in 0..uncle_count {
        let uncle = rpc_get_uncle_by_index(
            client,
            url,
            &hex_n,
            i,
            n,
            backoff_ms,
            max_retries,
        )?;
        uncles.push(uncle);
    }

    Ok(BlockMetaAux { hash, gas_used, uncles })
}

fn rpc_get_block_by_number(
    client: &Client,
    url: &str,
    hex_n: &str,
    backoff_ms: u64,
    max_retries: u32,
) -> Result<(B256, u64, usize), String> {
    for attempt in 0..=max_retries {
        let req = json!({
            "jsonrpc": "2.0", "id": 1,
            "method": "eth_getBlockByNumber",
            "params": [hex_n, false]
        });
        match client.post(url).json(&req).send() {
            Ok(resp) => {
                let body: Value = match resp.json() {
                    Ok(b) => b,
                    Err(e) => {
                        tracing::warn!(?e, "bad json");
                        sleep(backoff(attempt, backoff_ms));
                        continue;
                    }
                };
                if let Some(err) = body.get("error") {
                    let msg = err.to_string();
                    if msg.contains("compute units") || msg.contains("rate") {
                        sleep(backoff(attempt, backoff_ms));
                        continue;
                    }
                    return Err(format!("rpc error: {msg}"));
                }
                let r = body.get("result").ok_or_else(|| "no result".to_string())?;
                let hash_hex = r.get("hash").and_then(|v| v.as_str()).ok_or_else(|| "no hash".to_string())?;
                let gas_used_hex = r.get("gasUsed").and_then(|v| v.as_str()).ok_or_else(|| "no gasUsed".to_string())?;
                let uncle_arr = r.get("uncles").and_then(|v| v.as_array());
                let uncle_count = uncle_arr.map(|a| a.len()).unwrap_or(0);
                let hash = parse_b256(hash_hex)?;
                let gas_used = parse_u64_hex(gas_used_hex)?;
                return Ok((hash, gas_used, uncle_count));
            }
            Err(e) => {
                tracing::warn!(?e, attempt, "http error; backing off");
                sleep(backoff(attempt, backoff_ms));
            }
        }
    }
    Err("max_retries exhausted (getBlockByNumber)".to_string())
}

fn rpc_get_uncle_by_index(
    client: &Client,
    url: &str,
    hex_n: &str,
    index: usize,
    canonical_n: u64,
    backoff_ms: u64,
    max_retries: u32,
) -> Result<UncleInfo, String> {
    let hex_i = format!("0x{:x}", index);
    for attempt in 0..=max_retries {
        let req = json!({
            "jsonrpc": "2.0", "id": 1,
            "method": "eth_getUncleByBlockNumberAndIndex",
            "params": [hex_n, hex_i],
        });
        match client.post(url).json(&req).send() {
            Ok(resp) => {
                let body: Value = match resp.json() {
                    Ok(b) => b,
                    Err(e) => {
                        tracing::warn!(?e, "bad json (uncle)");
                        sleep(backoff(attempt, backoff_ms));
                        continue;
                    }
                };
                if let Some(err) = body.get("error") {
                    let msg = err.to_string();
                    if msg.contains("compute units") || msg.contains("rate") {
                        sleep(backoff(attempt, backoff_ms));
                        continue;
                    }
                    return Err(format!("rpc error (uncle): {msg}"));
                }
                let r = body.get("result").ok_or_else(|| "no uncle result".to_string())?;
                let miner_hex = r
                    .get("miner")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "no uncle miner".to_string())?;
                let number_hex = r
                    .get("number")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "no uncle number".to_string())?;
                let miner = parse_address(miner_hex)?;
                let uncle_n = parse_u64_hex(number_hex)?;
                if uncle_n >= canonical_n {
                    return Err(format!(
                        "uncle_n {uncle_n} >= canonical {canonical_n} (unexpected)"
                    ));
                }
                let depth_u64 = canonical_n - uncle_n;
                if !(1..=6).contains(&depth_u64) {
                    return Err(format!(
                        "uncle depth {depth_u64} outside valid 1..=6 window"
                    ));
                }
                return Ok(UncleInfo { miner, depth: depth_u64 as u8 });
            }
            Err(e) => {
                tracing::warn!(?e, attempt, "http error (uncle); backing off");
                sleep(backoff(attempt, backoff_ms));
            }
        }
    }
    Err("max_retries exhausted (getUncleByBlockNumberAndIndex)".to_string())
}

fn backoff(attempt: u32, base_ms: u64) -> Duration {
    Duration::from_millis(base_ms * 2u64.pow(attempt.min(6)))
}

fn parse_b256(hex: &str) -> Result<B256, String> {
    let hex = hex.strip_prefix("0x").unwrap_or(hex);
    let bytes = hex::decode(hex).map_err(|e| format!("hex decode: {e}"))?;
    if bytes.len() != 32 {
        return Err(format!("wrong b256 len: {}", bytes.len()));
    }
    let mut a = [0u8; 32];
    a.copy_from_slice(&bytes);
    Ok(a)
}

fn parse_address(hex: &str) -> Result<[u8; 20], String> {
    let hex = hex.strip_prefix("0x").unwrap_or(hex);
    let bytes = hex::decode(hex).map_err(|e| format!("hex decode addr: {e}"))?;
    if bytes.len() != 20 {
        return Err(format!("wrong addr len: {}", bytes.len()));
    }
    let mut a = [0u8; 20];
    a.copy_from_slice(&bytes);
    Ok(a)
}

fn parse_u64_hex(hex: &str) -> Result<u64, String> {
    let hex = hex.strip_prefix("0x").unwrap_or(hex);
    u64::from_str_radix(hex, 16).map_err(|e| format!("u64 hex: {e}"))
}

fn atomic_write(path: &Path, list: &[(u64, BlockMetaAux)]) {
    let mut sorted = list.to_vec();
    sorted.sort_by_key(|(n, _)| *n);
    let bytes = serialize_file(&sorted).expect("serialize aux");
    let tmp = path.with_extension("bin.tmp");
    {
        let mut f = File::create(&tmp).unwrap();
        f.write_all(&bytes).unwrap();
        f.sync_all().unwrap();
    }
    std::fs::rename(&tmp, path).unwrap();
}
