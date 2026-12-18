# Phân tích Cải tiến của N-HOT và Các Điểm Chưa Đạt Được (Dựa trên Kết quả Thực nghiệm `5048bc6`)

> **Nguồn dữ liệu**: Toàn bộ số liệu trong tài liệu này được trích xuất trực tiếp từ kết quả đo chạy lại hoàn toàn từ đầu trên **một commit đóng băng duy nhất `5048bc6`** (`--hash-algo keccak`, máy `ryzen7-h260-wsl2`, thư mục làm việc `/home/unean/exp`, xác thực 100% single-commit provenance qua `3,952` bản ghi raw và `results/E1..E8/*.{jsonl,csv}` + `figures/data/cache.csv`). Tài liệu tuân thủ trung thực tuyệt đối: không bỏ số xấu, không hạ chuẩn công bằng, nêu rõ cả cải tiến thực chất lẫn giới hạn vật lý.

---

## 1. Bối cảnh & Độ phủ Thực nghiệm (`5048bc6`)

- **Vấn đề gốc của MHOT (`k=32`)**: Mỗi khi commit một block có `u` khóa ghi, MHOT sao chép (clone), băm lại toàn bộ `P(m) - 1` nút trong cây nén nội bộ + content hash, và tuần tự hóa/ghi `B(m) = 80 + 48m` byte cho mọi nút bẩn bất kể chỉ `1` nhánh con thay đổi. Dưới tấn công phân tán (`u = 7,741` ghi/60M gas vào nút đáy đầy `m = 32`), MHOT khuếch đại lên **`9,546.57 B/ghi`** và **`70.51 hoán vị Keccak/ghi`** (thực đo trên `hot_k32_10m` compacted `2.6 GB`, thỏa mãn cận Theorem 1 `<= 10,171 B/ghi`, `<= 71 perms/ghi`).
- **Sửa lỗi & Đồng bộ Khóa Dữ liệu Cây**:
  - Đã kiểm tay 1-1 `audit-single-write` (`MPT`: `8,091 B / 22 perms`; `MHOT`: `17,184 B / 136 perms`).
  - Khóa toàn bộ 16 gốc cây (`1M`, `10M`, `30M`, `trace`, `*_atk` cho `k=16, 32, 64` và `MPT`) và 6 tệp binary trace/attack bằng `scripts/expected_checkpoint_roots.json` (và đóng gói tại `D:\nhot_shared_exp\nhot_exp_data.tar`) để Ubuntu native chạy đối chứng trên **cùng dữ liệu cây bit-for-bit**.
- **Độ phủ**: Đạt **135 / 136 khóa** trong `experiment_keys.md` trên WSL2 (`E1`–`E8` + `Fig. 5`), chỉ thiếu duy nhất `nativeDev` (`K5.3` Ubuntu native).

---

## 2. Những Cải tiến Thực chất của N-HOT (Từ D1–D4)

### 2.1. Giảm mạnh Byte, Phép băm và Thời gian Commit dưới Mọi Workload (`Table 2`, `k=32`)

| Chỉ số (`k=32, 10M` khóa, `60M gas/unit`) | `MPT` | `MHOT` | `N-HOT (D1..D4, L=8)` | Cải tiến `N-HOT / MHOT` | Cải tiến `N-HOT / MPT` |
|---|---:|---:|---:|---|---|
| **Bytes/write — Attack (`b*Adv`)** | `2,632.97 B` | `9,546.57 B` | **`1,098.27 B`** *(<=4,884)* | **Giảm 8.69×** (`-88.5%`) | **-2.40×** |
| **Bytes/write — Uniform (`b*Uni`)** | `3,349.81 B` | `7,253.81 B` | **`827.72 B`** | **Giảm 8.76×** | **-4.05×** |
| **Bytes/write — Trace (`b*Trace`)** | `2,528.72 B` | `5,074.23 B` | **`655.69 B`** | **Giảm 7.74×** | **-3.86×** |
| **Keccak perms/write — Attack (`h*Adv`)** | `7.49` | `70.51` | **`18.01`** *(<=108)* | **Giảm 3.92×** (`-74.5%`) | `+2.40×` |
| **Keccak perms/write — Uniform (`h*Uni`)** | `9.74` | `60.68` | **`15.91`** | **Giảm 3.81×** | `+1.63×` |
| **Keccak perms/write — Trace (`h*Trace`)** | `7.76` | `44.27` | **`12.17`** | **Giảm 3.64×** | `+1.57×` |
| **Commit time — Attack (`c*Adv`)** | `211.92 ms` | `101.86 ms` | **`50.59 ms`** | **Nhanh hơn 2.01×** (`-50.3%`) | **Nhanh hơn 4.19×** |
| **Commit time — Uniform (`c*Uni`)** | `3,609.87 ms` | `143.13 ms` | **`69.92 ms`** | **Nhanh hơn 2.05×** (`-51.1%`) | **Nhanh hơn 51.6×** |
| **Commit time — Trace (`c*Trace`)** | `308.38 ms` | `23.82 ms` | **`12.24 ms`** | **Nhanh hơn 1.95×** (`-48.6%`) | **Nhanh hơn 25.2×** |
| **RocksDB WA — Attack (`wa*Adv`, 200u)** | `2.132` *(20u)* | `2.452` | `2.480` | Tương đương (`+1.2%`) | `+16.3%` |
| **RocksDB WA — Uniform (`wa*Uni`, 200u)** | `2.121` *(20u)* | `2.915` | **`1.935`** | **Giảm 33.6% WA** | **-8.8% WA** |
| **RocksDB WA — Trace (`wa*Trace`, 200u)** | `10.665` *(20u)* | **`2.585`** | `4.090` | Cao hơn `1.58×` | **Giảm 2.61×** |

