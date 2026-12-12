# N-HOT / MHOT Keccak-256 Experimental Log (`exp/e1-e8-keccak`)

- **Frozen Code Commit**: `734c397` (binary-embedded via `build.rs` `NHOT_GIT_COMMIT`; zero `-dirty`, zero manual overrides; **100% single-commit provenance** verified across `3,952` raw files/records and all emitted `results/E{1..8}/*.{jsonl,json}` + `figures/data/cache.csv`).
- **Machine**: `ryzen7-h260-wsl2` (AMD Ryzen 7 H 260, 16 logical CPUs, 27 GiB RAM, WSL2 Ubuntu ext4 `/home/unean/kiet_nhot_work`).
- **Hash**: Ethereum Keccak-256 ONLY (`Keccak256("") = c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470`, zero BLAKE3).
- **Coverage**: **135 / 136 keys** in `overleaf-nhot/experiment_keys.md`, missing solely `nativeDev` (`K5.3` Ubuntu native; ready via `scripts/run_k5_native_verify.sh`).
- **Two Key Code Fixes Integrated Before Freeze (`734c397`)**:
  1. **D1 `Box<PersistentHOTNode>` (`VĐ-10/11`)**: Boxed `full_override: Option<Box<PersistentHOTNode>>` in `DeltaPendingNode`, shrinking delta handle copies ~`7×` (`2.15 KB -> ~320 B`), cutting `prepare_levels` `6.1×` (`20.68 ms -> 3.39 ms`), and removing `drain_pending_deltas_by_height` from top `pprof` hotspots.
  2. **D3 Flush-Before-Consolidation Ordering**: Deferred `BackgroundConsolidator::enqueue_batch()` in `commit.rs` until *after* `self.db.flush()` commits buffered delta writes (`test_d3_consolidation_not_clobbered_by_buffered_flush` passes across all fanouts `k ∈ {16, 32, 64}`), reducing `maxChainSeen` from `12` to **`7 <= L=8`** and cutting `cold_read_us_median` from `459.94 us` to **`422.53 us`**.

---

## 1. Zenodo Baseline Reproduction & Checkpoint Sizing (`VĐ-01`)

Source: `/home/unean/vendor_zenodo/authenticated-storage-benchmarks-paper-artifact-v1.0.0.tar.gz`, `--hash-algo keccak -b rocksdb --cache-size 2048 --no-stat --storage-wa`.

| Scale | Scheme | Warmup DB Size | Steady-State Throughput (Warm) |
|---|---|---:|---:|
| `1M` | `MPT` | `1000M` | `28.8–36.2 K ops/s` (`ep 18: 33.18 K`) |
| `1M` | `MHOT` | `690M` | `150.2–302.5 K ops/s` (`ep 18: 151.80 K`) |
| `10M` | `MPT` | `2.5G` | `18.5–21.0 K ops/s` (`ep 8: 18.54 K`) |
| `10M` | `MHOT` | `12G` | `67.5–262.1 K ops/s` (`ep 8: 141.14 K`, `Read amp = 0.000`) |

- **Compacted `734c397` checkpoints (`Algorithm::Archive` for MPT)**: `hot_k32_1m = 253M`, `hot_k32_10m = 2.6G` (down `3×` from old `7.8G`), `hot_k32_trace = 386M`, `hot_k16_10m = 2.7G`, `hot_k64_10m = 2.5G`, `hot_k64_30m = 8.7G`, `mpt_1m = 188M`, `mpt_10m = 1.5G`, `mpt_trace = 278M`.

---

## 2. Single-Write Hand Audit (`VĐ-03`)

