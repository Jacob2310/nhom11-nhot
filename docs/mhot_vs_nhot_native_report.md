# Báo cáo Kỹ thuật Chi tiết: So sánh MHOT và N-HOT trên Bộ dữ liệu Thực nghiệm Ubuntu Native (`commit = 46c578d`)

> **Phạm vi & Nguồn chuẩn**: Tài liệu này thực hiện phân tích và đối chiếu toàn diện giữa **MHOT** (Merkle Height-Optimized Trie) và **N-HOT** (Non-amplifying Height-Optimized Trie, tích hợp 4 cải tiến `D1`–`D4` với ngưỡng chuỗi `L = 8`), kèm đối chiếu **MPT** (`Archive`) tại các bảng chuẩn (`Table 2`, `Table 4`, `Linearity`), dựa trên bộ số liệu thực nghiệm **Ubuntu Native** (`ryzen7-h260-native`, `commit = 46c578d`, **100% Ethereum Keccak-256**, đủ **136/136 khóa** thực nghiệm).

---

## 1. Tóm tắt Điều hành & Bối cảnh Thực nghiệm Ubuntu Native (`commit = 46c578d`)

### 1.1. Tóm tắt Điều hành (Executive Summary)

Dưới mô hình tấn công phân tán kết hợp nhắm nút đầy (dispersion + full-node targeting) với ngân sách `60M gas/đơn vị` (`u = 7,741` ghi khóa phân biệt trên cây `10M` khóa, `k = 32`), **MHOT** bị khuếch đại chi phí từ `5,074.23 B/ghi` (`Trace`) lên **`9,546.57 B/ghi`** (`Attack`, tăng `1.88×`) và **`70.505 hoán vị Keccak/ghi`**, khiến thời gian commit tăng từ `17.73 ms` lên **`84.87 ms`** (`4.79×`). Điều này buộc ngưỡng gas an toàn của MHOT (với ngân sách commit `τ = 500 ms`) giảm từ `1,692.0M gas` xuống còn **`353.5M gas`**.

**N-HOT (`D1`–`D4`, `L = 8`)** loại bỏ sự phụ thuộc vào độ rộng nút `m_N` trên đường găng commit trong khi vẫn giữ nguyên **100% tương thích gốc cây và định dạng bằng chứng bit-for-bit (`500/500` epoch khớp tuyệt đối)**:

| Hạng mục so sánh (`k = 32, 10M` khóa, `60M gas`) | `MHOT` | `N-HOT` | Mức cải thiện (`N-HOT` vs `MHOT`) |
|---|---:|---:|---|
| **Bytes/write — `Attack` (`b*Adv`)** | `9,546.57 B` | **`1,098.27 B`** | **Giảm `8.69×` (`-88.50%`)** |
| **Bytes/write — `Uniform` (`b*Uni`)** | `7,253.81 B` | **`827.72 B`** | **Giảm `8.76×` (`-88.59%`)** |
| **Bytes/write — `Trace` (`b*Trace`)** | `5,074.23 B` | **`655.69 B`** | **Giảm `7.74×` (`-87.08%`)** |
| **Keccak perms/write — `Attack` (`h*Adv`)** | `70.505` | **`18.006`** | **Giảm `3.92×` (`-74.46%`)** |
| **Commit time — `Attack` (`c*Adv`)** | `84.87 ms` | **`41.21 ms`** | **Nhanh hơn `2.06×` (`-51.45%`)** |
| **Commit time — `Trace` (`c*Trace`)** | `17.73 ms` | **`8.01 ms`** | **Nhanh hơn `2.21×` (`-54.81%`)** |
| **Ngưỡng gas an toàn `G*` (`τ = 500 ms`, `Attack`)** | `353.5M gas` | **`728.0M gas`** | **Tăng `2.06×`** (`4.23×` so với MPT `172.1M`) |
| **Throughput lành tính Warm (`1M / 10M / Trace`)** | `86.80 / 42.99 / 69.34 K ops/s` | **`117.66 / 45.01 / 78.00 K ops/s`** | **Tăng `+35.55% / +4.71% / +12.49%`** |
| **Mở rộng theo fan-out `k = 64` (`30M` khóa, `h_u = 2`)** | `15,373.70 B/ghi`, `118.49 ms` | **`1,278.55 B/ghi`, `44.02 ms`** | **Giảm `12.02×` byte, `5.54×` perms, `2.69×` ms** |
| **Bão hợp nhất (`Storm, L = 8`)** | `91.85 ms` *(inline)* | **`44.28 ms`** *(deferred)* | **Nhanh hơn `2.07×`**, `stormChainMax = 8 <= 9` |

Bên cạnh các cải tiến lớn về thông lượng commit và khả năng chống tấn công, dữ liệu thực nghiệm Native cũng cho thấy **5 đánh đổi và giới hạn trung thực**: (1) phụ phí RAM cache `CachedCmr` là `+55.43%` làm tăng `p99` đọc dưới tấn công ở dung lượng cache nhỏ (`p1`–`p2`); (2) RocksDB write amplification tương đối trên `Trace` cao hơn (`4.090` vs `2.585`, dù tổng byte ghi đĩa vật lý vẫn thấp hơn MHOT `4.89×`); (3) đọc điểm lạnh toàn cây chậm hơn `+18.1%` (`readRatio = 1.181×`); (4) trong kịch bản repricing `E8` trên Native, `surchN > surchM` do mẫu số `cNTrace = 8.01 ms` rất nhỏ; và (5) phạm vi thực nghiệm chính tập trung ở `10M`/`30M` khóa với kịch bản update không split là chủ đạo.

---

### 1.2. Cấu hình Hệ thống, Khóa Dữ liệu & Lý do Chọn Bộ số liệu Ubuntu Native (`K5.3`)

- **Máy đo**: `ryzen7-h260-native` — AMD Ryzen 7 H 260 (8 nhân / 16 luồng, hỗ trợ AVX2/BMI2/AVX-512), 32 GB RAM, NVMe SSD, hệ điều hành Ubuntu Native trên hệ thống tệp `ext4`.
- **Phiên bản mã nguồn (Provenance)**: Nhị phân sạch biên dịch tại `commit = 46c578d` (nhúng qua `build.rs`, không `-dirty`), logic thuật toán đóng băng hoàn toàn đồng nhất với nhánh `exp/e1-e8-keccak` (tổng hợp tại `91cc7e6`).
- **Hàm băm**: 100% Ethereum Keccak-256 (`Keccak256("") = c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470`).
- **Tính toàn vẹn dữ liệu (`ROOT_LOCK_VERIFIED` & `NATIVE_AUDIT_ALL_PASS`)**:
  - Khớp **16/16 gốc cây checkpoint** (`hot_k{16,32,64}_{1m,10m}`, `hot_k64_30m`, `hot_k32_trace`, `mpt_{1m,10m,trace}` và 5 cây `*_atk`) cùng **6/6 tệp nhị phân** workload/trace (`SHA256` đối khớp `scripts/expected_checkpoint_roots.json`).
  - Kiểm toán đầy đủ **136/136 khóa** trong `overleaf-nhot/experiment_keys.md` (`raw_checked = 3,953` bản ghi).
- **Lý do chọn Ubuntu Native làm chuẩn chính thức (`K5.3`, `native_vs_wsl2.json`)**:
  - Mọi đại lượng tất định không phụ thuộc phần cứng (`b*`, `h*` và các tỉ số giữa chúng) khớp **0.00%** giữa môi trường đối chứng WSL2 và Ubuntu Native.
  - Tuy nhiên, khi loại bỏ lớp ảo hóa Hyper-V/WSL2, các phép đo thời gian commit (`c*`) trên Ubuntu Native nhanh hơn từ `16.68%` (`cMAdv`) đến **`51.35%`** (`cPTrace`: `308.38 ms -> 150.02 ms`), làm sai lệch tỉ số trọng tâm `cPAdv/cPTrace` tới **`nativeDev = 69.13%`** (`0.6872 -> 1.1622`, vượt xa ngưỡng `10%` của cổng `K5.3`), đồng thời làm `cNAdv/cNTrace` dịch chuyển `24.47%` (`4.1320 -> 5.1432`). Vì vậy, theo tiêu chí `K5.3`, bộ số liệu **Ubuntu Native (`46c578d`)** được chọn làm chuẩn chính thức duy nhất cho toàn bộ phân tích dưới đây.
  - **Ghi nhận jitter đo đạc**: Pipeline chạy chuẩn `--allow-wsl2-jitter` để bảo toàn số đo trung thực tại 3 điểm vượt ngưỡng 5% cục bộ là `L4` (`E2` pprof 3-repeat spread `6.41 pp > 2.0 pp`), `D5` (`cNTrace IQR/med = 0.1429 > 0.10` trên nền `8.01 ms`), và `K4.10` (`cMAdv = 0.1055`, `cMTrace = 0.0562`, `cPTrace = 0.0763`), tạo nên `iqrMax = 0.105451` (`10.55%`).

### 1.3. Quy ước Minh bạch 3 Lớp Chứng cứ (Provenance Discipline)

