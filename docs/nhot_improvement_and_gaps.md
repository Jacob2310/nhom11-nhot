# Phân tích Cải tiến của N-HOT và Các Điểm Chưa Đạt Được (Dựa trên Kết quả Thực nghiệm `734c397`)

> **Nguồn dữ liệu**: Toàn bộ số liệu trong tài liệu này được trích xuất trực tiếp từ kết quả đo thực tế trên **một commit đóng băng duy nhất `734c397`** (`--hash-algo keccak`, máy `ryzen7-h260-wsl2`, xác thực 100% single-commit provenance qua `3,952` bản ghi raw và `results/E1..E8/*.{jsonl,json}` + `figures/data/cache.csv`). Tài liệu tuân thủ trung thực tuyệt đối: không bỏ số xấu, không hạ chuẩn công bằng, nêu rõ cả cải tiến thực chất lẫn giới hạn vật lý.

---

## 1. Bối cảnh & Độ phủ Thực nghiệm (`734c397`)

- **Vấn đề gốc của MHOT**: Mỗi khi commit một block có `u` khóa ghi, MHOT sao chép (clone), băm lại toàn bộ `P(m) - 1` nút trong cây nén nội bộ + content hash, và tuần tự hóa/ghi `B(m) = 80 + 48m` byte cho mọi nút bẩn bất kể chỉ `1` nhánh con thay đổi. Dưới tấn công phân tán (`u = 7,741` ghi/60M gas vào nút đáy đầy `m = 32`), MHOT khuếch đại lên **`9,546.57 B/ghi`** và **`70.51 hoán vị Keccak/ghi`** (thực đo trên `hot_k32_10m` compacted `2.6 GB`, thỏa mãn cận Theorem 1 `≤ 10,171 B/ghi`, `≤ 71 perms/ghi`).
- **Sửa lỗi đo lường & mã nguồn trước khi chạy (`Pha 1–2`)**:
  - Khắc phục `VĐ-01` (nạp 1 commit + `compact_all()` thu checkpoint `hot_k32_10m` từ `7.8G → 2.6G`; tách rõ `warm` vs `cold`; thống nhất `MPT` dùng `Algorithm::Archive`), `VĐ-02` (đợi compaction `200` đơn vị cho WA ổn định `≥ 1.0`), `VĐ-03` (khớp tay 1-1 `MPT 8,091 B/22p` và `MHOT 17,184 B/136p`), `VĐ-07` (tách bucket `rocksdb` trong `pprof`), `VĐ-10/11` (box `full_override` cắt `prepare_levels` `6.1×`), và sửa race thứ tự `db.flush()` trước `BackgroundConsolidator` đưa `maxChainSeen` từ `12` xuống **`7 ≤ 8`**.
- **Độ phủ**: Đạt **135 / 136 khóa** trong `experiment_keys.md` trên WSL2 (`E1`–`E8` + `Fig. 5`), chỉ thiếu duy nhất `nativeDev` (`K5.3` Ubuntu native).

---

## 2. Những Cải tiến Thực chất của N-HOT (Từ D1–D4)

### 2.1. Giảm mạnh Byte, Phép băm và Thời gian Commit dưới Mọi Workload (`Table 2`)

| Chỉ số (`k=32, 10M` khóa, `60M gas/unit`) | `MPT` | `MHOT` | `N-HOT (D1..D4, L=8)` | Cải tiến `N-HOT / MHOT` | Cải tiến `N-HOT / MPT` |
|---|---:|---:|---:|---|---|
| **Bytes/write — Attack (`b*Adv`)** | `2,632.97 B` | `9,546.57 B` | **`1,098.27 B`** *(<=4,884)* | **Giảm 8.69×** (`-88.5%`) | **-2.40×** |
| **Bytes/write — Uniform (`b*Uni`)** | `3,349.81 B` | `7,253.81 B` | **`827.72 B`** | **Giảm 8.76×** | **-4.05×** |
| **Bytes/write — Trace (`b*Trace`)** | `2,528.72 B` | `5,074.23 B` | **`655.69 B`** | **Giảm 7.74×** | **-3.86×** |
| **Keccak perms/write — Attack (`h*Adv`)** | `7.49` | `70.51` | **`18.01`** *(<=108)* | **Giảm 3.92×** (`-74.5%`) | `+2.40×` |
| **Keccak perms/write — Uniform (`h*Uni`)** | `9.74` | `60.68` | **`15.91`** | **Giảm 3.81×** | `+1.63×` |
| **Keccak perms/write — Trace (`h*Trace`)** | `7.76` | `44.27` | **`12.17`** | **Giảm 3.64×** | `+1.57×` |
| **Commit time — Attack (`c*Adv`)** | `208.45 ms` | `100.66 ms` | **`53.47 ms`** | **Nhanh hơn 1.88×** (`-46.9%`) | **Nhanh hơn 3.90×** |
| **Commit time — Uniform (`c*Uni`)** | `2,054.40 ms` | `157.52 ms` | **`82.87 ms`** | **Nhanh hơn 1.90×** (`-47.4%`) | **Nhanh hơn 24.8×** |
| **Commit time — Trace (`c*Trace`)** | `333.51 ms` | `29.27 ms` | **`14.43 ms`** | **Nhanh hơn 2.03×** (`-50.7%`) | **Nhanh hơn 23.1×** |
| **RocksDB WA — Attack (`wa*Adv`, 200u)** | `12.554` *(20u)* | `2.453` | `2.480` | Tương đương (`+1.1%`) | **Giảm 5.06×** |
| **RocksDB WA — Uniform (`wa*Uni`, 200u)** | `10.177` *(20u)* | `2.915` | **`1.935`** | **Giảm 33.6% WA** | **Giảm 5.26×** |
| **RocksDB WA — Trace (`wa*Trace`, 200u)** | `10.665` *(20u)* | **`2.585`** | `4.090` | Cao hơn `1.58×` | **Giảm 2.61×** |