Verified 1-to-1 on compacted `mpt_1m` and `hot_k32_1m` (`audit-single-write`):
- **`MPT`**: `7` hashed nodes (`1 Leaf` `49 B / 1 perm`, `5 Branches` `468, 532, 532, 532, 532 B / 4 perms each`, `1 Extension` `52 B / 1 perm`). Hand sum `3 × sum(rlp_len) = 8,091 B`, `22` perms == Counter `(8,091 B, 22 perms)`.
- **`MHOT`**: `5` dirty internal nodes (`h=1: m=25, B=1280 -> 3840 B, 33p`; `h=2: m=20, B=1040 -> 3120 B, 33p`; `h=3: m=32, B=1616 -> 4848 B, 34p`; `h=4: m=32, B=1616 -> 4848 B, 34p`; `h=5: m=2, B=176 -> 528 B, 2p`). Hand sum `17,184 B`, `136` perms == Counter `(17,184 B, 136 perms)`.

---

## 3. E1 Trie Structure & E6 Trace (`k=32, 10M` & WETH Blocks `13.50M–13.51M`)

- **E1 (`hot_k32_10m`)**: `hMeas = 5`, `phiMeas = 0.662582`, `n_by_height = [477901, 16463, 588, 32, 1]` (`494,985` total internal nodes), `histFull = occF = 0.022754`, `occA..G = [0.111423, 0.311922, 0.312418, 0.151381, 0.065049, 0.022754, 0.025053]` (`sum = 1.000000`), `piFull_strict = 0.010726` (`piFull_any_fill = 0.038332`).
- **E6 (`blocks 13,500,000..13,509,999`)**: `traceBlocks = 10,000` -> `2,171` units (`60M` gas/unit), `traceWrites = 1,859.22` distinct keys/unit (raw `2,365.73`). Write-density ratio `Attack / Trace = 7,741 / 1,859.22 = 4.1636×`.

---

## 4. Table 2 & Stage B2 Steady-State WA (10 Interleaved Rounds, `734c397`)

*(Payload `b*`, permutations `h*`, commit time `c*` from `20`-unit Stage B1; RocksDB `wa*` with compaction wait from `200`-unit Stage B2 for MHOT/N-HOT and `20`-unit Stage B1 for MPT.)*

| Workload | Metric | MPT (`Archive`) | MHOT (`k=32`) | N-HOT (`D1..D4, L=8`) | N-HOT vs MHOT |
|---|---|---:|---:|---:|---|
| **Trace** (`1,859.22 w/u`) | Bytes/write (`b*Trace`) | `2,528.72 B` | `5,074.23 B` | **`655.69 B`** | **-7.74×** |
| | Perms/write (`h*Trace`) | `7.76` | `44.27` | **`12.17`** | **-3.64×** |
| | Commit ms (`c*Trace`) | `333.51 ms` | `29.27 ms` | **`14.43 ms`** | **2.03× faster** |
| | RocksDB WA (`wa*Trace`) | `10.665` | `2.585` *(200u)* | `4.090` *(200u)* | `1.58×` higher WA |
| **Uniform** (`7,741 w/u`) | Bytes/write (`b*Uni`) | `3,349.81 B` | `7,253.81 B` | **`827.72 B`** | **-8.76×** |
| | Perms/write (`h*Uni`) | `9.74` | `60.68` | **`15.91`** | **-3.81×** |
| | Commit ms (`c*Uni`) | `2,054.40 ms` | `157.52 ms` | **`82.87 ms`** | **1.90× faster** |
| | RocksDB WA (`wa*Uni`) | `10.177` | `2.915` *(200u)* | **`1.935`** *(200u)* | **-33.6% WA** |
| **Attack** (`7,741 w/u`) | Bytes/write (`b*Adv`) | `2,632.97 B` | `9,546.57 B` *(<=10,171)* | **`1,098.27 B`** *(<=4,884)* | **-8.69×** |
| | Perms/write (`h*Adv`) | `7.49` | `70.51` *(<=71)* | **`18.01`** *(<=108)* | **-3.92×** |
| | Commit ms (`c*Adv`) | `208.45 ms` | `100.66 ms` | **`53.47 ms`** | **1.88× faster** |
| | RocksDB WA (`wa*Adv`) | `12.554` | `2.453` *(200u)* | **`2.480`** *(200u)* | ~equal (`+1.1%`) |

