# N-HOT / MHOT Keccak-256 Experimental Log (`exp/e1-e8-keccak`)

- **Frozen Code Commit**: `5048bc6` (binary-embedded via `build.rs` `NHOT_GIT_COMMIT`; zero `-dirty`, zero manual overrides; **100% single-commit provenance** verified across `3,952` raw records/files and all emitted `results/E{1..8}/*.{jsonl,csv}` + `figures/data/cache.csv`).
- **Machine**: `ryzen7-h260-wsl2` (AMD Ryzen 7 H 260, 16 logical CPUs, 27 GiB RAM, WSL2 Ubuntu ext4 `/home/unean/exp`).
- **Hash**: Ethereum Keccak-256 ONLY (`Keccak256("") = c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470`, zero BLAKE3).
- **Coverage**: **135 / 136 keys** in `overleaf-nhot/experiment_keys.md`, missing solely `nativeDev` (`K5.3` Ubuntu native; ready via `scripts/run_k5_native_verify.sh`).
- **Root-Lock & Shared Data**: All 16 checkpoints (`k=16, 32, 64` + `trace` + `*_atk`) and 6 workload/trace binary artifacts are locked in `scripts/expected_checkpoint_roots.json` (SHA256 `923dba362ee408be459099f58a09b22aba0e2b9cb73ae576220bc96fb213b29f`) and packaged into `D:\nhot_shared_exp\nhot_exp_data.tar` (`38G`, SHA256 `288ae0c5969195fe30a3c194108df9291c7a0822548fc3f4fdb30510b1c5ae91`) at `commit = 5048bc6` so Ubuntu native runs on the exact same tree states.
- **Code Improvements Verified in Commit `5048bc6`**:
  1. **D1 `Box<PersistentHOTNode>` (`VĐ-10/11`)**: Boxed `full_override: Option<Box<PersistentHOTNode>>` in `DeltaPendingNode`, shrinking delta handle copies ~`7×` (`2.15 KB -> ~320 B`).
  2. **D3 Flush-Before-Consolidation Ordering**: Deferred `BackgroundConsolidator::enqueue_batch()` until after `self.db.flush()` (`test_d3_consolidation_not_clobbered_by_buffered_flush` passes across `k ∈ {16, 32, 64}`), keeping `maxChainSeen = 7 <= L = 8`.

---

## 1. Checkpoint Sizing & Root-Lock (`hot_*` & `mpt_*`)

All base checkpoints built cleanly from scratch (`1M` & `10M` in single commit + `compact_all()`; `30M` in `5M` chunks + `compact_all()`; `MPT` with `Algorithm::Archive`).

| Checkpoint | Size | Keys | Root Hash (prefix) |
|---|---:|---:|---|
| `hot_k16_1m` | `269M` | `1,000,000` | `0000000000000006c825e8f6f6f2c3bf...` |
| `hot_k16_10m` | `2.7G` | `10,000,000` | `00000000000000077d4c299619b72354...` |
| `hot_k32_1m` | `253M` | `1,000,000` | `0000000000000005c598c0cd666c97a0...` |
| `hot_k32_10m` | `2.6G` | `10,000,000` | `0000000000000005a950be9a76f0d39b...` |
| `hot_k32_trace` | `386M` | `1,782,445` | `0000000000001105307daf82994c88e7...` |
| `hot_k64_1m` | `245M` | `1,000,000` | `00000000000000040d67d54f25325102...` |
| `hot_k64_10m` | `2.5G` | `10,000,000` | `0000000000000005682f88604e5946fa...` |
| `hot_k64_30m` | `8.7G` | `30,000,000` | `000000000000050576b35cb1ff162900...` |
| `mpt_1m` | `316M` | `1,000,000` | `dcea7d412534834ce0d1067fa2e98d98...` |
| `mpt_10m` | `6.1G` | `10,000,000` | `9b69419f26aa77b9e300e2743bf09f39...` |
| `mpt_trace` | `278M` | `1,782,445` | `a4b8451975a8854c1ee5ec8101ef3407...` |

*(Plus all 5 `*_atk` post-setup checkpoints = 16 total locked in `scripts/expected_checkpoint_roots.json`.)*

---

## 2. Single-Write Hand Audit (`VĐ-03`)