Mọi số liệu trong báo cáo được phân định rõ nguồn gốc theo 3 lớp:
1. **Lớp A (Dữ liệu Native trực tiếp trong repo)**: Đọc từ `results/native/E1..E7/*.jsonl`, `results/native/E8/{e8_repricing.json,repricing_audit.csv}`, `results/native/cache.csv`, và `results/native/native_vs_wsl2.json`.
2. **Lớp B (Số liệu bổ sung của cùng lần chạy Native `46c578d` trong `results/LOG.md §10.2`)**: Các phép đo không có tệp JSONL riêng trong `results/native/`, gồm `Table 4 Cold`, `Fig. 5` các mức `p1/p5/p10/p20`, `E7` `k=64 @ 30M` và `h*/c*` của `k=16/64`, `E2 pprof` breakdown (`10M/1M`), và `Linearity` từng scheme.
3. **Lớp C (Tham số kiến trúc & Cận lý thuyết)**: Bất biến theo phần cứng, trích từ mã nguồn Rust (`workspace/asb-authdb/persistent-hot/src/`) và mô hình chi phí `overleaf-nhot/code/costmodel.py` (kèm kích thước checkpoint & audit single-write trong `LOG.md §1–2`).

*(Lưu ý quy ước làm tròn: Một số median thực đo kết thúc bằng `.xx50` như `hMAdv = abBaseP = 70.505`, `tpPTen = 19.7225`, `tpMTrace = 69.3405`, `tpNTrace = 78.0015`, `skMSixteen = 5950.115`, `skNSixteen = 1140.495`. Báo cáo trình bày 2–3 chữ số thập phân nhất quán và ghi kèm giá trị 4 chữ số thập phân khi đối chiếu trực tiếp với JSONL để tránh sai số làm tròn half-to-even vs half-up.)*

---

## 2. Phân tích Điểm nghẽn của MHOT & Kiến trúc 4 Cải tiến `D1`–`D4` của N-HOT

### 2.1. Bố cục Node MHOT & Cơ chế Khuếch đại Commit

Trong MHOT (`workspace/asb-authdb/persistent-hot/src/node/types.rs` và `cost_counters.rs`), cây HOT nhóm các nhánh nhị phân phân biệt thành các node nội bộ có tối đa `k` phần tử (`MAX_FANOUT ∈ {16, 32, 64}`):

- **Công thức kích thước logic `B(m)`**: Một node nội bộ có `m` phần tử gồm **80 B header** (`extraction_masks` `M`: `32 B`, `children_merkle_root` `CMR`: `32 B`, metadata header `16 B`: `height`, `first_disc_bit`, `used_entries_mask`, padding) và `m` entry **`48 B`** (`sparse_partial_key` `4 B` + `child_leaf_count` `4 B` + `NodeId` `40 B` gồm `8 B` prefix `[type:1 | version:55 | height:8]` và `32 B` content hash). Do đó:
  $$B(m) = 80 + 48m \text{ (bytes)}$$
  Cụ thể: `k = 16 -> 848 B`; `k = 32 -> 1,616 B`; `k = 64 -> 3,152 B` theo mô hình chi phí `costmodel.py` (`payload_node_bytes`).
- **Lưu ý chính xác về kiểu `PartialKey` trong mã nguồn (`node/types.rs:33–37`)**: Ở cấp độ bố cục bộ nhớ Rust biên dịch tĩnh (`compile-time`), khi không bật `fanout64` (`k = 16, 32`), `PartialKey = u32` (`4 B`). Khi biên dịch với feature `fanout64` (`k = 64`), `PartialKey` được định nghĩa **vô điều kiện thành `u64` (`8 B`) tại compile-time** (không mở rộng động theo runtime "khi span > 32"), để đáp ứng `span <= 63`. Do đó, đầu vào thực tế của `compute_content_hash` (`cost_counters.rs:265`) với `k = 64` là `64 + (8 + 4)m = 64 + 12m` bytes (tốn `ceil(833/136) = 7` hoán vị tại `m = 64` so với `ceil(577/136) = 5` hoán vị theo công thức lý thuyết `8m`), còn bộ đếm payload byte `payload_node_bytes(m)` vẫn chuẩn hóa theo `B(m) = 80 + 48m` để nhất quán với Định nghĩa 2 của bài báo.
- **Chi phí mỗi node bẩn trong MHOT**: Khi một node có `m` entry bị sửa — **bất kể chỉ `1` nhánh con thay đổi** — MHOT phải:
  1. **Di chuyển dữ liệu `3 * B(m)` bytes**: `clone()` node vào pending map, `serialize()` qua `bincode`, và `write` vào RocksDB (`k = 16 -> 2,544 B`; `k = 32 -> 4,848 B`; `k = 64 -> 9,456 B`).
  2. **Băm lại toàn bộ CMR và content hash**: `(P(m) - 1) + ceil((65 + 8m) / 136)` hoán vị Keccak-`f[1600]` (với `P(m) = 2^ceil(log2(m))`, `rate = 136 B`). Tại `k = 32` đầy (`m = 32`): `31 + 3 = 34` hoán vị (`k = 16`: `15 + 2 = 17`; `k = 64`: `63 + 5 = 68` theo mô hình lý thuyết).

**Kiểm chứng tay `audit-single-write` (`LOG.md §2`, Lớp C — bất biến theo cây)**: Trên cây `1M` khóa (`k = 32`), một thao tác ghi đơn lẻ làm bẩn đúng `5` node nội bộ của MHOT (`h = 1..5` với `m = [25, 20, 32, 32, 2]`), tạo ra `3 * (1280 + 1040 + 1616 + 1616 + 176) = 17,184 B` và `33 + 33 + 34 + 34 + 2 = 136` hoán vị (so với MPT `7` node = `8,091 B / 22` hoán vị).

### 2.2. Hình thái Cây `E1` & Hồ sơ CPU `pprof` Thực nghiệm của MHOT (`E2` Native)

Trên cây thực nghiệm chuẩn **`hot_k32_10m`** (`10M` khóa, `k = 32`, kích thước checkpoint compacted **`2.6 GB`**, nhỏ hơn `2.35×` so với `mpt_10m = 6.1 GB`, `LOG.md §1`), phép đo `E1.jsonl` (Lớp A) ghi nhận:
- Chiều cao thực tế: **`hMeas = 5`** tầng nội bộ.
- Phân bố số lượng node từ đáy lên gốc: `n_by_height = [477,901; 16,463; 588; 32; 1]` (tổng **`494,985`** node nội bộ).
- Độ đầy trung bình: **`phiMeas = 0.662582`** (`66.26%`, tương đương `~21.2` entry/node).
- Phân bố độ đầy tầng đáy (`m` entries, tổng `occA..G = 1.000000`):
  - `occA` (`2–15`): `11.14%` (`0.111423`)
  - `occB` (`16–19`): `31.19%` (`0.311922`)
  - `occC` (`20–23`): `31.24%` (`0.312418`)
  - `occD` (`24–27`): `15.14%` (`0.151381`)
  - `occE` (`28–30`): `6.50%` (`0.065049`)
  - `occF` (`31 = k-1`): **`2.28%`** (`0.022754` = `histFull`)
  - `occG` (`32 = k`): `2.51%` (`0.025053`)
- Tỉ trọng không gian khóa cho phép chèn bình thường làm đầy node `31 -> 32`: **`piFull = 0.010726`** (`piFull_strict`; tỉ lệ `piFull_any_fill` tính cả trường hợp khác là `0.038332`).

Hồ sơ CPU **`pprof` (997 Hz)** trên Ubuntu Native cho MHOT (`LOG.md §10.2`, Lớp B) vạch rõ nguyên nhân nghẽn cổ chai ở cấp độ CPU và bộ nhớ:

| Quy mô cây (`MHOT`, Native `pprof 997 Hz`) | `clone` (Sao chép node) | `lru` (Cache pointer-chasing) | `rocksdb` (Ghi & flush KV) | `hash` (Keccak CMR + content) | `search` (SIMD tìm kiếm) | Khác |
|---|---:|---:|---:|---:|---:|---:|
| **`10M` khóa** *(spread `6.41 pp`)* | **`32.79%`** | **`18.59%`** | **`31.35%`** | `11.35%` | `0.00%` | `~5.92%` |
| **`1M` khóa** *(spread `7.02 pp`)* | **`42.47%`** | `6.14%` | **`30.81%`** | `13.92%` | `0.00%` | `~6.66%` |

- **Hai kết luận kiến trúc trực tiếp**:
  1. Ở `10M` khóa, riêng `clone` (`32.79%`) và `lru` (`18.59%`) chiếm tới **`51.38%`** tổng thời gian CPU của MHOT (`48.61%` ở `1M`), trong khi `SIMD search` gần như `0.00%`.
  2. `rocksdb` (`31.35%`) và `hash` (`11.35%`) chiếm thêm **`42.70%`**, do mỗi commit buộc phải tuần tự hóa và ghi toàn bộ `B(m)` byte cho mọi node bẩn kèm băm lại toàn bộ `P(m) - 1` nút CMR.

---

### 2.3. Kiến trúc 4 Cơ chế Cải tiến `D1`–`D4` của N-HOT & Tính Tương thích (Theorem 3)

N-HOT giải quyết từng điểm nghẽn nêu trên thông qua 4 cơ chế trực giao được triển khai trong `workspace/asb-authdb/persistent-hot/src/tree/`:

1. **`D1` — Delta Pending Nodes trong Handle Arena (`delta_arena.rs`, `feature = "d1"`)**:
   - Thay vì clone toàn bộ `PersistentHOTNode` khi sửa một entry trong block, `D1` biểu diễn node đang sửa bằng `DeltaPendingNode` trỏ `Arc<PersistentHOTNode>` tới phiên bản gốc bất biến và chỉ lưu các entry thay đổi: tối đa **4 entry inline** (`inline_entries: [PendingDeltaEntry; 4]`, không cấp phát heap trong trường hợp thông thường vì `csMax = 3`) + `overflow: Vec<PendingDeltaEntry>`.
   - Trường `full_override: Option<Box<PersistentHOTNode>>` chỉ được cấp phát khi xảy ra tách/tái cấu trúc node (split/restructure), giúp giảm kích thước handle sao chép `~7×` so với struct không boxed (`VĐ-10/11`).
   - Node delta được định danh bằng `DELTA_FLAG = 1 << 62` trên handle `8 B` (`NodeRef::Temp`), tái thiết lập (reset) toàn bộ arena sau commit mà không tốn chi phí `free()` từng node. Riêng `+D1` loại bỏ bước `clone` (`3 * B(m) -> 2 * B(m)`), song nếu thiếu `D3` thì vẫn phải materialize để encode & ghi full node.

