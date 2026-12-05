# N-HOT – Nhóm 11 (NT547)

Mã nguồn và kết quả đo cho bài báo **"Width Is the New Depth: Commit-Amplification Attacks on
Height-Optimized Authenticated Blockchain State and the N-HOT Defense"** (dự định nộp IEEE TDSC).

Thành viên: Lục Vĩnh Kiệt (E1, E4, E8, tổng hợp số liệu) · Huỳnh Thanh Duy (cài đặt N-HOT, E5) ·
Phạm Quang Linh (E2, E3, E6, E7). Giảng viên hướng dẫn: Trần Tuấn Dũng.

## Quyết định đã chốt

Xem `docs/decisions.md`. Tóm tắt:

| Mục | Giá trị |
|---|---|
| Hàm băm | **Keccak-256** (không dùng BLAKE3 cho bất kỳ số nào đưa vào bài) |
| Mã gốc MHOT | `paper-artifact-v1.0.0`, Zenodo DOI 10.5281/zenodo.20338741 (kèm bài USENIX Security '26) |
| Rust | `nightly-2023-01-20` (cố định trong `rust-toolchain.toml`) |
| Máy đo chính thức | Laptop của Duy, AMD Ryzen 7 H 260, 32 GB, NVMe, Ubuntu trong WSL2 |

## Cài đặt lần đầu (Ubuntu / WSL2)

```bash
sudo apt update
sudo apt install -y build-essential cmake git curl pkg-config libssl-dev python3 python3-pip
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
rustup toolchain install nightly-2023-01-20

git clone <URL repo này> nhom11-nhot && cd nhom11-nhot
bash scripts/fetch_artifact.sh          # tải 3 gói MHOT từ Zenodo, kiểm tra MD5, giải nén vào vendor/
```

Lần đầu tiên của cả nhóm (chỉ **một người** làm, sau đó mọi người pull):

```bash
bash scripts/import_artifact.sh         # chép workspace ASB vào workspace/ để commit làm mốc gốc
git add workspace && git commit -m "Import MHOT artifact paper-artifact-v1.0.0 (unmodified)"
git push
```

Build và kiểm tra:

```bash
cd workspace
export CMAKE_POLICY_VERSION_MINIMUM=3.5
cargo build --release
./target/release/asb-main --help        # ghi lại các tuỳ chọn vào results/LOG.md
```

## Cấu trúc thư mục

```
workspace/          mã ASB + MHOT gốc (commit đầu tiên không sửa gì), N-HOT phát triển ở đây
scripts/            tải artifact, tiện ích chạy đo
tools/analysis/     script đọc log thô -> JSONL (không gõ số tay)
results/E1..E8/     JSONL kết quả đo, mỗi dòng một lần đo
results/raw/        log gốc, CSV thô, profile (KHÔNG commit, đã có trong .gitignore)
results/LOG.md      nhật ký máy, phiên bản, sự cố
docs/               quyết định, quy ước
vendor/             gói tải từ Zenodo (KHÔNG commit)
```

## Quy ước

Đọc `CONTRIBUTING.md` trước khi push: nhánh, commit, định dạng JSONL.
Không chạy tấn công trên mạng thật (mainnet hay testnet công khai); mọi thí nghiệm chạy cục bộ.

## Nguồn gốc mã

Thư mục `workspace/` bắt đầu từ artifact của Xie et al., "MHOT: Height-Optimized Authenticated Data Structure
for Blockchain State Commitment", USENIX Security 2026, https://doi.org/10.5281/zenodo.20338741 (CC-BY-4.0).