### 2.2. Đóng góp Từng Cơ chế (`Table 5` Ablation trên `Attack`, `k=32`)

| Cấu hình | Bytes/write | Perms/write | Commit (ms) | Tác động chính |
|---|---:|---:|---:|---|
| Baseline **MHOT** (`abBase*`) | `9,546.57` | `70.51` | `100.66` | Sao chép & tuần tự hóa full node mỗi commit |
| `+ D1` (`abArena*`, Handle Arena) | `6,364.38` | `70.51` | `116.99` | Giảm 33.3% payload logic nhưng vẫn phải đọc/serialize bản full (`clone` chuyển thành delta sync) |
| `+ D1 + D2` (`abIncr*`, Incr. CMR) | `6,364.38` | **`18.01`** | `105.07` | Cắt **74.5%** phép hoán vị Keccak (`70.51 → 18.01`) |
| `+ D1 + D2 + D3` (`abDelta*`, Delta DB) | **`1,098.27`** | `18.01` | **`54.89`** | Cắt tiếp **82.7%** byte ghi (`-88.5%` tổng) và giảm commit **2×** |
| **Full `N-HOT` (`D1..D4`, `abCache*`)** | **`1,098.27`** | **`18.01`** | **`53.47`** | Giữ tối ưu byte/hash + S3-FIFO slab ổn định |

*(Phân tích tách pha `VĐ-10`: Dưới tấn công, `MHOT` tốn `142.05 ms` commit trong đó `merkle_hash = 26.05 ms`, `db_write = 92.61 ms`. `N-HOT` cắt `merkle_hash` xuống `9.84 ms` (`-62.2%`) và `db_write` xuống `35.27 ms` (`-61.9%`), đưa tổng commit xuống `60.42 ms` mặc định / `53.14 ms` khi pin core `15`. Sức nặng còn lại (~`53–60 ms`) đến từ RocksDB `WriteBatch` + `flush()` đồng bộ trên ~`7,741` khóa lá + `16,070` khóa nút delta.)*

### 2.3. Throughput Lành tính (`Table 4 Warm`) — N-HOT Vượt MHOT & MPT ở `1M` và `10M`

| Chế độ | Quy mô | `MPT` | `MHOT` | `D1` | `N-HOT` |
|---|---|---:|---:|---:|---:|
| **Warm (Chính thức)** | `1M` | `33.24` | `73.76` | `75.31` | **`92.43` K ops/s** (`+25.3%` vs MHOT) |
| **Warm (Chính thức)** | `10M` | `19.23` | `30.10` | `33.04` | **`35.72` K ops/s** (`+18.7%` vs MHOT, **`1.86×`** vs MPT) |
| **Warm (Chính thức)** | `Trace` | `33.24` | **`56.24`** | `49.56` | `54.86` K ops/s (`1.65×` vs MPT, `-2.4%` vs MHOT) |
| Cold (`drop_caches`) | `1M` | `31.99` | `39.90` | `38.52` | **`41.00` K ops/s** |
| Cold (`drop_caches`) | `10M` | **`3.83`** | `3.22` | `3.08` | `3.18` K ops/s *(bị nghẽn I/O NVMe lạnh)* |
| Cold (`drop_caches`) | `Trace` | `5.46` | `5.59` | **`5.83`** | `5.56` K ops/s |

