# Phân tích Cải tiến của N-HOT và Các Điểm Chưa Đạt Được (Dựa trên Kết quả Thực nghiệm)

> **Nguồn dữ liệu**: Toàn bộ số liệu trong tài liệu này được trích xuất trực tiếp từ kết quả đo thực tế (`--hash-algo keccak`, máy `ryzen7-h260-wsl2`, commit `51028fb`–`6426725`) lưu tại `results/E1..E8`, `results/LOG.md` và `figures/data/cache.csv`. Tài liệu giữ nguyên tính trung thực kỹ thuật: ghi nhận cả phần vượt trội lẫn các hạng mục chưa đạt kỳ vọng hoặc chưa hoàn tất.

---

## 1. Bối cảnh Bài toán & Tổng quan Độ phủ Dữ liệu

- **Vấn đề gốc của MHOT**: Mỗi khi commit một block có `u` khóa ghi, MHOT sao chép (clone), băm lại toàn bộ CMR `P(m) - 1` nén + content hash, và tuần tự hóa/ghi đầy đủ `B(m) = 80 + 48m` byte cho **mọi nút bẩn** bất kể chỉ `1` hay `c_s` nhánh con thay đổi. Dưới tấn công phân tán (`u = 7,741` ghi/60M gas vào nút đáy đầy `m = 32` có tổ tiên tầng 1 & 2 phân biệt), MHOT bị khuếch đại lên **`9,546.57 B/ghi`** và **`70.51 hoán vị Keccak/ghi`** (thực đo trên 10M khóa WETH, đúng với cận Theorem 1 `≤ 10,171 B/ghi`, `≤ 71 perms/ghi`).
- **Độ phủ thực nghiệm hiện tại**: Đã hoàn thành **135 / 136 khóa** trong `experiment_keys.md` trên WSL2 (`E1`–`E8` + `Fig. 5`), chỉ thiếu duy nhất **`nativeDev`** (`K5.3`, chạy trên Ubuntu native).

---

## 2. Những Cải tiến Đạt được của N-HOT (Từ D1–D4 và Thực nghiệm)

### 2.1. Giảm mạnh Chi phí Commit dưới Tấn công và Mọi Workload (`Table 2`, `Theorem 2`)

| Chỉ số (10M khóa, `k=32`, 60M gas/unit) | MHOT | N-HOT (`D1..D4`, `L=8`) | Mức cải tiến của N-HOT |
|---|---:|---:|---|
| **Bytes/write — Attack (`b*Adv`)** | `9,546.57 B` | **`1,098.23 B`** | **Giảm 8.69×** (dưới cận Theorem 2 `4,884 B`) |
| **Bytes/write — Uniform (`b*Uni`)** | `7,253.81 B` | **`826.92 B`** | **Giảm 8.77×** |
| **Bytes/write — Trace (`b*Trace`)** | `5,074.23 B` | **`654.95 B`** | **Giảm 7.75×** |
| **Keccak perms/write — Attack (`h*Adv`)** | `70.51` | **`18.01`** | **Giảm 3.92×** (dưới cận Theorem 2 `108`) |
| **Keccak perms/write — Uniform (`h*Uni`)** | `60.68` | **`15.91`** | **Giảm 3.81×** |
| **Keccak perms/write — Trace (`h*Trace`)** | `44.27` | **`12.17`** | **Giảm 3.64×** |
| **Commit time — Attack (`c*Adv`)** | `113.31 ms` | **`67.09 ms`** | **Nhanh hơn 1.69×** (giảm `40.8%`) |
| **Commit time — Uniform (`c*Uni`)** | `137.26 ms` | **`76.16 ms`** | **Nhanh hơn 1.80×** (giảm `44.5%`) |
| **Commit time — Trace (`c*Trace`)** | `19.30 ms` | **`15.29 ms`** | **Nhanh hơn 1.26×** (giảm `20.8%`) |

- **Hệ số khuếch đại thời gian `Attack / Trace` (`ampT*`)**: giảm từ **`5.87×`** ở MHOT (`113.31 / 19.30`) xuống **`4.39×`** ở N-HOT (`67.09 / 15.29`), và so với MPT (`392.71 ms` khi bị tấn công), N-HOT commit nhanh hơn **5.85×**.
- **Phụ phí gas thay thế (E8 `repricing_audit`)**: Mức surcharge cần thiết để cân bằng `cAdv / cTrace` giảm từ `surchM = 37,741.28` gas (`benignGasUp = 1.1695`) xuống `surchN = 26,265.48` gas (`benignGasUpN = 0.8139`).

### 2.2. Đóng góp Từng Cơ chế (`Table 5` Ablation trên `Attack`, `k=32`)