2. **`D2` — Incremental Children Merkle Root (`cmr_incr.rs`, `feature = "d2"`)**:
   - Mỗi node trong cache lưu kèm `CachedCmr` chứa `P(m) - 1` nút băm nội bộ (`internal_nodes: Box<[[u8; 32]]>`) theo cấu trúc heap 1-indexed (`[0]` là gốc CMR).
   - Khi commit thay đổi `t` nhánh con mà không đổi số lượng entry `m`, `CachedCmr::update_incremental` chỉ băm lại các nút nội bộ trên đường đi từ `t` lá bẩn lên gốc CMR, tốn tối đa:
     $$\min\bigl(t \cdot \log_2 P(m),\; P(m) - 1\bigr) \text{ phép nén 2-to-1}$$
     Ví dụ tại `k = 32, t = 1`, số phép nén CMR giảm từ `31` xuống còn **`5`** (cộng `r(32) = 3` hoán vị cho content hash = **`8` hoán vị/node** thay vì `34`, giảm `4.25×`). Khi node bị đẩy khỏi cache, `CachedCmr` được giải phóng và chỉ tái tạo khi nạp lại từ đĩa.

3. **`D3` — Delta-Chain Persistence & Deferred Background FIFO Consolidator (`delta_store.rs`, `feature = "d3"`)**:
   - **Định dạng lưu trữ tương thích ngược 1 byte tag**: Vì node MHOT cũ (untagged) luôn có byte đầu là `height ∈ 1..128`, N-HOT dùng `TAG_FULL = 0x00` cho bản đầy đủ và `TAG_DELTA = 0xFF` cho bản ghi delta (`decode_stored_node` tự động nhận diện cả 3 định dạng).
   - **Bản ghi delta**: `[0xFF | base_id(40 B) | chain_len(2 B) | is_restructured(1 B) | (optional header) | dirty_count(1 B) | entries...]`. Trong mô hình chi phí (`cost_counters.rs:9–12, 34`), `DELTA0 = 48 B`, `DELTA1 = 52 B`, giúp lượng byte di chuyển trên đường găng commit cho mỗi node bẩn có `e` entry đổi chỉ còn **`3 * (48 + 52e)`** (`e = 1 -> 300 B`, giảm **`16.16×`** so với `4,848 B` của MHOT tại `k = 32`).
   - **Hợp nhất nền FIFO trì hoãn (Deferred Consolidation)**: Mặc định `DEFAULT_CHAIN_L = 8`. Khi `chain_len >= L`, node không được viết đầy đủ ngay trong commit (điều vốn cho phép kẻ tấn công "mồi" nhiều chuỗi lên `L - 1` rồi kích nổ đồng loạt trong 1 block), mà được đưa vào `BackgroundConsolidator` (hàng đợi FIFO xử lý theo lô `batch = 512`, dùng `db.write()` ghi bản `TAG_FULL` `B(m)` bytes ở luồng nền).
   - **Thứ tự an toàn Flush-Before-Consolidation**: `enqueue_batch()` chỉ được gọi **sau khi `self.db.flush()` hoàn tất**, ngăn trường hợp flush trì hoãn của RocksDB ghi đè bản `Full` mới hợp nhất (được kiểm chứng qua `maxChainSeen = 7 <= L = 8`).

4. **`D4` — S3-FIFO Scan-Resistant Slab Cache (`s3fifo.rs`, `feature = "d4"`)**:
   - Thay thế `hashlink::LruCache` (chứa nhiều pointer chasing và dễ bị tấn công quét 1 lần đẩy hết tầng trên ra khỏi cache) bằng `S3FifoSlabCache` trên mảng `Vec<SlabSlot>` mật độ cao dùng handle `u32` và `FxHashMap`.
   - Chia làm 3 hàng đợi: `small` (~10% dung lượng, hàng đợi thử việc với bộ đếm `freq ∈ 0..=3`), `main` (~90% dung lượng được bảo vệ), và `ghost` (dung lượng `main_cap`). Các nút đáy bị truy cập đúng 1 lần trong block tấn công bị đào thải thẳng qua `small`, giữ lại các tầng trên được truy cập lặp lại bởi giao dịch lương thiện trong `main`.

- **Tính tương thích ngược (Theorem 3 — Commitment Equivalence)**: Cả 4 cơ chế `D1`–`D4` chỉ thay đổi *biểu diễn tạm thời, lịch băm CMR và cách lưu trữ/cache*, hoàn toàn không thay đổi cấu trúc logic (`M`, `S`, `L`, `children`), công thức content hash `H(N)`, gốc cây, hay định dạng `HOTProof`. Một nút mạng N-HOT có thể đọc trực tiếp checkpoint của MHOT làm base cho chuỗi delta mới.

---

## 3. Mô hình Lý thuyết (Theorems 1–2, Proposition 1, Corollaries 1–2) vs Thực nghiệm

### 3.1. Đối chiếu Cận Lý thuyết & Mô hình `costmodel.py` với Số đo Thực tế

Áp dụng trực tiếp `overleaf-nhot/code/costmodel.py` trên cấu trúc cây thực nghiệm **`E1`** (`N = 10M`, `k = 32`, `h = 5`, `n_by_height = [477901, 16463, 588, 32, 1]`, `phiMeas = 0.662582`, `u = 7,741`, `L = 8`):

| Đại lượng (`k = 32`, `u = 7,741`) | Công thức / Mô hình Lý thuyết (Lớp C) | Giá trị Lý thuyết | Thực đo Ubuntu Native (Lớp A) | Nhận xét độ khít & ý nghĩa |
|---|---|---:|---:|---|
| **MHOT — Cận Theorem 1 trên cây `E1` (`h = 5`)** | `sum(min(n_j, u)) * (4848 B, 34 p) / u` (`D_max = 16,103`) | `10,084.92 B/w`, `70.73 p/w` | **`9,546.57 B/w`**, **`70.505 p/w`** | Thực đo đạt `94.7%` cận byte và `99.7%` cận perms (chỉ 2 tầng trên chia sẻ ở `m < 32`) |
| **MHOT — `costmodel.worst_per_write(10M, phi=0.6626)`** | Node đáy `m = 32`, tầng chia sẻ `m = round(phi*k) = 21` | `10,161.23 B/w`, `72.70 p/w` | `9,546.57 B/w`, `70.505 p/w` | Sai lệch mô hình `< 6.5%` |
| **MHOT — `costmodel.per_write` (`Uniform`)** | Phân bố đều `dirty(n_j, u)`, `m = 21` | `6,459.25 B/w`, `65.30 p/w` | `7,253.81 B/w`, `60.68 p/w` | Phản ánh chính xác bước nhảy do phân tán (`dispersion`) |
| **N-HOT — Cận Theorem 2(a) đường găng (`h = 5, c_s = 3`)** | `h * 3 * (48 + 52 * c_s)` & `h * (c_s * log2(32) + 3)` | `3,060 B/w`, `90 p/w` | **`216.25 B/w`** *(critical)*, **`18.01 p/w`** | Đường găng thực đo (`bNAdv * (1 - 0.8031)`) chỉ bằng `7.1%` cận trên vì `c_s = 1` ở update & chia sẻ tầng trên |
| **N-HOT — Cận Theorem 2(a+b) tổng (`h = 5, c_s = 3, L = 8`)** | `h * (3*(48 + 52*3) + 1616/8)` | `4,070.00 B/w`, `90.00 p/w` | **`1,098.27 B/w`**, **`18.01 p/w`** | Thực đo thấp hơn `3.71×` cận trên tổng (với `c_s = 1`: `2,510 B/w, 40 p/w`) |
| **N-HOT — Cổng lý thuyết bài báo (`h = 6, c_s = 3, L = 8`)** | `6 * (468 + 202)` & `6 * (15 + 3)` | **`4,884.00 B/w`**, **`108.00 p/w`** | `1,098.27 B/w <= 4,884` | Đạt chuẩn an toàn với biên độ lớn ngay cả khi cây tăng lên `h = 6` (`~1B` khóa) |
| **N-HOT — `costmodel.worst_per_write(10M, phi=0.6626)`** | Đáy `t = 1, m = 32`, tầng trên tính gộp | `1,235.94 B/w`, `20.70 p/w` | **`1,098.27 B/w`**, **`18.01 p/w`** | Khớp sát (~`11%` chênh lệch do `costmodel` làm tròn `ceil(t)` trên tầng chia sẻ) |

*(Ở tầng đáy và tầng 2, cây `10M` có `n_1 = 477,901 >= u` và `n_2 = 16,463 >= u`, nên `h_u = 2` tầng không chia sẻ. Ở quy mô `N = 1B` khóa với `phi = 0.74`, `costmodel.py` dự báo `k = 32` cho MHOT đạt `15,997.40 B/w` (`114.98 p/w`) so với N-HOT chỉ `1,867.31 B/w` (`30.98 p/w`), tức khoảng cách nới rộng theo chiều cao `h_u`.)*