- **Sau khi sửa lỗi checkpoint & warm-up (`VĐ-01`, `VĐ-10`)**: N-HOT nhanh hơn **cả `MPT` lẫn `MHOT`** ở `1M` (`92.43` vs `73.76` / `33.24`) và `10M` (`35.72` vs `30.10` / `19.23`), và tiệm cận `MHOT` trên `Trace` (`54.86` vs `56.24`, vượt `MPT` `33.24`). Nguyên nhân trực tiếp được đo qua `VĐ-11`: ở `10M` warm, `insert()` của `MHOT` mất `1,102.48 ms` để clone full node & cập nhật LRU, còn `D1` giảm còn `124.95 ms` và `N-HOT` giảm tiếp `commit` xuống `69.61 ms` (`total = 227 ms` vs `1,251 ms`).

### 2.4. Mở rộng theo Fan-out `k ∈ {16, 32, 64}` (gồm `k=64 @ 30M` `h_u=2`), Storm & Tương thích

- **Triệt tiêu phụ thuộc `k` (`E7`)**:
  - `MHOT` phình mạnh: `5,950.12 B` (`k=16`) → `9,546.57 B` (`k=32`) → `13,748.59 B` (`k=64, 10M`) → **`15,373.70 B`** (`k=64, 30M`, điều kiện `h_u=2` đầy đủ tương đương `k=16, 32`).
  - `N-HOT` giữ phẳng: `1,140.50 B` (`k=16`) → `1,098.27 B` (`k=32`) → `1,072.66 B` (`k=64, 10M`) → **`1,278.55 B`** (`k=64, 30M`, **giảm `12.02×` byte và `5.54×` Keccak perms so với MHOT**).
- **Consolidation Storm (`L=8`)**: `stormCommitN = 53.91 ms` (nhanh hơn **2.23×** `stormInline = 120.22 ms`), `stormChainMax = 8 ≤ L+1 = 9`, `consRate = 2,796,498.1` nút/block (`~233k` nút/s), `bgShare = 80.31%`.
- **Tương thích Tuyệt đối**: `verify-equiv` đạt **`500 / 500`** trùng bit-for-bit root & single-key proof ở cả `k = 16, 32, 64` (`proofB = 2,274 B`, `verifyUs = 11.246 us` vs `11.118 us`).

---

## 3. Các Giới hạn & Sai lệch Thực tế Còn Tồn tại (Báo cáo Trung thực)

1. **Chuẩn hóa Mật độ Ghi `4.16×` cho `ampT` & Phụ phí Repricing `E8` (`VĐ-12`, `VĐ-13`)**:
   - Tập `Attack` ghi `7,741` khóa/60M gas trong khi `Trace` WETH thực tế chỉ ghi **`1,859.22`** khóa phân biệt/60M gas (`E6`, mật độ ghi gấp **`4.1636×`**).
   - Ở `E4`/`E5`, **`cAdv / cTrace`** thô là `3.439×` ở `MHOT` (`100.66 / 29.27 ms`) và **`3.706×`** ở `N-HOT` (`53.47 / 14.43 ms`) — khi chuẩn hóa theo mật độ ghi (`÷ 4.1636×`), tỉ lệ chi phí commit/ghi là **`0.826×`** (MHOT) và **`0.890×`** (N-HOT). Do `N-HOT` rút `cNTrace` mạnh hơn (nhanh hơn `2.03×`, chỉ còn `14.43 ms`, sát ngưỡng sàn cố định của `db.flush()` RocksDB), tỉ số thô `(cAdv / cTrace - 1)` của N-HOT (`2.706`) hơi cao hơn MHOT (`2.439`), làm **`surchN` thô hơi lớn hơn `surchM`** (`20,971` vs `18,905` gas tại `7,750`; `22,869` vs `20,616` gas tại `gAtkMeas = 8,451.28`), **mặc dù chênh lệch trễ tuyệt đối `cAdv - cTrace` đã giảm nearly một nửa (`71.39 ms → 39.04 ms`)**. Điều này cho thấy repricing theo *tỉ số* `cAdv/cTrace` không thể giảm về 0 khi workload trace nhẹ (`~1.86k` ghi) bị chi phối bởi sàn I/O cố định mỗi block.
2. **Cache Fig. 5 (`memOver = 55.43%`) & Đọc Lạnh Delta (`p99AttackN`)**:
   - Trên cùng ngân sách RAM (`C_ram = round(C_slot / 1.5543)`), `CachedCmr` thu hẹp số slot của N-HOT đi ~`35.7%` (tại điểm chính `p2`: `9,900 → 6,369` slot). Kết quả: `N-HOT` đạt **`hitBenignN = 0.9914 > hitBenignM = 0.9763`** (cùng RAM), **`hitAttack = 0.9995`** ở `p5 same-slot` (`24,749` slot), nhưng ở `p2 equal-RAM` đạt `hitAttackN = 0.7201` (~bằng `0.7213` của MHOT) và tại các ngưỡng tràn slot (`p1..p2`, hoặc `p5 equal-RAM`), đọc miss chuỗi delta `D3` đẩy **`p99AttackN` lên `107.5–123.7 us`** so với `31.6–33.1 us` của MHOT (`~3.8×`), trước khi giảm xuống **`6.64–7.01 us`** khi `cap >= 10%` (`31,846+` slot).