- **Setup & Durability**: `setupFull = 1.0`, `dirtyLOne = 7741`, `dirtyLTwo = 7741`, `dirtyLThree = 588`, `stillFull = 0.997029` (`7718/7741` after 100 trace blocks).
- **Attack / Trace Time Amplification (`ampT`)**:
  - Raw ratio `cAdv / cTrace`: MPT `0.625×`, MHOT `3.439×`, N-HOT `3.706×`.
  - **Density-normalized (`÷ 4.1636×` write ratio `7741 / 1859.22`)**: MHOT `0.826×` (`13.00` vs `15.74 us/w`), N-HOT `0.890×` (`6.91` vs `7.76 us/w`). Because `cNTrace` dropped `2.03×` (`29.27 -> 14.43 ms`), fixed per-commit flush floor amplifies the raw ratio slightly even though N-HOT cuts absolute commit latency gap `cAdv - cTrace` from `71.39 ms` down to **`39.04 ms`** (`-45.3%`).
- **200-unit Steady-State Commit Times & IQRs (Stage B2)**: `MHOT` `[trace 23.14ms (iqr 24.98%), uni 142.85ms (3.79%), atk 110.98ms (3.65%)]`; `N-HOT` `[trace 16.58ms (10.56%), uni 73.60ms (2.02%), atk 59.66ms (7.98%)]`, with RocksDB WA IQR `<= 4.51%`.

---

## 5. Table 5 Ablation & Phase Profiling (`VĐ-10`, `VĐ-11`)

### Table 5 (Attack `7,741` writes, `k=32`, 10 interleaved rounds)
| Variant | Bytes/write | Perms/write | Commit (ms) |
|---|---:|---:|---:|
| Baseline `MHOT` (`abBase*`) | `9,546.57` | `70.51` | `100.66` |
| `+ D1` (`abArena*`) | `6,364.38` | `70.51` | `116.99` |
| `+ D1 + D2` (`abIncr*`) | `6,364.38` | `18.01` | `105.07` |
| `+ D1 + D2 + D3` (`abDelta*`) | `1,098.27` | `18.01` | `54.89` |
| **Full `N-HOT` (`D1..D4`, `abCache*`)** | **`1,098.27`** | **`18.01`** | **`53.47`** |

### Commit & Insert Phase Breakdown (`VĐ-10` / `VĐ-11`, ms medians)
| Scenario & Variant | `insert` | `commit` | `leaves` | `prep_lvl` | `hash` | `encode` | `db_write` | `cache_upd` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Attack `MHOT` | `18.99` | `142.05` | `4.12` | `4.52` | `26.05` | `0.00` | `92.61` | `5.91` |
| Attack `N-HOT default` | `16.87` | `60.42` | `3.37` | `3.07` | `9.84` | `1.19` | `35.27` | `6.28` |
| Attack `N-HOT paused` | `15.98` | `54.80` | `2.72` | `2.18` | `8.91` | `1.18` | `30.18` | `5.79` |
| Attack `N-HOT pinned (c15)` | `15.91` | `53.14` | `2.67` | `2.57` | `9.04` | `0.94` | `29.07` | `6.03` |
| Benign 10M Warm `MHOT` | `1,102.48` | `148.67` | `4.78` | `9.69` | `19.74` | `0.00` | `102.53` | `5.18` |
| Benign 10M Warm `+ D1` | `124.95` | `121.60` | `3.57` | `2.76` | `21.20` | `1.81` | `82.76` | `8.82` |
| Benign 10M Warm `N-HOT` | `157.61` | `69.61` | `3.32` | `5.03` | `12.88` | `2.23` | `35.43` | `7.43` |

*(Finding: On `10M` warm uniform benign writes, `MHOT` spends `1,102.48 ms` in `insert` due to full `PersistentHOTNode` cloning and LRU bookkeeping, which `D1` delta-handle mutation cuts `8.8×` to `124.95 ms`, while `D1..D4` cuts `commit` `2.14×` to `69.61 ms`.)*

---

## 6. Table 4 Throughput — Warm Primary vs Cold Diagnostic (`VĐ-01`, K ops/s)