### 3.2. Kiểm chứng Tính Khả thi & Độ bền của Tấn công (`E3`, `E4` Native — Lớp A)

Dữ liệu thực nghiệm **`E3.jsonl`** và **`E4.jsonl`** khẳng định tấn công bị giới hạn bởi **gas**, không bị giới hạn bởi chi phí tính toán ngoài chuỗi (Proposition 1):

- **Chi phí gas thực tế trên Anvil Mainnet Fork (`block 19M`, `--steps-tracing`)**:
  - `gAtkMeas` (median 10 runs): **`8,451.28 gas/write`** (min `8,451.04`, max `8,451.28`, `IQR/med = 0.0000`), rất sát với ước lượng theo bảng opcode chuẩn `g_atk = 7,750 gas/write` (`u = floor(60,000,000 / 7,750) = 7,741 writes/unit`).
  - Phân rã opcode chính trên mỗi ghi từ trace giao dịch (`LOG.md §9`): `SLOAD = 3,200`, `SSTORE = 2,900`, `LOG3 = 878`, `KECCAK256 = 153`, `PUSH1 = 136.71`, `JUMPI = 85.50`, `SWAP1 = 69.03`, `MSTORE = 67.16`.
- **Chi phí tìm slot bằng `CREATE2` + mô phỏng nhánh (`Proposition 1`)**:
  - Tốc độ giả lập 16 luồng trên `ryzen7-h260-native`: **`simRate = 12.1053 M samples/s`** (`12.10525`, min `11.5507`, max `12.3191`, `IQR/med = 0.0132`).
  - Hệ số tránh đụng độ nút cha ở tầng 2 (`n_2 = 16,463`, `u = 7,741`):
    $$\text{parentFactor} = -\frac{n_2}{u}\ln\left(1 - \frac{u}{n_2}\right) = -\frac{16463}{7741}\ln\left(1 - \frac{7741}{16463}\right) = 1.3510$$
  - Số mẫu trung bình mỗi slot mục tiêu: `1.3510 / piFull = 1.3510 / 0.010726 = 125.96 samples/slot` (`93.23` mẫu nếu bỏ điều kiện tầng 2).
  - Tổng số mẫu cho toàn bộ `7,741` slot: **`~975,051` mẫu**, tương ứng thời gian tính toán chỉ **`~80.55 ms`** trên một laptop đơn lẻ.
- **Xác thực trạng thái tấn công & Độ bền (`E4.jsonl`)**:
  - `setupFull = 1.0`: **100%** (`7,741 / 7,741`) nút đáy mục tiêu đạt trạng thái đầy `m = 32`.
  - Số node bẩn thực tế ở các tầng dưới trong một block tấn công: `dirtyLOne = 7,741`, `dirtyLTwo = 7,741`, `dirtyLThree = 588` (khớp tuyệt đối giả thuyết `h_u = 2` tầng không chia sẻ và chiếm toàn bộ `588` nút tầng 3).
  - **Độ bền sau nhiễu giao dịch thực**: Sau `100` block trace xen kẽ liên tiếp, **`stillFull = 0.997029`** (`99.70%`, tức `7,718 / 7,741` nút mục tiêu vẫn giữ nguyên `m = 32`), vì thao tác sửa số dư không bao giờ tách node và xác suất ghi mới rơi đúng vào nhánh của kẻ tấn công là không đáng kể.

---

## 4. So sánh Hiệu năng Commit & Throughput (`Table 2`, `Table 5`, `Table 4`, `Linearity`)

### 4.1. `Table 2` Toàn diện (`k = 32, 10M` khóa, `60M gas/đơn vị`)

*(Thí nghiệm chạy 10 vòng xen kẽ (interleaved rounds) trên `E4.jsonl` & `E5.jsonl`. Các chỉ số `b*`, `h*`, `c*` đo từ Stage B1 `20` đơn vị; `wa*` của MHOT và N-HOT đo từ Stage B2 `200` đơn vị steady-state đã chờ compaction, riêng MPT đo ở `20` đơn vị Stage B1. Ghi đĩa vật lý thực tế mỗi ghi = `b* × wa*`.)*

| Workload (`w/u`) | Chỉ số | `MPT` (`Archive`) | `MHOT` (`k = 32`) | `N-HOT` (`D1..D4, L = 8`) | `N-HOT` vs `MHOT` | `N-HOT` vs `MPT` |
|---|---|---:|---:|---:|---|---|
| **Trace** (`1,859.22 w/u`) | Bytes/write (`b*Trace`) | `2,528.72 B` | `5,074.23 B` | **`655.69 B`** *(655.6875)* | **Giảm `7.74×` (`-87.08%`)** | **Giảm `3.86×`** |
| | Perms/write (`h*Trace`) | `7.76` *(7.7645)* | `44.27` *(44.2655)* | **`12.17`** *(12.169)* | **Giảm `3.64×` (`-72.51%`)** | `+1.57×` |
| | Commit ms (`c*Trace`) | `150.02 ms` | `17.73 ms` | **`8.01 ms`** *(8.012)* | **Nhanh hơn `2.21×` (`-54.81%`)** | **Nhanh hơn `18.72×`** |
| | RocksDB WA (`wa*Trace`) | `10.665` *(20u)* | **`2.585`** *(200u)* | `4.090` *(200u)* | WA tương đối `+1.58×` | **Giảm `2.61×` WA** |
| | *Ghi đĩa vật lý (`b × wa`)* | *`26.97 KB/w`* | *`13.12 KB/w`* | ***`2.68 KB/w`*** | ***Ít hơn `4.89×`*** | ***Ít hơn `10.06×`*** |
| **Uniform** (`7,741 w/u`) | Bytes/write (`b*Uni`) | `3,349.81 B` | `7,253.81 B` | **`827.72 B`** *(827.7155)* | **Giảm `8.76×` (`-88.59%`)** | **Giảm `4.05×`** |
| | Perms/write (`h*Uni`) | `9.74` *(9.7375)* | `60.68` *(60.6785)* | **`15.91`** *(15.909)* | **Giảm `3.81×` (`-73.78%`)** | `+1.63×` |
| | Commit ms (`c*Uni`) | `1,886.75 ms` | `100.99 ms` | **`45.97 ms`** *(45.972)* | **Nhanh hơn `2.20×` (`-54.48%`)** | **Nhanh hơn `41.04×`** |
| | RocksDB WA (`wa*Uni`) | `2.121` *(20u)* | `2.915` *(200u)* | **`1.935`** *(200u)* | **Giảm `33.6%` WA** | **Giảm `8.8%` WA** |
| | *Ghi đĩa vật lý (`b × wa`)* | *`7.10 KB/w`* | *`21.15 KB/w`* | ***`1.60 KB/w`*** | ***Ít hơn `13.21×`*** | ***Ít hơn `4.44×`*** |
| **Attack** (`7,741 w/u`) | Bytes/write (`b*Adv`) | `2,632.98 B` *(2,632.975)* | `9,546.57 B` | **`1,098.27 B`** *(1,098.265)* | **Giảm `8.69×` (`-88.50%`)** | **Giảm `2.40×`** |
| | Perms/write (`h*Adv`) | `7.49` *(7.487)* | `70.51` *(70.505)* | **`18.01`** *(18.006)* | **Giảm `3.92×` (`-74.46%`)** | `+2.40×` |
| | Commit ms (`c*Adv`) | `174.36 ms` | `84.87 ms` | **`41.21 ms`** *(41.207)* | **Nhanh hơn `2.06×` (`-51.45%`)** | **Nhanh hơn `4.23×`** |
| | RocksDB WA (`wa*Adv`) | `2.132` *(20u)* | `2.453` *(200u)* | `2.480` *(200u)* | Tương đương (`+1.1%`) | `+16.3%` WA |
| | *Ghi đĩa vật lý (`b × wa`)* | *`5.61 KB/w`* | *`23.42 KB/w`* | ***`2.72 KB/w`*** | ***Ít hơn `8.60×`*** | ***Ít hơn `2.06×`*** |

#### Độ tin cậy Thống kê (`95% Bootstrap CIs`, `10,000` resamples, `seed = 2026`) & Độ ổn định (`IQR/med`)
- **`MPT`**: `ciPB = 1.52%` (`0.015189`), `ciPC = 6.39%` (`0.063909`), `ciPP = 1.30%` (`0.013040`), `ciPW = 3.12%` (`0.031187`).
- **`MHOT`**: `ciMB = 1.99%` (`0.019880`), `ciMC = 6.52%` (`0.065206`), `ciMP = 1.92%` (`0.019197`), `ciMW = 2.17%` (`0.021705`).
- **`N-HOT`**: `ciNB = 1.65%` (`0.016494`), `ciNC = 8.74%` (`0.087369`), `ciNP = 1.75%` (`0.017462`), `ciNW = 1.19%` (`0.011908`).
- **Biến động `IQR/median`**: `iqrMax = 10.55%` (`0.105451`, rơi vào `cMAdv` của MHOT trên 10 vòng Native). Đáng chú ý, dưới `Attack` và `Uniform`, N-HOT ổn định hơn MHOT gấp `5.5×`: `cNAdv IQR/med = 1.93%` (`0.0193`, min `40.27 ms` – max `42.19 ms`) và `cNUni IQR/med = 1.58%` (`0.0158`), trong khi `cMAdv` dao động từ `74.64 ms` đến `100.71 ms`. Chỉ riêng `cNTrace` có `IQR/med = 14.29%` do mẫu số quá nhỏ (`8.01 ms`, chênh lệch tuyệt đối chỉ vài trăm micro-giây khi flush NVMe).

