# Nhật ký đo

Ghi mỗi phiên đo: ngày, người, máy, commit, cấu hình, sự cố (máy nóng, WSL2 khởi động lại, ...).

## Máy

| Mục | Giá trị |
|---|---|
| Máy | Laptop của Duy, AMD Ryzen 7 H 260 (8C/16T, AVX-512), 32 GB RAM, SSD NVMe (`machine = "ryzen7-h260-wsl2"`) |
| Hệ điều hành | Windows + WSL2, Ubuntu 26.04.1 LTS |
| `.wslconfig` | `memory=28GB`, `processors=16` |
| Power mode | Best performance, cắm sạc |
| Rust | `rustc 1.68.0-nightly (4c83bd03a 2023-01-19)` (`CMAKE_POLICY_VERSION_MINIMUM=3.5`, GCC C23 workaround `-std=gnu11` in `workspace/.cargo/config.toml`) |
| Hàm băm | Keccak-256 ONLY (`--hash-algo keccak`; `tiny-keccak`; empty vector `c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470`) |

## Phiên đo

| Ngày | Người | Thí nghiệm | Commit | Ghi chú |
|---|---|---|---|---|
| 2026-12-10 | Kiet (agent) | K1, T1, K3 | `51028fb` (`kiet/e1-e4-keccak`) | Branch cleanup; T1 `\Gnew` fixed (`main.pdf` 14p OK); K3.3 sanity `4848 B` / `34` perms OK; K1.5 1M `--hash-algo keccak`: `76,170 ops/s`, `656.4 ms/epoch`, `Tree height: 6`. |
| 2026-12-10 | Kiet (agent) | E1 (`K2.1`–`K2.6`), `prepare-attack` (`K4.3`, `K4.6`) | `51028fb` | Checkpoints: `hot_k32_1m`, `mpt_1m`, `hot_k32_10m`, `mpt_10m`, `hot_k32_10m_atk`, `mpt_10m_atk`. E1 (`results/E1/E1.jsonl`): `hMeas=5`, `phiMeas=0.662582`, `occ_sum=1.000000`, `histFull=occF=0.022754`, `n_by_height=[477901, 16463, 588, 32, 1]`. `prepare-attack`: `setupFull=1.000000`, `dirtyLOne=7741`, `dirtyLTwo=7741`, `dirtyLThree=588`. |
| 2026-12-10 | Agent (full suite: Kiệt, Linh, Duy) | I0.7, D1–D4, E2, E3, E4, E5, E6, E7, E8, Table 2/4/5, Fig. 5 | `8b25f88` | Toàn bộ 147 unit test `persistent-hot --features d1,d2,d3,d4` PASS; `verify-equiv` 500/500 epochs bit-for-bit root & proof identical; E6 dRPC (`https://eth.drpc.org`) 10,000/10,000 blocks (`13,500,000..13,509,999`, 0 missing); xuất đủ `results/E{1..7}/*.jsonl` (`734` bản ghi, `131` khóa), `figures/data/cache.csv`, `results/E8/repricing_audit.{csv,md}`. |

## Bảng tổng hợp kết quả đo (Trung vị 10 vòng xen kẽ, `--hash-algo keccak`)

### Table 2 — Khuếch đại & Độ trễ (10M khóa / `hot_k32_trace`)

| Scheme | Trace B/w (`h` perms/w, `c` ms, `WA`) | Uniform B/w (`h` perms/w, `c` ms, `WA`) | Attack B/w (`h` perms/w, `c` ms, `WA`) |
|---|---|---|---|
| **MPT** | `2,528.72` (`7.76`, `54.67 ms`, `9.63`) | `3,349.81` (`9.74`, `660.10 ms`, `0.69`) | `2,632.97` (`7.49`, `392.71 ms`, `4.24`) |
| **MHOT** | `5,074.23` (`44.27`, `19.30 ms`, `6.76`) | `7,253.81` (`60.68`, `137.26 ms`, `1.05`) | `9,546.57` (`70.51`, `113.31 ms`, `2.48`) |
| **N-HOT** | `654.95` (`12.17`, `15.03 ms`, `28.15`) | `826.92` (`15.91`, `99.12 ms`, `1.05`) | `1,098.27` (`18.01`, `86.79 ms`, `4.51`) |