| Cấu hình | Bytes/write | Perms/write | Commit (ms) | Đóng góp đo được |
|---|---:|---:|---:|---|
| Baseline **MHOT** | `9,546.57` | `70.51` | `113.31` | Mốc đối chiếu (`c7`: `abBase*`) |
| `+ D1` (Handle Arena + inline delta) | `6,364.38` | `70.51` | `116.54` | Bỏ clone bản đầy đủ (`-33.3%` byte), nhưng commit vẫn phải đọc/hợp nhất toàn bộ nút |
| `+ D1 + D2` (Incremental CMR) | `6,364.38` | `18.01` | `118.82` | Cắt **74.5%** số hoán vị Keccak (`70.51 → 18.01`) |
| `+ D1 + D2 + D3` (Delta records + Consolidator) | **`1,098.23`** | `18.01` | **`67.64`** | **Bước nhảy quyết định**: giảm tiếp **82.7%** byte (`-88.5%` tổng) và giảm commit từ `118.82 ms → 67.64 ms` |
| `+ D1..D4` (**N-HOT** hoàn chỉnh) | **`1,098.23`** | `18.01` | **`67.09`** | Giữ mức tối ưu byte/perms, giảm nhẹ commit nhờ slab S3-FIFO |

*(Nhận xét từ thực nghiệm: Trong sửa lỗi ở commit `ed2d3cf`, việc chuyển `Vec<PendingDeltaEntry>` sang mảng inline 4-slot trong `D1`, ghi trực tiếp `encode_direct_from_mask` trong `D3` và sửa `condvar` đã kéo `cNAdv` giảm từ `86.79 ms` xuống **`67.09 ms`** — tức cải thiện riêng **22.7%** thời gian commit so với bản cài đặt N-HOT đầu tiên).*

### 2.3. Chống Bão Hợp nhất (`Consolidation Storm`) & Khả năng Mở rộng theo Fan-out `k` (`E7`)

1. **Consolidation Storm (`L=8`, `7,741` nút đầy chuỗi đồng loạt)**:
   - Commit nền của N-HOT (`stormCommitN`): **`83.11 ms`**, nhanh hơn **31.5%** so với hợp nhất đồng bộ trong commit (`stormInline = 121.40 ms`).
   - Độ dài chuỗi tối đa quan sát trong bão: **`stormChainMax = 8 ≤ L + 1 = 9`** (khớp Corollary 2).
   - Tốc độ rút hàng đợi của Background Consolidator: **`consRate = 4,531,335.5` nút/khoảng block** (`377,611.3` nút/s, vượt xa ngưỡng tối thiểu `D_max = 16,240` nút).
   - Tỉ lệ byte chuyển sang luồng nền (`bgShare`): **`80.31%`** (`0.8031`), giải phóng đường găng commit.
2. **Triệt tiêu phụ thuộc vào fan-out `k ∈ {16, 32, 64}` (`E7`)**:
   - **MHOT** phình mạnh theo `k`: `5,950.12 B` (`k=16`) → `9,546.57 B` (`k=32`) → `13,748.59 B` (`k=64`).
   - **N-HOT** giữ chi phí **gần phẳng / giảm nhẹ**: `1,140.50 B` (`k=16`) → `1,098.23 B` (`k=32`) → `1,072.66 B` (`k=64`), chứng minh bằng thực nghiệm rằng chi phí commit của N-HOT độc lập với độ rộng nút `k` (nhờ vậy cho phép nâng `k` để làm phẳng trie mà không mở rộng bề mặt tấn công).
3. **Đánh đổi chuỗi `L ∈ {2, 4, 8, 16, 32}` (`E7`)**:
   - Tăng `L` kéo bytes/write từ `2,486.82 B` (`L=2`) xuống `1,098.23 B` (`L=8`) và `939.16 B` (`L=16`), sau đó bão hòa ở `955.14 B` (`L=32`).
   - Độ trễ đọc lạnh `p99` tăng từ `98.90 us` (`L=2`) → `145.94 us` (`L=8`) → `465.63 us` (`L=32`). Mức chọn **`L = 8`** là điểm cân bằng hợp lý (giữ `maxChainSeen = 7 ≤ 8`, đọc điểm trung bình `readRatio = 1.1417×`).
4. **Tương thích Tuyệt đối (`Theorem 3`)**:
   - `verify-equiv`: **`500 / 500` epoch** trùng bit-for-bit cả root hash lẫn single-key proof giữa N-HOT và MHOT trên cả 3 fan-out **`k = 16`, `k = 32`, và `k = 64`**.
   - Kích thước proof giống hệt nhau: **`proofB = 2,266 B`**, thời gian verify **`verifyUs = 12.904 us`**.

---

## 3. Những Gì Chưa Đạt Được / Lệch Kỳ Vọng qua Kết quả Thực nghiệm