#### Phân tách Khuếch đại & Chuẩn hóa Mật độ Ghi (`4.1636×`)
1. **Khuếch đại byte nội tại (`bAdv / bTrace`)**:
   - MHOT bị khuếch đại `ampM = 1.8814×` (`5,074.23 -> 9,546.57 B`), trong đó bước phân tán (`Trace -> Uniform`, `7,253.81 B`) giải thích `1.4295×` và nhắm nút đầy (`Uniform -> Attack`) đóng góp thêm `ampUniM = 1.3161×`.
   - N-HOT đạt `ampN = 1.6750×` (`655.69 -> 1,098.27 B`), với `nAdvUniGap = 1.3269×` — không đến từ sự phình to của node (đã bị `D3` triệt tiêu), mà hoàn toàn do mất tính cục bộ chia sẻ (nhiều node bẩn phân biệt hơn trên mỗi ghi) và ghi chú rằng `bNAdv` (`1,098 B`) thấp hơn cả `bMTrace` của MHOT (`5,074 B`) tới **`4.62×`**.
   - MPT gần như phẳng ở mức byte (`ampP = 1.0412×`), nhưng đổi lại chịu tải I/O giải mã/tìm kiếm khổng lồ trên `Uniform` (`1,886.75 ms`, chậm hơn N-HOT **`41.04×`**) và vẫn chậm hơn N-HOT **`4.23×`** ở `Attack` (`174.36 ms` vs `41.21 ms`).
2. **Khuếch đại thời gian commit (`ampT = cAdv / cTrace`) & Chuẩn hóa mật độ ghi**:
   - Tỉ số thô `ampT`: MPT = `1.1622×`, MHOT = `4.7868×`, N-HOT = `5.1432×`.
   - Tuy nhiên, một đơn vị `60M gas` của `Attack` chứa **`7,741` ghi**, gấp **`4.1636×`** so với `traceWrites = 1,859.22` ghi/đơn vị của `Trace`. Khi chia cho `4.1636×` (tức tính **thời gian commit trên mỗi thao tác ghi**):
     - **MHOT**: tăng từ `9.54 us/w` (`Trace`) lên `10.96 us/w` (`Attack`) — hệ số chuẩn hóa **`1.1497×`**.
     - **N-HOT**: tăng từ **`4.31 us/w`** (`Trace`) lên **`5.32 us/w`** (`Attack`) — hệ số chuẩn hóa **`1.2353×`**, nhưng chi phí tuyệt đối mỗi ghi vẫn rẻ hơn MHOT hơn `2×` trên cả hai workload.
     - **Chênh lệch độ trễ tuyệt đối `cAdv - cTrace`**: MHOT tăng thêm **`67.14 ms`** (`17.73 -> 84.87 ms`), còn N-HOT chỉ tăng thêm **`33.20 ms`** (`8.01 -> 41.21 ms`, **giảm `2.02×`**).

#### Ngưỡng Gas An toàn (`Corollary 2`: `G* = 60M * τ / cAdv`)

| Ngân sách thời gian commit `τ` | `MPT` (`Attack`) | `MHOT` (`Attack`) | `N-HOT` (`Attack`) | `MHOT` (`Trace`, tham chiếu ảo) | `N-HOT` (`Trace`) |
|---|---:|---:|---:|---:|---:|
| **`τ = 500 ms`** | `172.1M gas` | `353.5M gas` | **`728.0M gas`** *(`2.06×` MHOT, `4.23×` MPT)* | `1,692.0M gas` | `3,744.4M gas` |
| **`τ = 1,000 ms`** | `344.1M gas` | `707.0M gas` | **`1,456.1M gas`** *(`2.06×` MHOT, `4.23×` MPT)* | `3,384.0M gas` | `7,488.8M gas` |

Dưới tấn công `60M` hay khả năng mở rộng block lên `500 ms`, N-HOT nâng trần gas an toàn của mạng lưới lên **gấp đôi** MHOT (`728.0M` vs `353.5M` gas) và **gấp `4.23×`** MPT (`172.1M` gas).

---

### 4.2. `Table 5` Ablation: Đóng góp Từng Cơ chế (`Attack, k = 32`, `E4/E5.jsonl`)

| Cấu hình lũy tiến | Bytes/write | Biến thiên Bytes | Perms/write | Biến thiên Perms | Commit (ms) | Biến thiên Commit | Liên hệ với `E2 pprof` Native (`10M`) |
|---|---:|---:|---:|---:|---:|---:|---|
| **Baseline `MHOT`** (`abBase*`) | `9,546.57` | — | `70.505` | — | `84.87` | — | `clone 32.79% + lru 18.59% + rocksdb 31.35% + hash 11.35%` |
| **`+ D1` Arena** (`abArena*`) | `6,364.38` | **`-33.33%`** | `70.505` | `0.00%` | `88.19` | `+3.91%` | Bỏ `clone` (`3B -> 2B`), nhưng vẫn phải materialize `into_materialized` để encode & ghi full node + `70.5` perms |
| **`+ D1 + D2` Incr. CMR** (`abIncr*`) | `6,364.38` | `0.00%` | **`18.006`** | **`-74.46%`** | `77.18` | `-9.06%` *(vs Base)* | Cắt `74.46%` phép hoán vị Keccak (`hash 11.35%`), tiết kiệm `11.01 ms` so với `+D1` |
| **`+ D1 + D2 + D3` Delta DB** (`abDelta*`) | **`1,098.27`** | **`-82.74%`** *(vs +D2)* | `18.006` | `0.00%` | **`41.31`** | **`-51.33%`** *(vs Base)* | Đột phá lớn nhất: loại bỏ serialize/write full node (`rocksdb 31.35%` & encode), giảm tổng bytes **`-88.50%`** và cắt một nửa thời gian commit |
| **Full `N-HOT` (`D1..D4`, `abCache*`)** | **`1,098.27`** | `0.00%` | **`18.006`** | `0.00%` | **`41.21`** | **`-51.45%`** *(vs Base)* | `S3-FIFO` slab loại bỏ pointer-chasing của `lru (18.59%)` và ghim `IQR/med` từ `10.55%` xuống còn **`1.93%`** |

**Nhận xét cơ chế**: Dữ liệu Native khẳng định tính cộng hưởng thiết yếu giữa `D1`–`D4`. Nếu chỉ bật `D1` (giảm `clone`), việc vẫn phải materialize node đầy đủ để tính `70.5` hoán vị và ghi `6.36 KB/w` xuống RocksDB thậm chí làm `commit` tăng nhẹ (`84.87 -> 88.19 ms`). Chỉ khi kết hợp `D2` (cắt `74.46%` Keccak) và đặc biệt là `D3` (cắt `82.74%` byte tuần tự hóa & DB I/O còn lại), thời gian commit mới giảm đột ngột từ `77.18 ms` xuống **`41.31 ms`**, trước khi `D4` hoàn thiện tính ổn định bộ nhớ cache (`41.21 ms`, `IQR/med = 1.93%`).

---

### 4.3. `Table 4` Thông lượng Lành tính (`Warm` & `Cold`, `k = 32`, `K ops/s`) & `Linearity`

#### Bảng `Table 4` (Lớp A cho `Warm tp*` từ `E5.jsonl`; Lớp B cho `Cold drop_caches` từ `LOG.md §10.2`)

| Chế độ | Quy mô | `MPT` | `MHOT` | `+D1` | `N-HOT` | `N-HOT` vs `MHOT` | `N-HOT` vs `MPT` |
|---|---|---:|---:|---:|---:|---|---|
| **Warm (`tp*`, Chính thức)** | **`1M`** | `40.289` | `86.801` | `90.780` | **`117.655`** | **`+35.55%` (`1.36×`)** | **`2.92×`** |
| **Warm (`tp*`, Chính thức)** | **`10M`** | `19.7225` *(19.723)* | `42.9875` *(42.988)* | `42.563` | **`45.014`** | **`+4.71%` (`1.05×`)** | **`2.28×`** |
| **Warm (`tp*`, Chính thức)** | **`Trace`** | `39.393` | `69.3405` *(69.341)* | `68.575` | **`78.0015`** *(78.002)* | **`+12.49%` (`1.12×`)** | **`1.98×`** |
| Cold (`drop_caches`, *LOG.md §10.2*) | `1M` | `35.215` | `61.341` | `65.353` | **`71.084`** | `+15.88%` (`1.16×`) | `2.02×` |
| Cold (`drop_caches`, *LOG.md §10.2*) | `10M` | `4.002` | **`6.734`** | `6.653` | `6.648` | `-1.28%` *(nghẽn I/O NVMe lạnh)* | `1.66×` |
| Cold (`drop_caches`, *LOG.md §10.2*) | `Trace` | `12.047` | `12.608` | `12.883` | **`13.156`** | `+4.35%` (`1.04×`) | `1.09×` |

- **Trên workload `Warm` (chính thức — mô phỏng nút full node vận hành liên tục)**: N-HOT vượt trội cả MHOT, `+D1` lẫn MPT ở **cả 3 quy mô**, đạt **`117.66 K ops/s`** (`+35.55%` so với MHOT) ở `1M`, **`78.00 K ops/s`** (`+12.49%`) trên `Trace` thực tế, và **`45.01 K ops/s`** (`+4.71%`, với `IQR/med = 0.61%` cực kỳ ổn định so với `13.23%` của MHOT) ở `10M`.
- **Trên workload `Cold` (`drop_caches` trước khi chạy)**: Tại `1M` và `Trace`, N-HOT vẫn nhanh hơn MHOT (`+15.88%` và `+4.35%`). Tại `10M` cold, băng thông đọc ngẫu nhiên NVMe lạnh cho 10M khóa áp đảo toàn bộ chi phí CPU, kéo cả MHOT và N-HOT về cùng ngưỡng giới hạn I/O đĩa (`6.734` vs `6.648 K ops/s`, chênh lệch `-1.28%`).