3. **RocksDB Write Amplification trên `Trace` (`waNTrace = 4.090` vs `waMTrace = 2.585`)**:
   - Trên `Uniform` (`7,741` ghi/đơn vị, `200` đơn vị), N-HOT giảm WA **33.6%** (`2.915 → 1.935`) và trên `Attack` giữ ngang (`2.480` vs `2.453`). Riêng trên `Trace` (`~1.86k` ghi/đơn vị), payload logic mỗi đơn vị rất nhỏ (`~15 MB / 20u`) nên chi phí metadata/L0 compaction nền đẩy `waNTrace = 4.090 > 2.585` (dù tổng byte ghi vật lý ra đĩa vẫn ít hơn MHOT `~4.9×` vì payload gốc nhỏ hơn `7.74×`!).
4. **Dao động Thời gian WSL2 (`iqrMax`) & Độ lệch Tuyến tính (`linDev`)**:
   - Bộ đếm logic (`b*`, `h*`, `sk*`) ổn định gần như tuyệt đối (`IQR/med ≤ 0.04%`), nhưng trên cửa sổ `20` đơn vị dưới Hyper-V/WSL2 (`cNTrace` chỉ `14.43 ms`), biến động lập lịch ~`3–4 ms` tạo `cNTrace IQR/med = 0.3041` (`cMAdv = 0.1676`), trong khi trên cửa sổ `200` đơn vị `IQR` thu về `2.02–7.98%`.
   - Phép đo `run-linearity` (`0.5×, 1×, 2×` = `3870, 7741, 15482`) cho thấy `MHOT` (`[83.08, 142.90, 254.14] ms`, `R² = 0.9998`) và `N-HOT` (`[36.70, 62.53, 110.89] ms`, `R² = 0.9997`) tuân theo quan hệ **tuyến tính affine `c(u) = c₀ + αu`** rất chặt, nhưng phần hằng `c₀ ≈ 12–26 ms` (chi phí flush & các tầng trên dùng chung) khiến độ lệch tỉ lệ đi qua gốc `0` (`c(0.5x)/(0.5·c(1x)) - 1`) ở mức `16.3%` (`MHOT`) và `17.4%` (`N-HOT`), còn `MPT` có `linDev_mpt = 0.5421` do `20` unit warmup ấm ít lá hơn ở `0.5×` (`303.06 ms` vs `393.05 ms` ở `1×`, trong khi `2×/1× = 2.023×` chỉ lệch `+1.15%`).
5. **Chưa thực hiện ngoài phạm vi WSL2**: Đo đối chiếu Ubuntu native (`K5.3` / `nativeDev`, đã có sẵn `scripts/run_k5_native_verify.sh`) và cập nhật `overleaf-nhot`.

---

## 4. Kết luận Tổng quát

Sau khi sửa triệt để toàn bộ lỗi đo lường, chuẩn hóa checkpoint, và sửa lỗi thứ tự `db.flush()` trước background consolidation trên cùng một commit đóng băng **`734c397`**:
- **N-HOT cải tiến đúng bản chất ở cả nút thắt tấn công lẫn throughput lành tính**: giảm **`8.69×`** byte payload, **`3.92×`** Keccak permutations, tăng tốc commit **`1.88–2.03×`** trên mọi workload (`1.90×` Uniform, `2.03×` Trace, `1.88×` Attack), **vượt MHOT về throughput lành tính ở `1M` (`92.43` vs `73.76` K ops/s) và `10M` (`35.72` vs `30.10` K ops/s)**, triệt tiêu sự phụ thuộc vào `k ∈ {16, 32, 64}` (giảm `12.02×` ở `k=64 @ 30M`), đảm bảo `500/500` tương thích bit-for-bit, và duy trì `maxChainSeen = 7 ≤ 8`.
- **Giới hạn thật còn lại là mang tính cấu trúc chứ không phải lỗi cài đặt**: phụ phí RAM `55.43%` của `CachedCmr` thu hẹp dung lượng cache tương đương RAM (`p99AttackN` cao khi cache tràn ở ngưỡng ≤5%), hệ số WA trên `Trace` tải nhẹ (`4.09`), và phần trễ nền cố định `c₀ ≈ 12 ms` khiến `cAdv/cTrace` theo tỉ số không giảm xuống thấp hơn MHOT dù chênh lệch tuyệt đối đã giảm `45%`.