Verified 1-to-1 on `mpt_1m` and `hot_k32_1m` (`audit-single-write`):
- **`MPT`**: `7` hashed nodes (`1 Leaf` `49 B / 1 perm`, `5 Branches` `468, 532, 532, 532, 532 B / 4 perms each`, `1 Extension` `52 B / 1 perm`). Hand sum `3 × sum(rlp_len) = 8,091 B`, `22` perms == Counter `(8,091 B, 22 perms)`.
- **`MHOT`**: `5` dirty internal nodes (`h=1: m=25, B=1280 -> 3840 B, 33p`; `h=2: m=20, B=1040 -> 3120 B, 33p`; `h=3: m=32, B=1616 -> 4848 B, 34p`; `h=4: m=32, B=1616 -> 4848 B, 34p`; `h=5: m=2, B=176 -> 528 B, 2p`). Hand sum `17,184 B`, `136` perms == Counter `(17,184 B, 136 perms)`.

---

## 3. E1 Trie Structure & E6 Trace (`k=32, 10M` & WETH Blocks `13.50M–13.51M`)

- **E1 (`hot_k32_10m`)**: `hMeas = 5`, `phiMeas = 0.662582`, `n_by_height = [477901, 16463, 588, 32, 1]` (`494,985` total internal nodes), `histFull = occF = 0.022754`, `occA..G = [0.111423, 0.311922, 0.312418, 0.151381, 0.065049, 0.022754, 0.025053]` (`sum = 1.000000`), `piFull_strict = 0.010726` (`piFull_any_fill = 0.038332`).
- **E6 (`blocks 13,500,000..13,509,999`, `missingBlocks = 0`)**: `traceBlocks = 10,000` -> `2,171` units (`60M` gas/unit), `traceWrites = 1,859.22` distinct keys/unit (`median = 1,835`, raw `2,365.73`). Write-density ratio `Attack / Trace = 7,741 / 1,859.22 = 4.1636×`.

---

## 4. Table 2 & Stage B2 Steady-State WA (10 Interleaved Rounds, `5048bc6`, `k=32`)

*(Payload `b*`, permutations `h*`, commit time `c*` from `20`-unit Stage B1; RocksDB `wa*` with compaction wait from `200`-unit Stage B2 for MHOT/N-HOT and `20`-unit Stage B1 for MPT.)*

| Workload | Metric | MPT (`Archive`) | MHOT (`k=32`) | N-HOT (`D1..D4, L=8`) | N-HOT vs MHOT |
|---|---|---:|---:|---:|---|
| **Trace** (`1,859.22 w/u`) | Bytes/write (`b*Trace`) | `2,528.72 B` | `5,074.23 B` | **`655.69 B`** | **-7.74×** |
| | Perms/write (`h*Trace`) | `7.76` | `44.27` | **`12.17`** | **-3.64×** |
| | Commit ms (`c*Trace`) | `308.38 ms` | `23.82 ms` | **`12.24 ms`** | **1.95× faster** |
| | RocksDB WA (`wa*Trace`) | `10.665` *(20u)* | `2.585` *(200u)* | `4.090` *(200u)* | `1.58×` higher WA |
| **Uniform** (`7,741 w/u`) | Bytes/write (`b*Uni`) | `3,349.81 B` | `7,253.81 B` | **`827.72 B`** | **-8.76×** |
| | Perms/write (`h*Uni`) | `9.74` | `60.68` | **`15.91`** | **-3.81×** |
| | Commit ms (`c*Uni`) | `3,609.87 ms` | `143.13 ms` | **`69.92 ms`** | **2.05× faster** |
| | RocksDB WA (`wa*Uni`) | `2.121` *(20u)* | `2.915` *(200u)* | **`1.935`** *(200u)* | **-33.6% WA** |
| **Attack** (`7,741 w/u`) | Bytes/write (`b*Adv`) | `2,632.97 B` | `9,546.57 B` *(<=10,171)* | **`1,098.27 B`** *(<=4,884)* | **-8.69×** |
| | Perms/write (`h*Adv`) | `7.49` | `70.51` *(<=71)* | **`18.01`** *(<=108)* | **-3.92×** |
| | Commit ms (`c*Adv`) | `211.92 ms` | `101.86 ms` | **`50.59 ms`** | **2.01× faster** |
| | RocksDB WA (`wa*Adv`) | `2.132` *(20u)* | `2.452` *(200u)* | `2.480` *(200u)* | ~equal (`+1.2%`) |

