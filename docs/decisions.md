# Quyết định của nhóm

| Mã | Ngày | Quyết định | Lý do |
|---|---|---|---|
| C1 | 05/12/2026 | Hàm băm Keccak-256 cho mọi phép đo | Bản thảo và bài MHOT gốc dùng Keccak để tương thích Ethereum. Số đo cũ bằng BLAKE3 bỏ hết, không trộn |
| C2 | 05/12/2026 | Mã gốc: MHOT `paper-artifact-v1.0.0` (Zenodo 10.5281/zenodo.20338741, bản mới nhất, 22/05/2026); Rust `nightly-2023-01-20` | Artifact chính thức của bài USENIX Security '26 (tr. 1067–1086); nightly theo cấu hình workspace ASB |
| C3 | 05/12/2026 | Máy đo chính thức: laptop của Duy (Ryzen 7 H 260) | Mọi số chính đo trên cùng một máy |
| C4 | 05/12/2026 | Repo mới, làm lại từ đầu từ artifact gốc chưa sửa | Repo cũ (Nhom11_Caitien_mHOT-K-Optimization) lẫn nhiều thử nghiệm và số đo BLAKE3 |

## MD5 của các gói artifact

| Gói | MD5 |
|---|---|
| authenticated-storage-benchmarks-paper-artifact-v1.0.0.tar.gz | d6dfd4d2da17b57da2b1df74ac6e9ea1 |
| evm-io-fetch-paper-artifact-v1.0.0.tar.gz | f3bb5628b9bb288efbfaa9e774d50b20 |
| exporter-paper-artifact-v1.0.0.tar.gz | 3c277435db87f90b42e7d87b85dbd94c |

## Kiểm tra Keccak-256

Keccak-256 của chuỗi rỗng phải là
`c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470`
(Keccak gốc của Ethereum, khác SHA3-256 chuẩn NIST).

## Còn phải chốt

- Lịch dùng máy của Duy; Kiệt và Linh chạy bằng cách ngồi trực tiếp hay SSH.
- Ai viết bộ đếm byte/hoán vị (K3 và I0.1), ai viết bộ lấy mẫu slot attack (E3 và E4).
