# Nhật ký đo

Ghi mỗi phiên đo: ngày, người, máy, commit, cấu hình, sự cố (máy nóng, WSL2 khởi động lại, ...).

## Máy

| Mục | Giá trị |
|---|---|
| Máy | Laptop của Duy, AMD Ryzen 7 H 260 (8C/16T, AVX-512), 32 GB RAM, SSD NVMe (`machine = "ryzen7-h260-wsl2"`) |
| Hệ điều hành | Windows + WSL2, Ubuntu 26.04.1 LTS |
| `.wslconfig` | memory=28GB, processors=16 |
| Power mode | Best performance, cắm sạc |
| Rust | `rustc 1.68.0-nightly (4c83bd03a 2023-01-19)` (`CMAKE_POLICY_VERSION_MINIMUM=3.5`, GCC C23 workaround `-std=gnu11` in `workspace/.cargo/config.toml`) |
| Hàm băm | Keccak-256 ONLY (`--hash-algo keccak`; `tiny-keccak`; empty vector `c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470`) |

## Phiên đo

| Ngày | Người | Thí nghiệm | Commit | Ghi chú |
|---|---|---|---|---|
| 2026-12-10 | Kiet (agent) | K1, T1, K3 | `51028fb` (`kiet/e1-e4-keccak`) | Branch cleanup; T1 `\Gnew` fixed (`main.pdf` 14p OK); K3.3 sanity `4848 B` / `34` perms OK; K1.5 1M `--hash-algo keccak`: `76,170 ops/s`, `656.4 ms/epoch`, `Tree height: 6`; K3.4-K3.5 smoke: `7741 writes`, `52.905 ms`, `1782.42 B/w`, `15.96 perms/w`. |
| 2026-12-10 | Kiet (agent) | E1 (`K2.1`–`K2.6`), `prepare-attack` (`K4.3`, `K4.6`), `K4.7` Fail-Stop | `51028fb` | Checkpoints: `hot_k32_1m` (8.13s), `mpt_1m` (25.94s), `hot_k32_10m` (182.66s), `mpt_10m` (571.90s). E1 PASS (`results/E1/E1.jsonl`): `hMeas=5`, `phiMeas=0.662582`, `occ_sum=1.000000`, `histFull=occF=0.022754`, `n_by_height=[477901, 16463, 588, 32, 1]` (vs theory `+14.70% / -5.18% / -18.78%`). `prepare-attack` (`results/raw/E4/setup_and_dirty.json`): `setupFull=1.000000`, `dirtyLOne=7741`, `dirtyLTwo=7741`, `dirtyLThree=588`, `probe_bMAdv=9546.568 B/w` (<=10171), `probe_hMAdv=70.505 perms/w` (<=71). **STOPPED before `run-e4` at `K4.7`**: `piFull_any_fill=0.038332`, `piFull_strict=0.010726`, `hist_key_weighted_m31=0.033709` < `0.05`. |

## Ghi chú K4.7 Fail-Stop & Chặn ngoài phạm vi

- **K4.7 (`piFull ∈ [0.05, 0.5]`)**: Trên HOT `k=32` với `10M` khóa Keccak-256, làn sóng tách nút cây nhị phân (`2^18 -> 2^19`) vừa đi qua trước `N=10M` làm giảm tỉ lệ nút đáy `m=31` (`histFull = occF = 0.022754`, `hist_key_weighted_m31 = 0.033709`) so với trạng thái `1M` khóa (`occF = 0.051305`, `hist_key_weighted_m31 = 0.070463`). Trong `workspace/asb-authdb/persistent-hot/src/tree/insert.rs:512-551`, nhánh *Parent Pull Up* khi leaf pushdown cũng chèn thêm entry vào nút đáy mà không tách, nên `piFull_any_fill = 0.038332` phản ánh xác suất lấp đầy thực tế của HOT (còn `piFull_strict = 0.010726` chỉ đếm normal insert không qua leaf pushdown); cả hai đều `< 0.05`, nên dừng trước `run-e4` theo quy tắc fail-stop.
- **Hạng mục bị chặn bởi phụ thuộc ngoài**:
  - `T2`, `N1`, `N2`: thiếu `kit95.py`, `tools/make_mock.py`, `claims.yaml`, và `values.json` cập nhật (`22` khóa `\V{...}` chưa có trong `overleaf-nhot/data/values.tex`).
  - `K4.2`, `K4.5` (trace), `K4.8`–`K4.9`, `K5.4`, `K6.1` (`benignGasUp`): thiếu trace 60M gas từ `E6`/`L2`.
  - `K6.1` (`surchN`, `benignGasUpN`): thiếu dữ liệu/mã `N-HOT` từ `E5`/`D5`–`D6`.
  - `K5.3`: chưa có môi trường Ubuntu native (đang chạy trên WSL2).