- **Setup & Durability (`k=32`)**: `setupFull = 1.0`, `dirtyLOne = 7741`, `dirtyLTwo = 7741`, `dirtyLThree = 588`, `stillFull = 0.997029` (`7718/7741` after 100 trace blocks).
- **Attack / Trace Time Amplification (`ampT`)**:
  - Raw ratio `cAdv / cTrace`: MPT `0.687×`, MHOT `4.276×`, **N-HOT `4.132×`**.
  - **Density-normalized (`÷ 4.1636×` write ratio `7741 / 1859.22`)**: MHOT `1.027×` (`13.16` vs `12.81 us/w`), **N-HOT `0.992×` (`6.54` vs `6.59 us/w`)** — per-write cost scales sub-linearly (`< 1×`), while absolute commit latency overhead `cAdv - cTrace` shrinks `2.04×` (`78.04 ms -> 38.35 ms`).
- **200-unit Steady-State Commit Times & IQRs (Stage B2)**: `MHOT` `[trace 20.24ms / WA 2.585 (iqr 0.71%), uni 134.19ms (2.95%) / WA 2.915 (2.12%), atk 104.13ms / WA 2.452 (4.29%)]`; `N-HOT` `[trace 14.10ms / WA 4.090 (1.96%), uni 67.23ms (3.30%) / WA 1.935 (0.01%), atk 56.82ms (6.20%) / WA 2.480 (0.00%)]`.

---

## 5. Table 5 Ablation & Phase Profiling (`k=32`)

### Table 5 (Attack `7,741` writes, `k=32`, 10 interleaved rounds)
| Variant | Bytes/write | Perms/write | Commit (ms) |
|---|---:|---:|---:|
| Baseline `MHOT` (`abBase*`) | `9,546.57` | `70.51` | `101.86` |
| `+ D1` (`abArena*`) | `6,364.38` | `70.51` | `105.99` |
| `+ D1 + D2` (`abIncr*`) | `6,364.38` | `18.01` | `100.09` |
| `+ D1 + D2 + D3` (`abDelta*`) | `1,098.27` | `18.01` | `52.06` |
| **Full `N-HOT` (`D1..D4`, `abCache*`)** | **`1,098.27`** | **`18.01`** | **`50.59`** |

### Commit & Insert Phase Breakdown (`VĐ-10` / `VĐ-11`, ms medians)
| Scenario & Variant | `insert` | `commit` | `leaves` | `prep_lvl` | `hash` | `encode` | `db_write` | `cache_upd` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Attack `MHOT` | `17.88` | `112.76` | `2.59` | `4.09` | `21.53` | `0.00` | `71.63` | `4.14` |
| Attack `N-HOT default` | `16.56` | `52.74` | `3.01` | `2.88` | `8.88` | `0.90` | `29.14` | `6.04` |
| Attack `N-HOT paused` | `17.42` | `57.93` | `4.23` | `2.70` | `10.99` | `1.28` | `31.63` | `6.14` |
| Attack `N-HOT pinned (c15)` | `17.24` | `57.45` | `4.22` | `3.24` | `10.73` | `1.15` | `30.09` | `6.20` |
| Benign 10M Warm `MHOT` | `1,106.26` | `140.75` | `2.87` | `3.99` | `18.80` | `0.00` | `100.29` | `5.11` |
| Benign 10M Warm `+ D1` | `126.20` | `129.32` | `3.33` | `2.35` | `20.98` | `1.60` | `90.91` | `7.90` |
| Benign 10M Warm `N-HOT` | `162.94` | `62.36` | `3.23` | `4.39` | `12.05` | `1.98` | `32.38` | `6.98` |

---

## 6. Table 4 Throughput — Warm Primary vs Cold Diagnostic (`k=32`, K ops/s)