### 3.1. Hiệu năng Ghi Lành tính (`Table 4` / `RQ5`) Chưa Vượt MHOT

| Cấu hình | `1M` keys (`K ops/s`) | `10M` keys (`K ops/s`) | `Trace` (`K ops/s`) |
|---|---:|---:|---:|
| **MPT** | `20.08` | **`13.22`** | `6.29` |
| **MHOT** | **`65.65`** | `3.95` | **`51.74`** |
| **MHOT + D1 (Arena)** | `61.55` | `3.75` | `39.62` |
| **N-HOT (`D1..D4`)** | `61.69` | `3.57` | `44.43` |

- **Điểm chưa đạt**: Bản thảo kỳ vọng N-HOT nhanh hơn MHOT trên *mọi* workload lành tính (`RQ5`), nhưng thực đo cho thấy **N-HOT chậm hơn MHOT ~6.0% ở `1M` (`61.69` vs `65.65`), ~9.6% ở `10M` (`3.57` vs `3.95`), và ~14.1% ở `Trace` (`44.43` vs `51.74`)**. Ngoài ra, trên `10M`, cả MHOT (`3.95`) và N-HOT (`3.57`) đều chậm hơn MPT (`13.22`).
- **Nguyên nhân kỹ thuật đo được**:
  1. Ở `10M` với cấu hình công bằng (`drop_os_page_cache()` + RocksDB cache `2 GB`), checkpoint `hot_k32_10m` lớn **`7.8 GB`** (gấp `4.1×` `mpt_10m` `1.9 GB`), nên thời gian `insert()` bị chi phối bởi **cold-read NVMe** (`~2,060 ms` cho `insert` so với chỉ `~76–100 ms` cho `commit`).
  2. Trên `1M` và `Trace` (nơi nút nằm gọn trong RAM), các thao tác duy trì cấu trúc `D1` (tra/nạp vào delta arena), `D2` (`CachedCmr`), `D3` (tái dựng chuỗi delta khi đọc) và `D4` (S3-FIFO) tạo ra **chi phí biên `6–14%`** trên throughput lành tính so với đường thẳng của MHOT.

### 3.2. Hiệu quả Cache dưới Tấn công (`Fig. 5` / `RQ3`) Bị Giới hạn bởi Phụ phí RAM `memOver`

- **Số liệu thực đo**:
  - `MHOT` (LRU, `cap = 16,384`): `hitBenignM = 1.0`, `hitAttackM = 0.7887`, `p99AttackM = 25.51 us`.
  - `MHOT + D4` (S3-FIFO riêng lẻ, `cap = 16,384`): `hitAttackMS = 0.8148` (tốt hơn LRU `2.61` điểm phần trăm, `p99 = 24.98 us`).
  - `N-HOT` (S3-FIFO + `CachedCmr` + `D3`, `cap = 10,506`): `hitBenignN = 1.0`, **`hitAttackN = 0.7858`**, **`p99AttackN = 102.17 us`**.
- **Điểm chưa đạt**: Khi chuẩn hóa theo **cùng ngân sách bộ nhớ RAM**, `CachedCmr` làm kích thước nút trong cache của N-HOT tăng thêm **`memOver = 55.95%`** (`0.559481`, cao hơn mức giả định `38%`), buộc số slot cache của N-HOT phải co từ `16,384` xuống **`10,506` slot**. Vì `10,506 < 16,070` nút bẩn phát sinh trong một khối tấn công, ngay cả sau khi sửa đúng 2 lỗi của S3-FIFO (`ed2d3cf`), N-HOT vẫn bị tràn hàng đợi và miss định kỳ (`hitAttackN = 0.7858`, thấp hơn nhẹ so với `hitAttackM = 0.7887`). Đồng thời, khi bị cache miss trên nút có chuỗi delta `D3`, N-HOT phải đọc nhiều bản ghi từ RocksDB và tái dựng `CachedCmr`, đẩy **`p99AttackN` lên `102.17 us`** (gấp `~4×` so với `25.51 us` của MHOT).

### 3.3. RocksDB Write Amplification Trên Trace (`waNTrace`) & Độ ổn định Thời gian (`iqrMax`, `linDev`)

