# N-HOT / MHOT Keccak-256 Experimental Log (`exp/e1-e8-keccak`)

- **Machine**: `ryzen7-h260-wsl2` (AMD Ryzen 7 H 260, 16 logical CPUs, 27 GiB RAM, WSL2 Ubuntu ext4 `/home/unean/kiet_nhot_work`)
- **Hash**: Ethereum Keccak-256 ONLY (`Keccak256("") = c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470`)
- **Provenance Rule (`VĐ-05`)**: Every raw artifact and emitted JSONL record must embed its live `git rev-parse --short HEAD` (`COMMIT_FREEZE`) compiled into the binary (`build.rs` `NHOT_GIT_COMMIT`), with zero `-dirty` suffix and zero manual commit overrides.

---

## Phase 1 Baseline & Audit Summary (`VĐ-01`, `VĐ-02`, `VĐ-03`, `VĐ-07`, `VĐ-10`, `VĐ-11`)

### 1. Zenodo Original `asb-main` Reproduction (`VĐ-01`)
Source tarball: `/home/unean/vendor_zenodo/authenticated-storage-benchmarks-paper-artifact-v1.0.0.tar.gz`, flags `--hash-algo keccak -b rocksdb --cache-size 2048 --no-stat --storage-wa`.

| Scale | Scheme | Warmup Checkpoint Size | Steady-State Throughput (Warm) |
|---|---:|---:|---:|
| `1M` | `MPT` | `1000M` | `28.8–36.2 K ops/s` (`ep 18: 33.18 K`) |
| `1M` | `MHOT` | `690M` | `150.2–302.5 K ops/s` (`ep 18: 151.80 K`) |
| `10M` | `MPT` | `2.5G` | `18.5–21.0 K ops/s` (`ep 8: 18.54 K`) |
| `10M` | `MHOT` | `12G` | `67.5–262.1 K ops/s` (`ep 8: 141.14 K`, `Read amp = 0.000`) |

**Root cause identified for prior slow `MHOT 10M` (`3.95 K ops/s`)**:
1. Prior `build-checkpoint` did 40 commits without `compact_all()`, bloating `hot_k32_10m` to `7.8 GB` vs `mpt_10m` `1.9 GB`. Rebuilding `hot_k32_10m` in 1 commit + `compact_all()` shrunk it `3×` to **`2.6 GB`** (`mpt_10m` compacted = `1.5 GB`).
2. Prior `run-throughput` dropped OS page cache (`drop_os_page_cache()`) every round with only 1 warmup unit, creating cold SST read amplification instead of Zenodo's warm state (`tpMTen = 20.22 K`, `tpNTen = 33.54 K` vs `tpPTen = 11.58 K` once warm!). Both `warm` (primary `Table 4`) and `cold` (secondary diagnostic) are measured from `COMMIT_FREEZE`.

### 2. Single-Write Hand Audit (`VĐ-03`)
Executed `audit-single-write` on compacted `mpt_1m` and `hot_k32_1m` (updating 1 existing key):
- **`MPT`**: `7` hashed nodes (`1 Leaf` `49 B / 1 perm`, `5 Branches` `468..532 B / 4 perms`, `1 Extension` `52 B / 1 perm`). Hand sum `3 × sum(rlp_len) = 8,091 B`, `sum(perms) = 22` == Counter `(8,091 B, 22 perms)` (1-to-1 exact).
- **`MHOT`**: `5` dirty internal nodes (`h=1: m=25, 3,840 B, 33p`; `h=2: m=20, 3,120 B, 33p`; `h=3: m=32, 4,848 B, 34p`; `h=4: m=32, 4,848 B, 34p`; `h=5: m=2, 528 B, 2p`). Hand sum `17,184 B`, `136` perms == Counter `(17,184 B, 136 perms)` (1-to-1 exact).

### 3. RocksDB Write Amplification (`VĐ-02`) & Profiler (`VĐ-07`)
- Added `wait_for_compactions()` + `compact_all()` and `write_amplification_with_wal()`. On `20` units, `MPT` WA rose from `0.69` to `3.947` (`with_wal = 4.947`) uniform and `4.805` attack, and `MHOT` `2.077 / 4.168`, while `N-HOT` `attack` on `20` units showed a transient L0 compaction spike (`11.467`) that stabilized on a `200`-unit window to `1.420` (uniform) and `2.408–2.409` (attack).
- Fixed `asb-profile` to stop early-breaking on `std::*` and separate `rocksdb_pct` (`36.28%` on `10M`), cutting `other_pct` from `60.29%` down to `5.1–9.7%`.

### 4. Phase Breakdown & D1 `Box<PersistentHOTNode>` Fix (`VĐ-10`, `VĐ-11`)
- Under attack, pausing or pinning the background consolidator gave identical commit times (`default 78.63 ms`, `paused 78.18 ms`, `pinned 80.76 ms`), proving zero consolidator lock/CPU contention.
- `pprof` revealed `15.5%` of total CPU was spent inside `drain_pending_deltas_by_height` copying unboxed `full_override: Option<PersistentHOTNode>` (`~2.15 KB` per delta node). Boxing `full_override: Option<Box<PersistentHOTNode>>` reduced `DeltaPendingNode` size `~7×`, cut `prepare_levels` **`6.1×` (`20.68 ms -> 3.39 ms`)**, and eliminated `drain_pending_deltas_by_height` from top `pprof` hotspots.

---

## Pre-Registered Protocol for Fig. 5 Cache Sweep (`VĐ-06`)
*(Registered prior to freezing `COMMIT_FREEZE` and running Phase 3 measurements)*

1. **Internal node universe**: `N_internal = 494,985` internal nodes (`hot_k32_10m` E1 walk).
2. **Trace read pool**: All transaction key accesses across all `300` mainnet blocks in `blocks_300.bin` (`read_pool`, preserving real Zipfian/frequency skew with zero `2,000`-key artificial truncation; all unique trace keys pre-inserted and warmed once prior to block `0`).
3. **Swept capacity levels**: `p ∈ {1%, 2%, 5%, 10%, 20%}` of `N_internal`, corresponding to `C_slot ∈ {4,950; 9,900; 24,749; 49,499; 98,997}` cache slots.
4. **Comparison modes (10 rounds each)**:
   - **Same-slot**: `MHOT (LRU)`, `MHOT+D4 (S3-FIFO)`, and `N-HOT` all run with `node_cache_cap = C_slot`.
   - **Same-RAM (equal memory budget)**: `N-HOT` runs with `node_cache_cap = round(C_slot / (1 + memOver))`, where `memOver` is the measured `E7 misc` CMR metadata overhead (`sample_cache_cmr_overhead()`).
5. **Pre-registered primary operating point**: Select **`p = 5%` (`C_slot = 24,749`)** as the primary operating point for `figures/data/cache.csv` and the headline Fig. 5 JSONL keys (`hitBenign*`, `hitAttack*`, `pNineNine*`), **unless** benign baseline is already saturated (`hitBenignM(5%) >= 0.99`), in which case select the largest swept `p < 5%` (`2%` or `1%`) where `hitBenignM(p) < 0.99`. All `5` tiers × `2` modes are preserved and reported in full.

---

*(Phase 3 clean results from `COMMIT_FREEZE` will be appended below after completion.)*