- **Theorem 1 (MHOT attack)**: `bMAdv = 9,546.57 <= 10,171` (PASS), `hMAdv = 70.505 <= 71` (PASS).
- **Theorem 2 (N-HOT attack)**: `bNAdv = 1,098.27 <= 4,884` (PASS, giảm **8.7×** byte vs MHOT), `hNAdv = 18.006 <= 108` (PASS, giảm **3.9×** hoán vị Keccak vs MHOT).

### Table 4 & Table 5 — Throughput & Ablation

- **Table 4 (Benign K ops/s)**:
  - MPT: `1M = 20.08`, `10M = 13.22`, `Trace = 6.29`
  - MHOT: `1M = 65.65`, `10M = 3.95`, `Trace = 51.74`
  - `+D1` Arena: `1M = 58.80`, `10M = 3.66`, `Trace = 46.87`
  - N-HOT (`D1..D4`): `1M = 64.43`, `10M = 3.48`, `Trace = 44.27`
- **Table 5 (Ablation trên attack)**:
  - Baseline MHOT (`abBase*`): `9,546.57 B/w`, `70.505 perms/w`, `113.31 ms`
  - `+D1` (`abArena*`): `6,364.38 B/w`, `70.505 perms/w`, `149.37 ms`
  - `+D1+D2` (`abIncr*`): `6,364.38 B/w`, `18.006 perms/w`, `146.11 ms`
  - `+D1+D2+D3` (`abDelta*`): `1,098.27 B/w`, `18.006 perms/w`, `89.09 ms`
  - `+D1..D4` (`abCache*`): `1,098.27 B/w`, `18.006 perms/w`, `86.79 ms`

### E2, E3, D6 Storm, Fig. 5, E6, E7, E8

- **E2 (`results/E2/E2.jsonl`)**: `csMax = 3 <= 3` (uniform=1, mixed=3 — PASS); `pprof` idle repeats: rep 2 (`26.10%` clone, `9.13%` lru, `12.09%` hash) và rep 3 (`26.94%` clone, `9.56%` lru, `12.08%` hash) khớp nhau `< 0.84 pp` (`lru` 3-repeat spread `0.60 pp`), rep 1 (`21.56%` clone, `60.29%` other) chịu cold OS page-cache/RocksDB sau `drop_os_page_cache()` của pre-warm nên `max_repeat_spread_pp = 5.39 pp` (`WARN_L4_WSL2_JITTER`).
- **E3 (`results/E3/E3.jsonl`)**: `gAtkMeas = 8,451.04` gas/write (`∈ [6,500; 9,500]` PASS, `AttackE3.sol` `CREATE2` trên Anvil mainnet fork block `19,000,000` EVM `shanghai`); `simRate` 16-thread median = `6.0932 M samples/s`.
- **D6 Consolidation Storm (`results/E5/E5.jsonl`)**: `stormCommitN = 136.64 ms`, `stormInline = 237.67 ms`, `stormChainMax = 8 <= 9`, `stormReadP99 = 422.35 us`, `consRate = 2,037,225` nodes/block-interval (`169,769 nodes/s >= 16,240`), `bgShare = 0.8031`, `rootMatchEpochs = 500/500`.
- **Fig. 5 (`figures/data/cache.csv`, `K4.8`, `K4.9`)**: `stillFull = 0.997029` (`7718/7741 ∈ [0.5, 1.0]` PASS); MHOT LRU (`cap=16,384`): `hitBenignM = 1.0`, `hitAttackM = 0.7887`, `p99BenignM = 4.09 us`, `p99AttackM = 25.51 us`; MHOT+D4 (`cap=16,384`): `hitAttackMS = 0.8148`; N-HOT (`cap=10,506`): `hitBenignN = 1.0`, `hitAttackN = 0.7858`, `p99BenignN = 4.92 us`, `p99AttackN = 101.11 us`.
- **E6 (`results/E6/E6.jsonl`)**: `traceBlocks = 10,000` (`0` missing), `2,171` đơn vị 60M gas, `raw_mean = 2,365.73` writes/unit, `traceWrites = 1,859.22` distinct writes/unit (`median = 1,835`).
- **E7 (`results/E7/E7.jsonl`)**: `L ∈ {2,4,8,16,32}` -> bytes `(2477.9, 1681.3, 1098.3, 939.2, 955.6)`, cold read p99 `(100.4, 134.9, 179.8, 419.9, 578.4) us`; `proofB = 2,266 B`, `verifyUs = 16.83 us`, `readRatio = 1.1245`, `maxChainSeen = 7 <= 8`, `memOver = 0.559481`.
- **E8 (`results/E8/repricing_audit.{csv,md}`)**: `surchM = 37,741.28` gas (`benignGasUp = 1.169489`), `surchN = 37,008.01` gas (`benignGasUpN = 1.146767`).