- **Write Amplification trên Trace (`waNTrace = 28.01`)**: Mặc dù byte logic truyền xuống RocksDB ở N-HOT giảm `7.75×` so với MHOT (`654.95 B` vs `5,074.23 B`), các bản ghi delta `D3` kích thước nhỏ (~128 B) lại kích hoạt flush SST/compaction trên nền có mẫu số byte logic rất nhỏ, khiến tỉ số khuếch đại ghi vật lý của RocksDB vọt lên **`28.01`** (so với `6.76` của MHOT).
- **Độ ổn định trên WSL2 (`iqrMax = 0.4623`, `linDev = 0.1778`)**: Các bộ đếm logic (`bytes/write`, `perms/write`) rất ổn định (`IQR/median ≤ 0.08%`), nhưng thời gian commit (`cMUni 15.45%`, `cPTrace 12.76%`, `cNTrace 9.34%`), RocksDB `WA` (`waPUni 46.23%`, `waNAdv 34.71%`), tuyến tính `linDev = 17.78%` và CPU profile `E2` (`max_repeat_spread_pp = 3.69 pp` ở bucket nhỏ `lru ~4%`) đều vượt ngưỡng mục tiêu `5%` / `2 pp` do biến động I/O của WSL2 và chu kỳ compaction L0→L1 của RocksDB.

### 3.4. Đặc trưng Thực tế của Phân phối Cây & Trace Đầu vào Khác Giả định Lý thuyết

- **E4 `piFull = 0.038332 < 0.05` (trạng thái 10M, `k=32`)**: Ở đúng quy mô `10M` khóa Keccak-256, cây vừa trải qua sóng tách nút ($2^{18} \to 2^{19}$), làm tỉ lệ nút đáy `m = 31` chỉ còn `histFull = 2.28%` và xác suất lấp đầy `piFull_any_fill = 0.038332` (`piFull_strict = 0.010726`). Điều này khiến việc tìm slot tấn công tốn nhiều mẫu hơn mô hình lý thuyết (`phiMeas = 0.663` vs `0.75`).
- **E7 `k = 64` ở quy mô `10M` khóa (`setupFull = 0.2469`, `h_u = 1`)**: Khi `k = 64` trên `10M` khóa, số nút tầng 2 chỉ còn `n_2 = 4,097 < 7,741` (nên tấn công chỉ có 1 tầng không chia sẻ ở đáy, và toàn cây chỉ có `1,969` nút đạt `m = 63`). Việc phải dùng cơ chế chọn tham lam giảm dần (`m ∈ [51..63]`) cho `setupFull = 0.246867` thay vì `1.0`.
- **E6 `traceWrites = 1,859.22 < 2,000`**: Khối Ethereum giai đoạn London (`13.50M–13.51M`) có gas trung bình `15.44M/block` (~4.61 khối mới đủ 1 đơn vị `60M gas`) và trùng lặp nhiều slot ERC-20 phổ biến giữa các khối liên tiếp (`2,365.73` ghi thô → `1,859.22` khóa phân biệt).

### 3.5. Hạng mục Chưa Hoàn tất Ngoài Phạm vi WSL2

1. **Đo đối chiếu Ubuntu native (`K5.3` / `nativeDev`)**: Chưa chạy trực tiếp trên Ubuntu dual-boot (hiện mới đạt **135/136 khóa**).
2. **Đồng bộ & Kiểm định Bản thảo LaTeX (`T2`, `N1`, `N2`)**: Các file `values.json`/`values.tex` trong `overleaf-nhot` vẫn là bản mock cũ (thiếu bộ công cụ `kit95.py`, `tools/make_mock.py`, `claims.yaml`), chưa nạp 135 khóa thật, chưa vẽ lại các biểu đồ `Fig. 4–6`, và **chưa cập nhật văn phong/khẳng định** ở các mục bị lệch thực đo (`RQ3`, `RQ5`, `piFull`, `memOver`, `iqrMax`, `linDev`).

---

## 4. Kết luận Tổng quát

- **Cốt lõi bảo mật (RQ1, RQ4, Theorem 2, Theorem 3) ĐẠT XUẤT SẮC**: N-HOT chứng minh thành công trên thực nghiệm khả năng **giảm `8.69×` byte commit, `3.92×` hoán vị Keccak, tăng tốc commit `1.69×` dưới tấn công**, giữ nguyên **bit-for-bit root & proof** ở cả `k ∈ {16, 32, 64}`, loại bỏ phụ thuộc vào fan-out `k`, và xử lý trơn tru consolidation storm (`stormChainMax = 8 ≤ 9`).
- **Điểm đánh đổi chưa đạt trọn vẹn nằm ở chi phí thường xuyên & bộ nhớ (RQ3, RQ5)**: Phụ phí RAM `55.95%` của `CachedCmr`, chuỗi delta `D3` khi cache miss (`p99 = 102.17 us`, `waNTrace = 28.01`), và chi phí biên `6–14%` trên throughput lành tính cho thấy N-HOT là một cơ chế **đánh đổi bộ nhớ/đọc lạnh để triệt tiêu khuếch đại commit**, chứ chưa thể vượt MHOT đồng thời trên mọi trục hiệu năng lành tính như kỳ vọng mock ban đầu.
