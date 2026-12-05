# authdb-evm-bench

End-to-end benchmark: revm EVM execution → AuthDB commit, over real Ethereum
mainnet blocks 13000000..=13009999.

Consumes the dataset produced by `tools/mainnet-exporter` (Sub-project A,
schema_version=1) plus a small side-dataset `block_meta_aux.bin` for
BLOCKHASH + mainnet gas_used.

Compares HOT (blake3 deferred) vs MPT backends under identical workload.

## Runbook

### 1. One-time: pull block_meta_aux.bin from Alchemy (~5-10 min, ~300k CU)

```bash
cd authenticated-storage-benchmarks
export ALCHEMY_URL="https://eth-mainnet.g.alchemy.com/v2/<YOUR_KEY>"
cargo run --release --features aux -p authdb-evm-bench --bin block-meta-aux -- \
    --bench-dir /home/ubuntu/sipeng/bench_mainnet_13m_data
```

Produces `<bench-dir>/block_meta_aux.bin` (~400 KB).

### 2. Run HOT benchmark

```bash
cd authenticated-storage-benchmarks
export CXXFLAGS="-include cstdint -Wno-error=array-bounds"
cargo run --release -p authdb-evm-bench --bin bench -- \
    --backend HOT --hash-algo blake3 \
    --bench-dir /home/ubuntu/sipeng/bench_mainnet_13m_data \
    --output-dir ./reports \
    --report-every 100
```

Produces:
- `./reports/report_HOT.csv` (per-block rows; flushed each row, `tail -f`-friendly)
- `./reports/summary_HOT.json` (aggregates + run metadata)

### 3. Run MPT benchmark (same bench-dir, different backend)

```bash
cargo run --release -p authdb-evm-bench --bin bench -- \
    --backend MPT \
    --bench-dir /home/ubuntu/sipeng/bench_mainnet_13m_data \
    --output-dir ./reports
```

Produces:
- `./reports/report_MPT.csv`
- `./reports/summary_MPT.json`

### 4. Compare

The CSVs share the same columns (`block_n`, `tx_count`, `warmup_ms`,
`exec_ms`, `commit_ms`, `gas_used`, `mainnet_gas_used`, `tx_failures`,
`gets`, `sets`, `kvdb_reads`, `kvdb_writes`), so you can diff/overlay with
any plotting tool.

Summary JSONs contain mean/p50/p90/p99 exec and commit ms, Mgas/s, and
read/write amplification — a single-glance comparison.

## Semantics

- **Not a state-root parity benchmark.** Keys are domain-separated blake3;
  MPT backend's computed root does not match mainnet stateRoot.
- **Pre-Merge spec (LONDON)**: `BlockEnv.difficulty = header.prevrandao`
  (A stores difficulty as prevrandao per pre-Merge convention).
- **No resume**: each run wipes `--db-dir` and starts from scratch.
- **Warmup**: per-block fill-in of missing prestate entries (untimed,
  bypasses adapter counters).

## Scope

- v1: HOT + MPT, interpreter-only.
- v2 (future): revmc JIT, LVMT/Rain/AMT/LMPTS/RAW baselines, larger block
  range.

## Known caveats

- `block_hash(n)` for n not in `[start-256..=end]` returns `B256::ZERO`
  with a warn-once log; contracts that consult BLOCKHASH for very old
  blocks get wrong (zero) values.
- Selfdestruct + revive: stale storage slot values remain in AuthDB after
  a tombstone write (flat KV has no range-delete). revm's per-tx cache
  masks the anomaly inside the same tx; cross-block revive is a rare edge
  case documented as "acceptable for v1 perf benchmark".

## Exit codes

| Code | Meaning                                                                  |
|------|--------------------------------------------------------------------------|
| 0    | Run completed; CSV + `summary_*.json` written.                           |
| 2    | Manifest guard failed (`manifest.json` missing, malformed, or schema / chain_id mismatch — rerun `mainnet-exporter`). |
| 3    | `block_meta_aux.bin` guard failed (file missing, unreadable, or does not cover `[start..=end]` — rerun `block-meta-aux`). |
| 4    | Driver error during block loop (load / execute / commit failure).        |
| 5    | Summary write error (cannot open / write `summary_*.json`).              |
| 6    | `--db-dir` safety check failed (equals or contains `--bench-dir`). Refuses to wipe to protect the dataset. |

## Debugging

- `RUST_LOG=authdb_evm_bench=debug cargo run ...` for verbose logs.
- CSV rows are flushed per block; `tail -f reports/report_HOT.csv` to
  watch live progress.
- Crash recovery: remove `--db-dir` and `reports/report_*.csv`, rerun.