### 2.2. Đóng góp Từng Cơ chế (`Table 5` Ablation trên `Attack`, `k=32`)

| Cấu hình | Bytes/write | Perms/write | Commit (ms) | Tác động chính |
|---|---:|---:|---:|---|
| Baseline **MHOT** (`abBase*`) | `9,546.57` | `70.51` | `101.86` | Sao chép & tuần tự hóa full node mỗi commit |
| `+ D1` (`abArena*`, Handle Arena) | `6,364.38` | `70.51` | `105.99` | Giảm 33.3% payload logic nhưng vẫn đọc/serialize full node |
| `+ D1 + D2` (`abIncr*`, Incr. CMR) | `6,364.38` | **`18.01`** | `100.09` | Cắt **74.5%** phép hoán vị Keccak (`70.51 -> 18.01`) |
| `+ D1 + D2 + D3` (`abDelta*`, Delta DB) | **`1,098.27`** | `18.01` | **`52.06`** | Cắt tiếp **82.7%** byte ghi (`-88.5%` tổng) và giảm commit **2×** |
| **Full `N-HOT` (`D1..D4`, `abCache*`)** | **`1,098.27`** | **`18.01`** | **`50.59`** | Giữ tối ưu byte/hash + S3-FIFO slab ổn định |

*(Phân tích tách pha `VĐ-10`: Dưới tấn công, `MHOT` tốn `112.76 ms` commit trong đó `merkle_hash = 21.53 ms`, `db_write = 71.63 ms`. `N-HOT` cắt `merkle_hash` xuống `8.88 ms` (`-58.8%`) và `db_write` xuống `29.14 ms` (`-59.3%`), đưa tổng commit xuống `52.74 ms` mặc định.)*

### 2.3. Throughput Lành tính (`Table 4 Warm`) — N-HOT Vượt cả MHOT & MPT trên Cả 3 Quy mô

| Chế độ | Quy mô | `MPT` | `MHOT` | `D1` | `N-HOT` |
|---|---|---:|---:|---:|---:|
| **Warm (Chính thức)** | `1M` | `30.27` | `71.75` | `72.68` | **`92.46` K ops/s** (`+28.9%` vs MHOT, `3.05×` vs MPT) |
| **Warm (Chính thức)** | `10M` | `13.27` | `33.55` | `33.02` | **`35.44` K ops/s** (`+5.6%` vs MHOT, `2.67×` vs MPT) |
| **Warm (Chính thức)** | `Trace` | `31.48` | `59.14` | `57.21` | **`61.06` K ops/s** (`+3.3%` vs MHOT, `1.94×` vs MPT) |
| Cold (`drop_caches`) | `1M` | `23.63` | `44.09` | `43.37` | **`45.32` K ops/s** |
| Cold (`drop_caches`) | `10M` | `2.15` | **`3.43`** | `3.42` | `3.38` K ops/s *(bị nghẽn I/O NVMe lạnh)* |
| Cold (`drop_caches`) | `Trace` | `5.85` | **`6.15`** | `6.09` | `5.95` K ops/s |

- Ở `10M` warm (`VĐ-11`), `insert()` của `MHOT` mất `1,106.26 ms` do clone full node & LRU; `D1` hạ xuống `126.20 ms` (`-8.8×`) và `N-HOT` giảm tiếp `commit` xuống `62.36 ms` (`total = 225.33 ms` vs `1,282.72 ms`).

### 2.4. Mở rộng theo Fan-out `k ∈ {16, 32, 64}`, Repricing `E8`, Storm & Tương thích

- **Triệt tiêu phụ thuộc `k` (`E7`)**:
  - `MHOT` phình mạnh: `5,950.12 B` (`k=16`) -> `9,546.57 B` (`k=32`) -> `13,748.59 B` (`k=64, 10M`) -> **`15,373.70 B`** (`k=64, 30M`, điều kiện `h_u=2` đầy đủ tương đương `k=16, 32`).
  - `N-HOT` giữ phẳng: `1,140.50 B` (`k=16`) -> `1,098.27 B` (`k=32`) -> `1,072.66 B` (`k=64, 10M`) -> **`1,278.55 B`** (`k=64, 30M`, **giảm `12.02×` byte và `5.54×` Keccak perms so với MHOT**).