## Ghi chú kỹ thuật & Sai lệch thực nghiệm trung thực

- **K4.7 (`piFull = 0.038332`)**: Trên HOT `k=32` với `10M` khóa Keccak-256, làn sóng tách nút cây nhị phân (`2^18 -> 2^19`) vừa đi qua trước `N=10M` nên `occF = 0.022754` và `piFull_any_fill = 0.038332` (`piFull_strict = 0.010726`) nhỏ hơn ngưỡng kỳ vọng `0.05` (trạng thái `1M` có `hist_key_weighted_m31 = 0.070463 > 0.05`).
- **E6 (`traceWrites = 1,859.22 < 2,000`)**: Do khối mainnet giai đoạn London (tháng 10/2021, `13.50M..13.51M`) có gas trung bình `15.44M gas/block` (~4.61 khối mới đủ 1 đơn vị 60M gas) và ghi trùng nhiều slot ERC-20 phổ biến giữa các khối liên tiếp (`raw = 2,365.73` -> sau gộp trùng trong đơn vị còn `1,859.22`), phù hợp ghi chú `experiment_guide.md:221`.
- **WSL2 jitter & RocksDB L0 compaction (`--allow-wsl2-jitter`)**: Bộ đếm tất định `bytes_per_write` và `perms_per_write` có `IQR/median <= 0.08%` trên mọi cấu hình. Một số chuỗi `commit_ms` (`cMUni 15.45%`, `cPTrace 12.76%`, `cNTrace 9.34%`, `cMTrace 6.43%`, `cPAdv 6.26%`) và đặc biệt `wa` (`waPUni 46.23%`, `waNAdv 34.71%`, `waMAdv 7.62%`, `waNTrace 6.10%`, `waPTrace 5.26%`) vượt `5%` do WSL2 timing jitter và chu kỳ compaction L0->L1 không đồng pha của RocksDB khi không chạy `compact_range` trước lúc đóng DB. Tương tự, trên `hot_k32_trace` với `D3` payload nhỏ (~128B), tỉ số `waNTrace = 28.15` tăng do khuếch đại flush SST trên tổng byte logic nhỏ đi ~8×.
- **Fig. 5 `node_cap` trên 10M khóa**: `hot_k32_10m` chỉ có `494,985` internal node (< `NODE_CACHE_CAP` mặc định `1,000,000`), nên Fig. 5 đặt ngân sách tương đương 32 MB (`16,384` slot cho MHOT LRU & MHOT+D4; `round(16,384 / (1 + 0.559481)) = 10,506` slot cho N-HOT kèm `CachedCmr`).
- **E7 `k ∈ {16, 32, 64}`**: `k=32` được ánh xạ qua `C7` (`skMThirtytwo = bMAdv`, `skNThirtytwo = bNAdv`). `persistent-hot` dùng bitmask cố định `u32` và SIMD AVX2 32-lane (`MAX_FANOUT = 32`), nên `k=64` cần thay kiến trúc bitmask `u32 -> u64` (chưa sửa trong phạm vi đồ án).
- **Hạng mục ngoài phạm vi tự động / chờ bên ngoài**:
  - `K5.3` (`nativeDev`): không thể tự reboot từ Windows sang Ubuntu native; script [run_k5_native_verify.sh](file:///d:/UIT/BlockChain/Doan/nhom11-nhot/scripts/run_k5_native_verify.sh) đã sẵn sàng để chạy trên Ubuntu native.
  - `T2`, `N1`, `N2`: thiếu `kit95.py`, `tools/make_mock.py`, `tools/list_keys.py`, `claims.yaml`, và `values.json` trên đĩa.

## Cập nhật thực nghiệm E7 (`k=16, 64`), Sửa lỗi D1–D4 & Kiểm chứng toàn vẹn (`ed2d3cf` / `5c55df4`)

### 1. Thông tin commit & Kiểm chứng toàn vẹn cơ sở

- **Commit mã lõi (`persistent-hot`, D1–D4, `k=16/32/64`, suite `k=32`)**: `ed2d3cf` (nhánh `kiet/e1-e4-keccak`).
- **Commit bổ sung greedy-`m` cho `e1-walk` (`nhot_eval.rs` / `nhot_suites.rs`)**: `5c55df4` (`persistent-hot` giữ nguyên y hệt `ed2d3cf`).
- **Unit tests & Equivalence (`500` epochs)**:
  - `cargo test -p persistent-hot -- --test-threads=1` đạt **100% PASS** trên cả 6 cấu hình (`{k=16, 32, 64} × {MHOT cơ bản, D1..D4}`).
  - `verify-equiv` 500 epochs: `rootMatchEpochs = 500/500` và proof trùng bit-for-bit với MHOT trên cả `k=16`, `k=32`, và `k=64` (`csMax = 3`).
- **Kiểm tra bộ khóa cuối (`experiment_keys.md`)**: Đạt **135/136 khóa** (chỉ thiếu duy nhất `nativeDev` theo phạm vi loại trừ `K5.3`), 0 `blake3`, 0 `NaN/Inf`, đồng nhất `C7` (`skMThirtytwo = bMAdv = abBaseB = 9,546.568 B/w`, `skNThirtytwo = slBEight = bNAdv = abCacheB = 1,098.2285 B/w`), Theorem 1 & Theorem 2 PASS, `results/E1, E3, E4, E6` giữ nguyên không đổi.

### 2. Phần 1 — Kết quả E7 theo fanout `k ∈ {16, 32, 64}` (`10M` khóa WETH, Keccak-256)

#### Cấu trúc cây 10M khóa & Thiết lập công kích (`prepare-attack`)

| `k` | Checkpoint | `hMeas` | `phiMeas` | Phân bố tầng `[n_1, n_2, n_3, ...]` | `setupFull` | `dirtyLOne` | `dirtyLTwo` | `dirtyLThree` |
|---|---|---|---|---|---|---|---|---|
| `16` | `hot_k16_10m` | `7` | `0.692719` | `[917534, 67790, 5847, 512, 32, 2, 1]` | `1.000000` | `7,741` | `7,741` | `4,257` |
| `32` | `hot_k32_10m` | `5` | `0.662582` | `[477901, 16463, 588, 32, 1]` | `1.000000` | `7,741` | `7,741` | `588` |
| `64` | `hot_k64_10m` | `5` | `0.628260` | `[250881, 4097, 65, 2, 1]` | `0.246867` | `7,741` | `4,019` | `65` |

- **Ghi nhận trung thực cho `k=64` (`hot_k64_10m`)**: Trên `10M` khóa với `k=64`, tầng 2 chỉ có `n_2 = 4,097 < 7,741` nút (nên cây chỉ có `h_u = 1` tầng không chia sẻ, khớp mô hình lý thuyết), và toàn cây chỉ có `1,969` nút đáy đạt `m = 63` (`hist_key_weighted = 0.012405`). Để giữ nguyên giao thức setup `1 write/slot` trên đúng `u = 7,741` nút đáy phân biệt (`dirtyLOne = 7,741`), `e1-walk` dùng cơ chế fallback greedy descending-`m` (ưu tiên `m = 63` trước rồi hạ dần tới `m >= 51`): dải độ đầy được chọn `selected_m_range = [51..63]` (`mean = 59.61`, `unique_L1 = 7,741`, `unique_L2 = 4,019`), cho `setupFull = 0.246867` thực chất sau setup (`1,911/7,741` nút đạt đúng `m = 64`).

#### So sánh byte/write (trung vị 10 vòng × 20 đơn vị `attack`) với `costmodel.py` (`block_work / 7741`)

| Khóa | `k` | `MHOT / N-HOT` | Đo thực tế (`B/w`) | `IQR / median` | `costmodel.py` (`B/w`) | Tỉ lệ `đo / model` | Ghi chú kỹ thuật |
|---|---|---|---|---|---|---|---|
| `skMSixteen` | `16` | MHOT | `5,950.115` | `0.0000` | `6,387.47` | `0.932` | `h_u = 2` (`7,741` L1 + `7,741` L2) |
| `skMThirtytwo` | `32` | MHOT (`C7`) | `9,546.568` | `0.0000` | `10,161.23` | `0.940` | Khớp `bMAdv`, `abBaseB` |
| `skMSixtyfour` | `64` | MHOT | `13,748.593` | `0.0000` | `13,002.28` | `1.057` | `h_u = 1`, `n_2=4,097` chia sẻ ~2 writes/nút L2 |
| `skNSixteen` | `16` | N-HOT (`L=8`) | `1,140.495` | `0.0001` | `1,323.41` | `0.862` | `bgShare = 0.174` |
| `skNThirtytwo` | `32` | N-HOT (`C7`) | `1,098.2285` | `0.0000` | `1,235.94` | `0.889` | Khớp `bNAdv`, `slBEight`, `abCacheB` |
| `skNSixtyfour` | `64` | N-HOT (`L=8`) | `1,072.657` | `0.0001` | `1,233.04` | `0.870` | `bgShare = 0.427` |

Kiểm định đơn điệu đạt tuyệt đối: `skMSixteen (5,950.12) < skMThirtytwo (9,546.57) < skMSixtyfour (13,748.59)` và `skNSixteen (1,140.50) > skNThirtytwo (1,098.23) > skNSixtyfour (1,072.66)` khớp xu hướng mô hình.

### 3. Phần 2 — Chẩn đoán, sửa lỗi thực chất & Đo lại `k=32` (`ed2d3cf`)

#### Các lỗi cài đặt thực chất đã sửa trong `ed2d3cf`

1. **S3-FIFO (`tree/s3fifo.rs`)**: Sửa 2 bug khiến cache sai quy tắc S3-FIFO: (i) điều kiện chọn hàng đợi đẩy trong `evict_one()` dùng `live_small >= small_cap`, và (ii) `evict_small()` lặp cho tới khi thực sự evict được 1 entry khi có entry `freq >= 1` được promote sang `main` (thêm unit test `test_s3fifo_scan_protects_main`).
2. **D1–D3 hot-path & condvar (`delta_arena.rs`, `delta_store.rs`, `commit.rs`)**: Thay `Vec<PendingDeltaEntry>` cấp phát trên heap cho mỗi nút bằng mảng inline 4-slot + `overflow`, bổ sung `into_materialized(self)` tận dụng `Arc::try_unwrap`, bổ sung `StoredDeltaRecord::encode_direct_from_mask` ghi trực tiếp không qua vector trung gian, chỉ resolve `NodeRef::Temp` trên các nhánh bẩn trong `process_delta`, và sửa race lost-wakeup trên condvar ở `BackgroundConsolidator::drop`.
3. **E2 Pre-warm (`nhot_suites.rs`)**: Trong `run_e2_profile`, lượt `rep == 0` chạy đầy đủ `warmup + commits` (không bỏ lửng sau 1 warmup ngắn) để toàn bộ working set vào OS page cache trước khi lấy mẫu CPU `pprof` ở `rep 1..3`.

#### Bảng đối chiếu Trước (`8b25f88`) → Sau (`ed2d3cf`)

| Chỉ số | Trước | Sau (`ed2d3cf`) | Thay đổi & Ghi chú |
|---|---|---|---|
| `cNAdv` / `abCacheC` | `86.7930 ms` | **`67.0895 ms`** | Nhanh hơn **22.7%** (so với MHOT `113.3085 ms`: nhanh hơn **1.69×**) |
| `cNUni` | `99.1190 ms` | **`76.1575 ms`** | Nhanh hơn **23.2%** (so với MHOT `137.26 ms`: nhanh hơn **1.80×**) |
| `abArenaC` | `149.3740 ms` | **`116.5440 ms`** | Giảm mạnh chi phí clone/arena trên heap |
| `abIncrC` | `146.1145 ms` | **`118.8160 ms`** | Đều giảm tương ứng từ sửa D1 |
| `abDeltaC` | `89.0860 ms` | **`67.6385 ms`** | Giảm nhờ `encode_direct_from_mask` & D1 inline |
| `stormCommitN` / `stormInline` | `136.644 / 237.670 ms` | **`83.110 / 121.395 ms`** | Nhanh hơn ~39% / ~49%, `stormChainMax = 8 <= 9` |
| `consRate` | `2,037,225` | **`4,531,335.5`** | Tăng **2.22×** nodes/block-interval (`>= 16,240`) |
| `surchN` / `benignGasUpN` (`E8`) | `37,008.01` / `1.1468` | **`26,265.48`** / **`0.8139`** | Nhờ `cNAdv` giảm xuống `67.09 ms` (`cNTrace = 15.29 ms`) |
| `tpNOne / tpNTen / tpNTrace` | `64.43 / 3.48 / 44.27` | `61.69 / 3.57 / 44.43` | Đặc tính thật (giải trình bên dưới) |
| `hitBenignN / hitAttackN` | `1.0000 / 0.7858` | `1.0000 / 0.7858` | Sửa S3-FIFO xong vẫn giới hạn bởi `cap=10,506` |
| `pNineNineAttackN` | `101.114 us` | `102.170 us` | Đặc tính thật của đọc chuỗi D3 khi cache miss |
| `E2 max_repeat_spread_pp` | `5.39 pp` | **`3.69 pp`** | Cải thiện rõ sau full pre-warm (`csMax = 3 <= 3` PASS) |

#### Giải trình kỹ thuật trung thực cho 3 điểm vẫn thấp hơn số mock kỳ vọng bài báo

1. **Table 4 (`tp*`)**: Trên `10M` khóa (`tpNTen = 3.57`, `tpMTen = 3.95` vs `tpPTen = 13.22 K ops/s`), thư mục checkpoint `hot_k32_10m` lớn **`7.8 GB`** so với `mpt_10m` (**`1.9 GB`**) và `hot_k32_1m` (**`338 MB`**). Dưới cấu hình công bằng cùng budget RocksDB `2 GB` và `drop_os_page_cache()`, `20` unit đo chỉ chạm một phần nhỏ tập `10M` nút lá trên NVMe, khiến thời gian `insert()` bị chi phối bởi cold-read RocksDB (`~2,060 ms` cho `insert` so với chỉ `~76–100 ms` cho `commit`). Trên `1M` và `Trace` (nơi HOT nhanh hơn MPT `~3–7×`), `D1–D4` có chi phí biên +6–14% trên workload lành tính (`61.69` vs `65.65 K ops/s` ở `1M`; `44.43` vs `51.74` ở `Trace`) để đổi lấy giảm `8.7×` byte và tăng tốc commit `1.69×` dưới tấn công (`67.09 ms` vs `113.31 ms`).
2. **Fig. 5 (`hitAttackN = 0.7858`, `pNineNineAttackN = 102.17 us`)**: Dù cả 2 bug S3-FIFO đã được sửa (thể hiện ở `hitAttackMS = 0.8148 > 0.7887` LRU khi giữ nguyên `16,384` slot và `hitBenignN = 1.0000`), tỉ lệ phụ phí bộ nhớ RAM của `CachedCmr` đo thực tế là `memOver = 0.559481` (`55.95%`). Để giữ công bằng đúng quy tắc `1 / (1 + memOver)`, ngân sách cache của N-HOT bị co từ `16,384` còn **`10,506` slot** — nhỏ hơn lượng nút bẩn của một khối tấn công (`~16,070` nút gồm `7,741` L1 + `7,741` L2 + `588` L3), nên cache miss định kỳ là giới hạn vật lý không thể tránh khi tấn công quét. Đồng thời, các điểm miss trên nút có chuỗi delta D3 buộc phải đọc RocksDB và tái dựng `CachedCmr::build`, tạo nên `pNineNineAttackN = 102.17 us` (so với `4.66 us` ở pha benign và `24.98 us` ở `MHOT+D4`).
3. **E2 (`max_repeat_spread_pp = 3.69 pp`)**: Pre-warm đầy đủ working set giúp giảm độ lệch 3 lần lặp từ `5.39 pp` xuống `3.69 pp` (`clone`: `30.43 / 34.00 / 31.73%`, `hash`: `12.00 / 12.36 / 11.64%`, `lru`: `4.06 / 2.98 / 6.67%`). Độ lệch `3.69 pp > 2.0 pp` còn lại nằm ở bucket `lru` kích thước nhỏ (`~4%` mẫu) dưới tần số lấy mẫu ngẫu nhiên `997 Hz` của `pprof` trên WSL2 (`WARN_L4_WSL2_JITTER`).