| Mode | Scale | `MPT` | `MHOT` | `D1` | `N-HOT` |
|---|---|---:|---:|---:|---:|
| **Warm (Primary `tp*`)** | `1M` | `33.24` | `73.76` | `75.31` | **`92.43`** |
| **Warm (Primary `tp*`)** | `10M` | `19.23` | `30.10` | `33.04` | **`35.72`** |
| **Warm (Primary `tp*`)** | `Trace` | `33.24` | **`56.24`** | `49.56` | `54.86` |
| Cold (`drop_caches`) | `1M` | `31.99` | `39.90` | `38.52` | **`41.00`** |
| Cold (`drop_caches`) | `10M` | **`3.83`** | `3.22` | `3.08` | `3.18` |
| Cold (`drop_caches`) | `Trace` | `5.46` | `5.59` | **`5.83`** | `5.56` |

---

## 7. Fig. 5 Cache Sweep (`1%–20%` × Same-Slot & Same-RAM, `memOver = 0.554312`)

- Pre-registered operating point: **`p2` (`C_slot = 9,900`, `C_ram = 6,369`)** selected because `hitBenignM(5%) = 0.9960 >= 0.99` while `hitBenignM(2%) = 0.9763 < 0.99`. Primary `figures/data/cache.csv` compares equal-RAM `MHOT (9,900)` vs `N-HOT (6,369)`.

| Tier (`N=494,985`) | `MHOT-LRU (C_slot)` (`hitB` / `hitA` / `p99A`) | `MHOT+S3FIFO (C_slot)` (`hitA` / `p99A`) | `N-HOT Same-Slot (C_slot)` (`hitB` / `hitA` / `p99A`) | `N-HOT Equal-RAM (C_ram)` (`hitB` / `hitA` / `p99A`) |
|---|---|---|---|---|
| `p1` (`4,950` / `3,185`) | `0.9311 / 0.7189 / 33.14us` | `0.7138 / 33.40us` | `0.9605 / 0.7189 / 125.19us` | `0.9298 / 0.7178 / 123.08us` |
| **`p2` (`9,900` / `6,369`, primary)** | `0.9763 / 0.7213 / 32.65us` | `0.7163 / 32.78us` | `1.0000 / 0.7299 / 117.26us` | `0.9914 / 0.7201 / 123.68us` |
| `p5` (`24,749` / `15,923`) | `0.9960 / 0.7213 / 31.61us` | `0.7480 / 30.23us` | `1.0000 / 0.9995 / 7.06us` | `1.0000 / 0.7464 / 107.48us` |
| `p10` (`49,499` / `31,846`) | `1.0000 / 0.8840 / 25.66us` | `0.7732 / 29.41us` | `1.0000 / 1.0000 / 6.66us` | `1.0000 / 1.0000 / 6.64us` |
| `p20` (`98,997` / `63,692`) | `1.0000 / 0.9530 / 22.90us` | `0.8145 / 29.68us` | `1.0000 / 1.0000 / 7.02us` | `1.0000 / 1.0000 / 7.01us` |

---

## 8. E7 Sensitivity (`k`, `L`, Misc, Storm) & Compatibility

- **Fan-out `k` sweep (10 rounds, Attack)**:
  - `k=16` (`10M`, `h_u=2, setupFull=1.0`): `MHOT = 5,950.12 B/w` (`43.33 p/w`, `91.60 ms`) vs **`N-HOT = 1,140.50 B/w`** (`16.82 p/w`, `65.22 ms`).
  - `k=32` (`10M`, `h_u=2, setupFull=1.0`): `MHOT = 9,546.57 B/w` (`70.51 p/w`, `100.66 ms`) vs **`N-HOT = 1,098.27 B/w`** (`18.01 p/w`, `53.47 ms`).
  - `k=64` (`10M`, `n_2=4097 < 7741`, `h_u=1, setupFull=0.2469`): `MHOT = 13,748.59 B/w` (`105.95 p/w`, `125.79 ms`) vs **`N-HOT = 1,072.66 B/w`** (`21.30 p/w`, `50.16 ms`).
  - `k=64` (`30M`, `n_2=16384 >= 7741`, `h_u=2, setupFull=1.0`, `VĐ-08`): `MHOT = 15,373.70 B/w` (`139.39 p/w`, `160.81 ms`) vs **`N-HOT = 1,278.55 B/w`** (`25.14 p/w`, `58.85 ms`, **`12.02×` byte reduction**).