- **Repricing `E8` (`VĐ-13`, 2 cột) & Chuẩn hóa Mật độ Ghi `4.1636×` (`VĐ-12`)**:
  - `ampT` thô (`cAdv / cTrace`): MHOT `4.276×`, **N-HOT `4.132×`**; sau chuẩn hóa mật độ ghi (`7741 / 1859.22 = 4.1636×`), chi phí commit/ghi của N-HOT là **`0.992×`** (`6.54` vs `6.59 us/w`), còn MHOT là `1.027×`, và chênh lệch trễ tuyệt đối `cAdv - cTrace` giảm một nửa (`78.04 ms -> 38.35 ms`).
  - Kết quả repricing: **`surchN < surchM` ở cả 2 cột**: `24,273.23 < 25,386.47` gas (`benignGasUpN = 0.7522 < 0.7867`) tại `g_atk = 7,750`, và `26,469.66 < 27,683.63` gas (`0.8202 < 0.8578`) tại `gAtkMeas = 8,451.28` (`E3` Anvil fork với `--steps-tracing`).
- **Consolidation Storm (`L=8`) & Tương thích**: `stormCommitN = 65.71 ms` (nhanh hơn **2.21×** `stormInline = 145.16 ms`), `stormChainMax = 8 <= 9`, `maxChainSeen = 7 <= 8`, `bgShare = 80.31%`; `verify-equiv` đạt **`500 / 500`** bit-for-bit ở cả `k = 16, 32, 64` (`proofB = 2,274 B`).

---

## 3. Các Giới hạn Thực tế Còn Tồn tại (Báo cáo Trung thực)

1. **Phụ phí RAM Cache `memOver = 55.43%` & Đọc Lạnh Delta (`Fig. 5`, `p99AttackN`)**:
   - Trên cùng ngân sách RAM (`C_ram = round(C_slot / 1.5543)`), số slot cache của N-HOT giảm ~`35.7%` (tại điểm chính `p2`: `9,900 -> 6,369` slot). N-HOT thắng ở benign (`hitBenignN = 0.9914 > 0.9763`), ngang ở attack `p2` (`0.7201` vs `0.7213`) và đạt `hitAttack = 1.0000` từ `p10` trở lên (equal-RAM) hoặc `0.9995` từ `p5` (same-slot); tuy nhiên khi cache tràn ở ngưỡng nhỏ (`p1, p2`, và `p5 equal-RAM`), miss chuỗi delta `D3` đẩy `p99AttackN` lên **`110.1–128.4 us`** (so với `28.7–30.4 us` của MHOT), trước khi giảm sâu xuống **`6.79–6.92 us`** khi `cap >= 10%` (`31,846+` slot).
2. **RocksDB Write Amplification trên `Trace` (`waNTrace = 4.090` vs `waMTrace = 2.585`)**:
   - Dù N-HOT giảm WA **33.6%** trên `Uniform` (`2.915 -> 1.935`) và giữ ngang trên `Attack` (`2.480` vs `2.452`), trên `Trace` payload logic rất nhỏ (`655.69 B/w`, ít hơn MHOT `7.74×`) khiến metadata/compaction nền RocksDB giữ WA tương đối ở mức `4.090` (tổng byte ghi đĩa vật lý vẫn thấp hơn MHOT `~4.9×`).
3. **Dao động Thời gian WSL2 (`iqrMax = 0.2279`) & Tuyến tính (`linDev = 1.9393`)**:
   - Do Hyper-V/WSL2 và `cNTrace`/`cMTrace` đã rất nhỏ (`12–24 ms`), biến động lập lịch trên cửa sổ `20` đơn vị tạo `cMAdv IQR/med = 0.2279` (trong khi cửa sổ `200` đơn vị cho WA IQR `0.00%–4.29%` và commit IQR `2.95%–6.20%` với `uni`/`atk`).
   - `linDev_nhot = 0.1438` và `linDev_mhot = 0.1735` cho thấy HOT/N-HOT scaling rất đều theo tuyến tính affine (`c₀ ≈ 12 ms` nền flush); riêng `MPT` bị `linDev_mpt = 1.9393` do `20` đơn vị warmup tại `0.5×` giữ tập nhánh ấm ít ổn định hơn `1×` (`1,192.84 ms` vs `811.64 ms`).
4. **Chưa chạy trực tiếp Ubuntu Native (`nativeDev`)**: K5.3 chạy trên môi trường Ubuntu native ngoài WSL2 (đã chuẩn bị sẵn `scripts/run_k5_native_verify.sh`, `scripts/expected_checkpoint_roots.json` và gói cây dùng chung `D:\nhot_shared_exp\nhot_exp_data.tar`).