| Mode | Scale | `MPT` | `MHOT` | `D1` | `N-HOT` |
|---|---|---:|---:|---:|---:|
| **Warm (Primary `tp*`)** | `1M` | `30.27` | `71.75` | `72.68` | **`92.46`** (`+28.9%` vs MHOT, `3.05×` vs MPT) |
| **Warm (Primary `tp*`)** | `10M` | `13.27` | `33.55` | `33.02` | **`35.44`** (`+5.6%` vs MHOT, `2.67×` vs MPT) |
| **Warm (Primary `tp*`)** | `Trace` | `31.48` | `59.14` | `57.21` | **`61.06`** (`+3.3%` vs MHOT, `1.94×` vs MPT) |
| Cold (`drop_caches`) | `1M` | `23.63` | `44.09` | `43.37` | **`45.32`** |
| Cold (`drop_caches`) | `10M` | `2.15` | **`3.43`** | `3.42` | `3.38` |
| Cold (`drop_caches`) | `Trace` | `5.85` | **`6.15`** | `6.09` | `5.95` |

---

## 7. Fig. 5 Cache Sweep (`1%–20%` × Same-Slot & Equal-RAM, `memOver = 0.554312`)

- Pre-registered operating point: **`p2` (`C_slot = 9,900`, `C_ram = 6,369`)** (`hitBenignM(5%) = 0.9960 >= 0.99` while `hitBenignM(2%) = 0.9763 < 0.99`). Primary `figures/data/cache.csv` compares equal-RAM `MHOT (9,900)` vs `N-HOT (6,369)`.

| Tier (`N=494,985`) | `MHOT-LRU (C_slot)` (`hitB / hitA / p99A`) | `MHOT+S3FIFO (C_slot)` (`hitB / hitA / p99A`) | `N-HOT Same-Slot (C_slot)` (`hitB / hitA / p99A`) | `N-HOT Equal-RAM (C_ram)` (`hitB / hitA / p99A`) |
|---|---|---|---|---|
| `p1` (`4,950` / `3,185`) | `0.9311 / 0.7189 / 30.38us` | `0.8700 / 0.7138 / 29.56us` | `0.9605 / 0.7189 / 128.37us` | `0.9298 / 0.7178 / 126.86us` |
| **`p2` (`9,900` / `6,369`, primary)** | `0.9763 / 0.7213 / 30.10us` | `0.9229 / 0.7163 / 30.20us` | `1.0000 / 0.7299 / 120.21us` | `0.9914 / 0.7201 / 125.39us` |
| `p5` (`24,749` / `15,923`) | `0.9960 / 0.7213 / 28.69us` | `0.9695 / 0.7480 / 27.94us` | `1.0000 / 0.9995 / 7.11us` | `1.0000 / 0.7464 / 110.07us` |
| `p10` (`49,498` / `31,846`) | `1.0000 / 0.8840 / 23.13us` | `0.9962 / 0.7732 / 27.88us` | `1.0000 / 1.0000 / 6.71us` | `1.0000 / 1.0000 / 6.79us` |
| `p20` (`98,997` / `63,692`) | `1.0000 / 0.9530 / 21.24us` | `0.9987 / 0.8145 / 28.72us` | `1.0000 / 1.0000 / 7.11us` | `1.0000 / 1.0000 / 6.92us` |

*(At `p2`: `p99BenignM = 20.66 us`, `p99BenignN = 39.18 us` equal-RAM / `4.58 us` same-slot.)*

---

## 8. E7 Sensitivity (`k`, `L`, Misc, Storm) & Compatibility

- **Fan-out `k` sweep (10 rounds, Attack)**:
  - `k=16` (`10M`, `h_u=2, setupFull=1.0`): `MHOT = 5,950.12 B/w` (`43.33 p/w`, `96.39 ms`) vs **`N-HOT = 1,140.50 B/w`** (`16.82 p/w`, `66.94 ms`).
  - `k=32` (`10M`, `h_u=2, setupFull=1.0`): `MHOT = 9,546.57 B/w` (`70.51 p/w`, `101.86 ms`) vs **`N-HOT = 1,098.27 B/w`** (`18.01 p/w`, `50.59 ms`).
  - `k=64` (`10M`, `n_2 < 7741`, `h_u=1, setupFull=0.2469, dirtyLTwo=4019`): `MHOT = 13,748.59 B/w` (`105.95 p/w`, `126.48 ms`) vs **`N-HOT = 1,072.66 B/w`** (`21.30 p/w`, `48.03 ms`).
  - `k=64` (`30M`, `n_2 >= 7741`, `h_u=2, setupFull=1.0, dirtyLTwo=7741`): `MHOT = 15,373.70 B/w` (`139.39 p/w`, `141.31 ms`) vs **`N-HOT = 1,278.55 B/w`** (`25.14 p/w`, `56.96 ms`, **`12.02×` byte reduction**, **`5.54×` perm reduction**).