#### Kiểm chứng Độ tuyến tính `Linearity` (`0.5x = 3,870`, `1x = 7,741`, `2x = 15,482` ghi/đơn vị, `E4.jsonl` & `LOG.md §10.2`)

| Scheme | Thời gian commit tại `[0.5×, 1×, 2×]` | `linDev` từng scheme | Đánh giá hành vi mở rộng |
|---|---|---:|---|
| **`MHOT`** | `[50.06, 97.99, 184.34] ms` | **`5.94%`** (`0.0594`) | Tuyến tính rất chặt theo số ghi `u` (`~11–12 us/w`) |
| **`N-HOT`** | `[23.09, 43.90, 81.06] ms` | **`7.67%`** (`0.0767`) | Tuyến tính affine chặt (`c_0 ≈ 4–5 ms` nền flush + `~5.0 us/w`), bằng một nửa MHOT ở mọi quy mô |
| **`MPT`** | `[543.90, 425.45, 659.60] ms` | **`155.68%`** (`1.5568`) | Phi tuyến mạnh do working-set nhánh tại `0.5×` ít ổn định trên cửa sổ warmup `20u` |

Giá trị `linDev = 1.556799` trong `E4.jsonl` bị chi phối hoàn toàn bởi sự phi tuyến của `MPT`; xét riêng giữa hai họ cây HOT, cả MHOT (`5.94%`) và N-HOT (`7.67%`) đều co giãn tuyến tính chặt, củng cố tính hợp lệ của ngưỡng gas an toàn `G*` (Corollary 2).

---

## 5. Phân tích Độ nhạy (`k`, `L`), Bão Hợp nhất (Storm), Cache (`Fig. 5`), Đọc & Bằng chứng (`E5`, `E7`)

### 5.1. Mở rộng theo Fan-out `k ∈ {16, 32, 64}` (`E7.jsonl`, `E5.jsonl` & `LOG.md §10.2`)

| Cấu hình (`Attack`, 10 rounds) | `MHOT` (`B/w` / `perms/w` / `ms`) | `N-HOT` (`B/w` / `perms/w` / `ms`) | Mức giảm (`Bytes` / `Perms` / `Time`) | Điều kiện cấu trúc cây |
|---|---|---|---|---|
| **`k = 16` (`10M`)** | `5,950.115 B` / `43.33 p` / `72.63 ms` | **`1,140.495 B`** / **`16.82 p`** / **`45.98 ms`** | **`5.22×`** B / **`2.58×`** p / **`1.58×`** ms | `h_u = 2`, `setupFull = 1.0` |
| **`k = 32` (`10M`)** | `9,546.57 B` / `70.51 p` / `84.87 ms` | **`1,098.27 B`** / **`18.01 p`** / **`41.21 ms`** | **`8.69×`** B / **`3.92×`** p / **`2.06×`** ms | `h_u = 2`, `setupFull = 1.0` |
| **`k = 64` (`10M`)** | `13,748.59 B` / `105.95 p` / `105.18 ms` | **`1,072.66 B`** / **`21.30 p`** / **`37.24 ms`** | **`12.82×`** B / **`4.97×`** p / **`2.82×`** ms | `n_2 < 7,741` (`h_u = 1`, `setupFull = 0.2469`, `dirtyLTwo = 4,019`) |
| **`k = 64` (`30M`, *LOG.md §10.2*)** | `15,373.70 B` / `139.39 p` / `118.49 ms` | **`1,278.55 B`** / **`25.14 p`** / **`44.02 ms`** | **`12.02×`** B / **`5.54×`** p / **`2.69×`** ms | **`h_u = 2`, `setupFull = 1.0`, `dirtyLTwo = 7,741`** *(tương đương `k=16, 32`)* |

**Ý nghĩa kiến trúc**: Trên `MHOT`, tăng fan-out `k` làm cây thấp đi nhưng lại phình to kích thước node `B(k)`, khiến bytes/write của MHOT tăng vọt tuyến tính theo `k`: `5,950 -> 9,547 -> 15,374 B/w` (ở cùng điều kiện `h_u = 2`) và perms/write tăng `43.33 -> 70.51 -> 139.39`. Ngược lại, **N-HOT giữ bytes/write gần như phẳng (`1,073–1,279 B/w`) bất chấp `k` tăng gấp `4×`**, đồng thời mở rộng biên độ chiến thắng từ `5.22×` (`k = 16`) lên **`12.02×`** (`k = 64, 30M`). Lưu ý thêm: tại `k = 64`, như đã phân tích ở Mục 2.1, `PartialKey = u64` làm số perms của N-HOT nhích nhẹ lên `25.14 p/w` (do content hash `64 + 12m`), nhưng vẫn thấp hơn MHOT tới **`5.54×`**.

### 5.2. Đánh đổi Giới hạn Chuỗi `L ∈ {2, 4, 8, 16, 32}` (`E7.jsonl`, `Attack, k = 32`)

| Giới hạn chuỗi `L` | Bytes/write (`slB*`) | Cold Read `p99` (`slR*`, `us`) | Đánh giá cân bằng ghi–đọc |
|---:|---:|---:|---|
| `L = 2` | `2,499.31 B` | `58.73 us` | Hợp nhất nền quá dày, tăng gấp đôi lượng byte ghi |
| `L = 4` | `1,708.58 B` | `96.14 us` | Còn dư địa cắt byte ghi (`+55.6%` so với `L = 8`) |
| **`L = 8` (Mặc định)** | **`1,098.27 B`** | **`120.30 us`** | **Điểm gãy tối ưu**: cắt `-56.1%` byte so với `L = 2` trong khi giữ `p99` đọc lạnh chỉ `~0.12 ms` |
| `L = 16` | `939.16 B` | `195.26 us` | Giảm thêm chỉ `-14.5%` byte nhưng `p99` đọc lạnh tăng `+62.3%` |
| `L = 32` | `962.60 B` | `381.58 us` | Không giảm thêm byte đáng kể do cấu trúc trộn, nhưng `p99` tăng `3.17×` |

### 5.3. Kiểm chứng Bão Hợp nhất (`Consolidation Storm`, `L = 8`, `E5.jsonl`)

Kịch bản `Storm` kiểm thử khả năng kẻ tấn công cố tình mồi `7,741` nút đáy lên sát ngưỡng `chain_len = L - 1 = 7` trong `7` block liên tiếp rồi kích hoạt đồng loạt ở block thứ `8`:
- **`stormCommitN = 44.281 ms`** (`44.2807 ms`, `IQR/med = 6.02%`) so với **`stormInline = 91.850 ms`** (`91.8497 ms`, hợp nhất đồng bộ ngay trong commit) — N-HOT trì hoãn nhanh hơn **`2.07×`**, bám sát commit `Attack` thông thường (`41.21 ms`).
- **Tốc độ rút hàng đợi nền**: **`consRate = 3,541,755.1` nodes / chu kỳ block 12s** (tương đương **`295,146.3` nodes/s**), vượt xa tải bẩn tối đa của một block tấn công (`D_max = 16,103` nodes) tới **`~220×`**. Nhờ thỏa mãn điều kiện Corollary 1 (`ρ >= D_max`), hàng đợi được rút cạn trong chu kỳ block, **`stormChainMax = 8 <= L + 1 = 9`** (cận non-storm `maxChainSeen = 7 <= 8`).
- **Tỉ trọng byte hợp nhất nền**: **`bgShare = 0.8031` (`80.31%`)**, nghĩa là hơn 4/5 tổng byte của N-HOT (`~882 B` trên `1,098.27 B/w`) được đẩy ra khỏi đường găng commit sang luồng nền `BackgroundConsolidator`; chỉ `~216 B/w` nằm trên đường găng xác nhận block.
- **Chi phí đọc lạnh trong bão**: `stormReadP99 = 235.49 us` (`235.4895 us`).

### 5.4. Quét Dung lượng Cache `Fig. 5` (`p1..p20`) & Diễn biến 3 Pha `cache.csv`

- **Phụ phí bộ nhớ `CachedCmr` (`E7.jsonl`)**: **`memOver = 0.554312` (`55.43%`**, `IQR/med = 0.08%`). Với cùng ngân sách RAM, dung lượng slot của N-HOT giảm theo hệ số `1 / 1.554312 = 0.6434×` (`-35.66%` số slot).
- **Điểm vận hành chính `p2`**: Trên cây `10M` (`N_internal = 494,985` nút), quy tắc đăng ký trước chọn `p2` vì tại `p5` `hitBenignM = 0.9960 >= 0.99` còn tại `p2` `hitBenignM = 0.9763 < 0.99`. Tại `p2`: `C_slot = 9,900` slot (`MHOT` & `N-HOT Same-Slot`) và `C_ram = 6,369` slot (`N-HOT Equal-RAM`).

#### Bảng 5 mức dung lượng `Fig. 5` (`E4/E5.jsonl` tại `p2` — Lớp A; `p1/p5/p10/p20` từ `LOG.md §10.2` — Lớp B)