- **Chain length `L` sweep**: `L=2` (`2,484.68 B/w`, `70.75 us`), `L=4` (`1,694.12 B/w`, `115.25 us`), **`L=8` (`1,098.27 B/w`, `147.31 us`)**, `L=16` (`939.16 B/w`, `246.25 us`), `L=32` (`956.58 B/w`, `479.27 us`).
- **Misc (`10` rounds)**: `proofB = 2,274.0 B`, `verifyUs = 11.246 us` (`MHOT 11.118 us`), `cold_read = 422.53 us` (`MHOT 399.15 us`, `readRatio = 1.0549`), `memOver = 0.554312` (`34,861` sampled nodes), **`maxChainSeen = 7 <= 8`**, `rootMatchEpochs = 500` across `k=16, 32, 64`.
- **Storm (`L=8`, `10` rounds)**: `stormCommitN = 53.91 ms` vs `stormInline = 120.22 ms` (**`-55.2%`**), `stormChainMax = 8 <= 9`, `stormReadP99 = 306.12 us`, `consRate = 2,796,498.1` (`233k/s`), `bgShare = 0.8031`.

---

## 9. E2 Profiling (`1M` & `10M`), E3 Gas (`simRate` & `gAtkMeas`), E8 Repricing, Linearity

- **E2 (`pprof 997 Hz`, `VĐ-07`)**: `csMax = 3` (`uniform = 1`).
  - `10M` (`e2_profile.json`): `clone 25.63%`, `lru 14.59%`, `search 0.00%`, `hash 11.36%`, `rocksdb 37.62%`, `other 6.12–8.19%`, `max_repeat_spread_pp = 8.48 pp`.
  - `1M` (`e2_profile_1m.json`): `clone 31.77%`, `lru 9.46%`, `search 0.00%`, `hash 13.50%`, `rocksdb 33.81%`, `other 8.02–12.57%`, `max_repeat_spread_pp = 9.11 pp`.
- **E3 (`10` runs/batches)**: `simRate = 9.7241 M samples/s`; Anvil fork block `19M` `gAtkMeas = 8,451.28 gas/write` (`tx_gas_used = 845,104` / `100` cold writes; note `debug_traceTransaction` `structLogs` empty without `--steps-tracing`).
- **E8 Repricing (`VĐ-13`, 2 columns)**:
  - `opcode_7750`: `surchM = 18,904.99` (`benignGasUp = 0.5858`), `surchN = 20,971.14` (`benignGasUpN = 0.6498`).
  - `fork_gAtkMeas = 8,451.28`: `surchM = 20,615.66` (`benignGasUp = 0.6388`), `surchN = 22,868.77` (`benignGasUpN = 0.7086`).
- **Linearity (`0.5x=3870, 1x=7741, 2x=15482`)**:
  - `MHOT`: `[83.08, 142.90, 254.14] ms` -> `linDev_mhot = 0.162867` (affine `R^2 = 0.9998`, intercept `~26 ms`).
  - `N-HOT`: `[36.70, 62.53, 110.89] ms` -> `linDev_nhot = 0.173827` (affine `R^2 = 0.9997`, intercept `~12 ms`).
  - `MPT`: `[303.06, 393.05, 795.18] ms` -> `linDev_mpt = 0.542097` (`2x/1x = 2.023×`, `+1.15%`, whereas `0.5x` 20-unit warmup reads fewer leaves/branches).
  - Overall honest `linDev = 0.542097`; overall `iqrMax = 0.167646` (from short `20`-unit WSL2 `commit_ms` jitter; `200`-unit `cMAdv`/`cMUni`/`cNUni` IQRs are `2.02%–3.79%`).