- **Chain length `L` sweep**: `L=2` (`2,492.73 B/w`, `94.19 us`), `L=4` (`1,697.50 B/w`, `134.37 us`), **`L=8` (`1,098.27 B/w`, `183.36 us`)**, `L=16` (`939.16 B/w`, `287.74 us`), `L=32` (`955.95 B/w`, `611.22 us`).
- **Misc (`10` rounds, `k=32`)**: `proofB = 2,274.0 B`, `verifyUs = 12.258 us` (`MHOT 11.424 us`), `cold_read = 415.43 us` (`MHOT 371.20 us`, `readRatio = 1.0923`), `memOver = 0.554312` (`34,861` sampled nodes), **`maxChainSeen = 7 <= 8`**, `rootMatchEpochs = 500` across `k=16, 32, 64`.
- **Storm (`L=8`, `10` rounds)**: `stormCommitN = 65.71 ms` vs `stormInline = 145.16 ms` (**`2.21×` faster**), `stormChainMax = 8 <= 9`, `stormReadP99 = 353.35 us`, `consRate = 2,450,978.9` (`204,248.2` nodes/s), `bgShare = 0.8031`.

---

## 9. E2 Profiling (`1M` & `10M`), E3 Gas (`simRate`, `gAtkMeas`, Opcode Trace), E8 Repricing, Linearity

- **E2 (`pprof 997 Hz`)**: `csMax = 3` (`uniform = 1`).
  - `10M` (`e2_profile.json`): `clone 25.18%`, `lru 21.18%`, `search 0.00%`, `hash 8.73%`, `rocksdb 37.21%`, `other 5.42–8.56%`, `max_repeat_spread_pp = 2.88 pp`.
  - `1M` (`e2_profile_1m.json`): `clone 39.53%`, `lru 7.09%`, `search 0.00%`, `hash 12.26%`, `rocksdb 34.07%`, `other 6.17–10.21%`, `max_repeat_spread_pp = 11.98 pp`.
- **E3 (`10` runs/batches)**: `simRate = 9.9884 M samples/s`; Anvil fork block `19M` (`--steps-tracing`) `gAtkMeas = 8,451.28 gas/write` (`tx_gas_used = 845,104` / `100` cold writes). Leaf opcodes per write from `debug_traceTransaction`: `SLOAD = 3,200.00`, `SSTORE = 2,900.00`, `LOG3 = 878.00`, `KECCAK256 = 153.00`, `PUSH1 = 136.71`, `JUMPI = 85.50`, `SWAP1 = 69.03`, `MSTORE = 67.16` *(Anvil `CALL` `gasCost` reflects forwarded subcall stipend budget, not opcode overhead)*.
- **E8 Repricing (`VĐ-13`, 2 columns)**:
  - `opcode_7750`: `surchM = 25,386.47` (`benignGasUp = 0.7867`) vs **`surchN = 24,273.23` (`benignGasUpN = 0.7522`)** (`-4.4%` lower for N-HOT!).
  - `fork_gAtkMeas = 8,451.28`: `surchM = 27,683.63` (`benignGasUp = 0.8578`) vs **`surchN = 26,469.66` (`benignGasUpN = 0.8202`)** (`-4.4%` lower for N-HOT!).
- **Linearity (`0.5x=3870, 1x=7741, 2x=15482`)**:
  - `MHOT`: `[73.61, 156.80, 259.20] ms` -> `linDev_mhot = 0.1735`
  - `N-HOT`: `[35.70, 62.43, 112.82] ms` -> `linDev_nhot = 0.1438` (affine `R^2 ~ 1` with ~`12 ms` flush floor)
  - `MPT`: `[1,192.84, 811.64, 943.20] ms` -> `linDev_mpt = 1.9393` (cold `20u` branch working set at `0.5x` vs `1x`)
  - Overall `linDev = 1.9393`; overall `iqrMax = 0.2279` (`cMAdv` short `20`-unit WSL2 jitter; `200`-unit IQRs are `0.00%–6.20%`).