| Mức dung lượng (`C_slot / C_ram`) | `MHOT-LRU (C_slot)` (`hitB / hitA / p99A`) | `MHOT+S3FIFO (C_slot)` (`hitB / hitA / p99A`) | `N-HOT Same-Slot (C_slot)` (`hitB / hitA / p99A`) | `N-HOT Equal-RAM (C_ram)` (`hitB / hitA / p99A`) |
|---|---|---|---|---|
| `p1` (`4,950` / `3,185`) | `0.9311 / 0.7189 / 19.80 us` | `0.8700 / 0.7138 / 19.59 us` | `0.9605 / 0.7189 / 95.67 us` | `0.9298 / 0.7178 / 94.41 us` |
| **`p2` (`9,900` / `6,369`, Chính)** | `0.9763 / 0.7213 / 19.51 us` | `0.9229 / 0.7163 / 19.14 us` | `1.0000 / 0.7299 / 90.14 us` | **`0.9914 / 0.7201 / 96.33 us`** |
| `p5` (`24,749` / `15,923`) | `0.9960 / 0.7213 / 18.59 us` | `0.9695 / 0.7480 / 18.61 us` | **`1.0000 / 0.9995 / 4.97 us`** | `1.0000 / 0.7464 / 83.54 us` |
| `p10` (`49,498` / `31,846`) | `1.0000 / 0.8840 / 15.30 us` | `0.9962 / 0.7732 / 18.30 us` | **`1.0000 / 1.0000 / 4.79 us`** | **`1.0000 / 1.0000 / 4.78 us`** |
| `p20` (`98,997` / `63,692`) | `1.0000 / 0.9530 / 14.79 us` | `0.9987 / 0.8145 / 17.45 us` | **`1.0000 / 1.0000 / 4.91 us`** | **`1.0000 / 1.0000 / 4.87 us`** |

*(Tại `p2` Equal-RAM: `pNineNineBenignM = 14.054 us`, `pNineNineBenignN = 28.827 us`, `hitAttackMS = 0.716303`.)*

#### Diễn biến 3 Pha theo từng Block (`cache.csv`, `300` blocks tại `p2` Equal-RAM: `MHOT 9,900` vs `N-HOT 6,369`)

| Giai đoạn (`cache.csv`) | `MHOT-LRU` (Mean / Median / Min–Max) | `N-HOT Equal-RAM` (Mean / Median / Min–Max) | Nhận xét cơ chế |
|---|---|---|---|
| **Pha 1: Pre-attack** (`blocks 0..99`) | `0.9776 / 0.9762` (`0.9700–1.0000`) | **`0.9902 / 0.9904`** (`0.9729–0.9944`) | S3-FIFO loại bỏ nhiễu truy cập 1 lần, giữ tỉ lệ trúng benign cao hơn dù ít hơn `35.7%` slot |
| **Pha 2: Attack** (`blocks 100..199`) | `0.7213 / 0.7216` (`0.7169–0.7256`) | `0.7202 / 0.7204` (`0.7161–0.7357`) | Ở ngưỡng nhỏ `p2` (< tập làm việc tấn công + trace), cả hai đều bão hòa tại `~72%` hit |
| **Pha 3: Recovery** (`blocks 200..299`) | `0.9708 / 0.9765` (`0.8516` tại block 200 -> `0.9783` tại block 299) | **`0.9839 / 0.9939`** (`0.8491` tại block 200 -> **`0.9975`** tại block 299) | Sau khi hết tấn công, N-HOT phục hồi nhanh hơn và đạt gần `100%` (`99.75%`) |

**Phân tích phân kỳ hai vùng dung lượng cache**:
1. **Vùng cache nhỏ (`p1`–`p2`, hoặc `p5` Equal-RAM)**: Khi dung lượng nhỏ hơn tập làm việc của `7,741` nút tầng 2/đáy + tập nóng trace, tỷ lệ hit tấn công của cả hai là `~72%`. Tuy nhiên, mỗi lần **cache miss** trên N-HOT phải giải mã chuỗi delta `D3` (tới `L` lookup) thay vì đọc 1 bản full như MHOT, đẩy `p99AttackN` lên **`90.14–96.33 us`** (so với `19.51 us` của MHOT).
2. **Vùng cache đủ ngưỡng (`>= p5` Same-Slot `24,749` slots, hoặc `>= p10` Equal-RAM `31,846` slots, tức tương đương `>= 2.0–2.5%` toàn bộ cấu trúc hoặc cấu hình 2 GB mặc định ở Table 2)**: Hàng đợi bảo vệ `main` của S3-FIFO chặn đứng hoàn toàn sự xói mòn từ block tấn công, đưa **`hitAttackN` lên `99.95%–100.00%`** và kéo **`p99AttackN` tụt sâu xuống `4.78–4.97 us`** — **nhanh hơn `3.0×–3.7×`** (`3.74×` tại `p5` Same-Slot, `3.20×` tại `p10`, `3.04×` tại `p20` Equal-RAM) so với `MHOT-LRU` (`14.79–18.59 us`). Ở `p10` (`10%`), `MHOT-LRU` vẫn bị tụt hit xuống `88.40%` (`p99A = 15.30 us`), còn N-HOT đạt tuyệt đối `100.00%` (`4.78 us`).

### 5.5. Bằng chứng, Đọc Điểm Lạnh & Tương thích Bit-for-Bit (`E5`, `E7`)

- **Tương thích gốc cây (`rootMatchEpochs`)**: **`500 / 500` epoch** khớp bit-for-bit giữa MHOT và N-HOT trên cả `k = 16, 32, 64` (xác thực Theorem 3).
- **Kích thước & xác minh bằng chứng (`proofB`, `verifyUs`)**: Kích thước một bằng chứng `HOTProof` (bincode) là **`2,274.0 B`** — giống hệt giữa MHOT và N-HOT. Thời gian xác minh một bằng chứng trên Native là **`verifyUs = 10.2045 us`** (`IQR/med = 1.01%`).
- **Chi phí đọc điểm lạnh toàn cây (`readRatio`)**: Khi tắt hoàn toàn node cache, thời gian đọc ngẫu nhiên một khóa trên N-HOT chậm hơn MHOT **`+18.10%` (`readRatio = 1.18095`**, `IQR/med = 2.63%`, min `1.1328` – max `1.2121`), do các node nằm trên chuỗi delta phải đọc tối đa `1 + L` bản ghi (`maxChainSeen = 7 <= L = 8`). Trong vận hành thực tế có node cache, các tầng trên nằm thường trú trong RAM nên phần lớn truy vấn không chạm chuỗi delta.

---

## 6. Đối chiếu Giải pháp Thay thế Repricing Gas (`E8`) trên Số liệu Native

Một đề xuất thay thế ở tầng giao thức (protocol layer) là tăng giá gas (`surcharge`) cho mỗi ghi lạnh sao cho chi phí commit trên mỗi đơn vị gas của block tấn công (`Attack`) không vượt quá block thông thường (`Trace`). Theo công thức chuẩn của `E8` (`tools/analysis/verify_e8_repricing.py`, `results/native/E8/`):

$$\text{surch} = \left(\frac{c_{\text{Adv}}}{c_{\text{Trace}}} - 1\right) \cdot g_{\text{atk}}, \qquad \text{benignGasUp} = \frac{\text{traceWrites} \cdot \text{surch}}{60,000,000}$$

với `traceWrites = 1,859.22` ghi/đơn vị `60M gas`.

| Nguồn `g_atk` | Scheme | `cAdv` (ms) | `cTrace` (ms) | `ampT = cAdv/cTrace` | `surch` (gas/ghi) | `benignGasUp` | Hệ số tăng giá ghi tấn công |
|---|---|---:|---:|---:|---:|---:|---|
| `opcode_7750` (`7,750`) | `MHOT` | `84.8715` | `17.7305` | `4.7868×` | `29,347.33` | **`90.94%`** (`0.909386`) | `4.79×` (`37,097` gas) |
| `opcode_7750` (`7,750`) | `N-HOT` | `41.2070` | `8.0120` | `5.1432×` | `32,109.49` | **`99.50%`** (`0.994977`) | `5.14×` (`39,859` gas) |
| `fork_gAtkMeas` (`8,451.28`) | `MHOT` | `84.8715` | `17.7305` | `4.7868×` | `32,002.90` | **`99.17%`** (`0.991674`) | `4.79×` (`40,454` gas) |
| `fork_gAtkMeas` (`8,451.28`) | `N-HOT` | `41.2070` | `8.0120` | `5.1432×` | `35,015.01` | **`108.50%`** (`1.085010`) | `5.14×` (`43,466` gas) |

### Phân tích Trung thực Hiện tượng `surchN > surchM` trên Ubuntu Native

Kết quả thực đo trên Ubuntu Native ghi nhận **`surchN > surchM`** (`32,109 > 29,347` và `35,015 > 32,003` gas). Nguyên nhân thuần túy mang tính toán học và hệ thống khi bỏ lớp ảo hóa:

