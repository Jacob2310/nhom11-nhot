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
| 2026-12-10 | Kiet (agent) | K1, T1, K3 | `kiet/e1-e4-keccak` (from `0738c81`) | Branch cleanup; T1 `\Gnew` fixed (`main.pdf` 14p OK); K3.3 sanity `4848 B` / `34` perms OK; K1.5 1M `--hash-algo keccak`: `76,170 ops/s`, `656.4 ms/epoch`, `Tree height: 6`; K3.4-K3.5 smoke: `7741 writes`, `52.905 ms`, `1782.42 B/w`, `15.96 perms/w`. |