1. **Độ nhạy giả tạo với mẫu số `cTrace` cực nhỏ**: Khi chạy trực tiếp trên Ubuntu Native + NVMe, thời gian commit lành tính `cNTrace` của N-HOT giảm sâu tới chỉ còn **`8.01 ms`** — chạm gần ngưỡng chi phí nền cố định của một chu kỳ `RocksDB flush` — nhanh hơn `2.21×` so với `cMTrace` (`17.73 ms`). Trong khi đó, thời gian `cNAdv` là `41.21 ms` (nhanh hơn `2.06×` so với `cMAdv = 84.87 ms`). Vì `cNTrace` giảm sâu hơn một chút ở tỉ lệ phần trăm so với `cNAdv`, tỉ số `cAdv / cTrace` của N-HOT (`5.1432×`) lớn hơn MHOT (`4.7868×`) khoảng `7.4%`, dù **cả tử số lẫn mẫu số của N-HOT đều nhanh hơn MHOT quá một nửa**.
2. **Độ lệch trễ tuyệt đối và chuẩn hóa mật độ ghi `4.1636×`**:
   - Nếu xét theo độ lệch trễ tuyệt đối `cAdv - cTrace`, N-HOT chỉ tăng thêm **`33.20 ms`**, đúng bằng một nửa của MHOT (**`67.14 ms`**).
   - Phần lớn tỉ số `5.1432×` của N-HOT không đến từ khuếch đại cây, mà từ **mật độ ghi `4.1636×`** (`7,741 / 1,859.22`). Sau chuẩn hóa mật độ ghi, chi phí commit mỗi thao tác ghi của N-HOT là `4.31 us/w` (`Trace`) vs `5.32 us/w` (`Attack`) — tức chỉ chênh `1.235×` do tính cục bộ chia sẻ của giao dịch thật (`Trace`) mà **không một cấu trúc dữ liệu theo từng node nào có thể xóa bỏ bằng định giá phẳng**.
3. **Kết luận so sánh giải pháp**:
   - Repricing gas đòi hỏi sửa đổi đồng thuận toàn mạng lưới (hard fork) nhưng lại **trừng phạt người dùng lương thiện** bằng mức tăng phí gas trung bình **`+90.94%` đến `+108.50%`** (gần gấp đôi chi phí block `Trace`), đồng thời công thức theo tỉ số `cAdv/cTrace` tự mâu thuẫn khi trừng phạt nặng hơn các client đã tối ưu `cTrace` xuống ngưỡng miligiây thấp.
   - Ngược lại, **N-HOT** là giải pháp thuần phía client (không cần hard fork, tương thích 100% gốc và proof), giải quyết triệt để nút thắt thực tế của validator bằng cách hạ trực tiếp `cAdv` từ `84.87 ms` xuống **`41.21 ms`** và nâng ngưỡng gas an toàn `G*` lên **`728.0M gas`** (`τ = 500 ms`).

---

## 7. Đánh giá Trung thực Các Giới hạn & Đánh đổi Còn Tồn tại

Dựa trên 100% dữ liệu thực đo Ubuntu Native, 5 giới hạn và đánh đổi sau cần được nhìn nhận thẳng thắn:

1. **Phụ phí RAM Cache `memOver = 55.43%` & Độ trễ Đuôi ở Cache Nhỏ (`Fig. 5`)**:
   - Lưu trữ `P(m) - 1` nút băm nội bộ `CachedCmr` làm tăng `55.43%` dung lượng bộ nhớ trên mỗi node trong cache, khiến số lượng slot chứa được trên cùng ngân sách RAM giảm `35.66%`.
   - Khi cache quá nhỏ (`p1`–`p2`, hoặc `p5` Equal-RAM), cache miss gặp chuỗi delta `D3` đẩy `p99AttackN` lên **`83.5–96.3 us`** (cao hơn mức `18.6–19.8 us` của MHOT), và `p99BenignN` tại `p2` Equal-RAM là `28.83 us` (so với `14.05 us` của MHOT). Hệ thống chỉ phát huy tối đa hiệu quả S3-FIFO khi dung lượng cache đạt ngưỡng `>= p5` Same-Slot (`24,749` slots) hoặc `>= p10` Equal-RAM (`31,846` slots, nơi `p99AttackN` hạ xuống `4.78 us`).
2. **RocksDB Write Amplification Tương đối trên `Trace` (`waNTrace = 4.090` vs `waMTrace = 2.585`)**:
   - Dù N-HOT giảm WA `-33.6%` trên `Uniform` (`1.935` vs `2.915`) và giữ ngang trên `Attack` (`2.480` vs `2.453`), trên `Trace` lượng payload logic rất nhỏ (`655.69 B/w`) khiến chi phí ghi nhật ký WAL, metadata SSTable và compaction nền của RocksDB kéo WA tương đối lên `4.090`. Tuy vậy, xét về hao mòn SSD thực tế (`b × wa`), N-HOT vẫn chỉ ghi **`2.68 KB/w`** xuống đĩa — ít hơn MHOT **`4.89×`** (`13.12 KB/w`) và ít hơn MPT **`10.06×`** (`26.97 KB/w`).
3. **Đọc Điểm Lạnh Toàn Cây Chậm Hơn `+18.10%` (`readRatio = 1.181×`)**:
   - Khi hoàn toàn không có cache (`cold read`), việc duyệt ngược chuỗi delta tới tối đa `L = 8` bước khiến tốc độ đọc điểm của N-HOT chậm hơn MHOT `18.10%`, và `p99` đọc lạnh tăng tỉ lệ theo `L` (`58.73 us` ở `L = 2` -> `120.30 us` ở `L = 8` -> `381.58 us` ở `L = 32`).
4. **Hiện tượng `surchN > surchM` ở `E8` & Jitter trên Cửa sổ Nhỏ (`cNTrace IQR/med = 14.29%`)**:
   - Tỉ số `cNAdv / cNTrace = 5.1432×` lớn hơn `cMAdv / cMTrace = 4.7868×` trên Native do `cNTrace` quá nhỏ (`8.01 ms`), dẫn đến `surchN > surchM` nếu áp dụng máy móc công thức repricing tỉ số.
   - Bên cạnh đó, trên cửa sổ 20 đơn vị của Stage B1, các giá trị thời gian rất nhỏ (`8.01 ms`) nhạy cảm với jitter lập lịch/NVMe (`cNTrace IQR/med = 14.29%`, `cMAdv iqrMax = 10.55%`), đòi hỏi cờ `--allow-wsl2-jitter` trong pipeline kiểm toán tự động.
5. **Giới hạn về Phạm vi Mô hình & Kịch bản Thực nghiệm**:
   - Kịch bản tấn công chính đo trên thao tác sửa đổi slot (`c_s = 1`, không tạo node mới) tại quy mô `10M` (`k = 16, 32, 64`) và `30M` (`k = 64`), trong khi hành vi ở quy mô `1B` khóa được nội suy thông qua mô hình giải tích `costmodel.py` và cận Theorem 2 (vốn dự phòng hệ số `c_s = 3` cho split/churn vốn đắt gas hơn `4.42×`: `22,100` vs `5,000` gas).
   - Ở `Table 2`, `wa*` của MPT được thu thập từ Stage B1 (`20` đơn vị) thay vì Stage B2 (`200` đơn vị) như MHOT và N-HOT do chi phí thời gian chạy `MPT` (`cPUni = 1,886.75 ms/đơn vị`).

---

## 8. Kết luận & Khuyến nghị Triển khai

Trên dữ liệu thực nghiệm **Ubuntu Native (`46c578d`)** với hàm băm chuẩn Ethereum Keccak-256, **N-HOT khắc phục triệt để điểm nghẽn khuếch đại commit của MHOT** mà không đánh đổi tính tương thích giao thức:
- **Chống tấn công & Ổn định Commit**: Giảm **`8.69×`** byte ghi logic (`9,546.57 -> 1,098.27 B/w`), giảm **`8.60×`** byte ghi đĩa vật lý (`23.42 -> 2.72 KB/w`), giảm **`3.92×`** hoán vị Keccak (`70.51 -> 18.01`), tăng tốc commit **`2.06×`** (`84.87 -> 41.21 ms`), và nhân đôi ngưỡng gas an toàn lên **`728.0M gas`** (`τ = 500 ms`).
- **Tăng tốc Vận hành Lành tính & Mở rộng Fan-out**: Tăng thông lượng `Warm` trên mọi quy mô (`+35.55%` tại `1M`, `+12.49%` tại `Trace`, `+4.71%` tại `10M`), giữ chi phí ghi phẳng khi mở rộng fan-out lên `k = 64` (**`12.02×`** ít byte hơn MHOT ở `30M` khóa), và duy trì **100% tương thích gốc & bằng chứng (`500/500`, `2,274 B`)**.

### Khuyến nghị Cấu hình Triển khai Thực tế
1. **Tham số giới hạn chuỗi delta `L = 8` (`DEFAULT_CHAIN_L = 8`)**: Cân bằng tối ưu giữa tiết kiệm băng thông ghi (`1,098.27 B/w`, `80.31%` hợp nhất ở luồng nền) và độ trễ đọc lạnh (`p99 = 120.30 us`), ngăn bão hợp nhất hiệu quả (`stormCommitN = 44.28 ms`).
2. **Ngân sách Node Cache tối thiểu `>= 5%` Same-Slot (`>= 10%` Equal-RAM so với tổng số internal node)**: Ví dụ `>= 32K` slot cho cây `10M` khóa (`>= ~100–256 MB`, hoặc cấu hình chuẩn `2 GB` của nút full node Ethereum) để đảm bảo `S3-FIFO` nằm trong vùng miễn nhiễm quét (`hitAttack = 100.00%`, `p99Attack = 4.78 us`).
3. **Phân bổ tài nguyên nền cho `BackgroundConsolidator`**: Dành tối thiểu 1 nhân CPU rỗi cho worker hợp nhất nền (`batch = 512`, tốc độ thực đo `~295K` nodes/s) và giữ nguyên bất biến thứ tự **`self.db.flush()` trước `enqueue_batch()`** để đảm bảo chuỗi delta không bao giờ vượt `L + 1`.
4. **Lộ trình áp dụng**: Triển khai N-HOT trực tiếp ở lớp lưu trữ client (state DB) mà không cần thay đổi quy tắc đồng thuận hay giá gas (tránh tác dụng phụ tăng `+91%` đến `+108.5%` chi phí gas cho giao dịch lương thiện như phương án repricing `E8`).
