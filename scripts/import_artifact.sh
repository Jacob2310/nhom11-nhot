#!/usr/bin/env bash
# Chép workspace ASB (gồm MHOT gốc) từ vendor/ vào workspace/ để commit làm mốc gốc, chưa sửa gì.
# Chỉ chạy MỘT lần cho cả nhóm, trên repo vừa tạo.
set -euo pipefail

cd "$(dirname "$0")/.."
if [ -e workspace ] && [ -n "$(ls -A workspace 2>/dev/null)" ]; then
  echo "!! workspace/ đã có nội dung. Không ghi đè." >&2
  exit 1
fi

src_root="vendor/authenticated-storage-benchmarks-paper-artifact-v1.0.0"
[ -d "$src_root" ] || { echo "!! Chưa có $src_root. Chạy scripts/fetch_artifact.sh trước." >&2; exit 1; }

# Tar có thể bọc thêm một thư mục: lấy thư mục chứa Cargo.toml của workspace.
ws=$(dirname "$(find "$src_root" -maxdepth 3 -name Cargo.toml -printf '%d %p\n' | sort -n | head -1 | cut -d' ' -f2)")
echo ">> Workspace ASB: $ws"

mkdir -p workspace
cp -a "$ws"/. workspace/
rm -rf workspace/target workspace/.git

# Báo nếu workspace có toolchain riêng khác với file ở gốc repo.
for t in workspace/rust-toolchain workspace/rust-toolchain.toml; do
  if [ -f "$t" ]; then
    echo ">> Workspace có $t:"; cat "$t"
    echo "   (gốc repo cố định nightly-2023-01-20; nếu khác, báo nhóm trước khi commit)"
  fi
done

[ -d workspace/asb-authdb/persistent-hot ] && echo ">> Tìm thấy MHOT: workspace/asb-authdb/persistent-hot"

echo
echo "Tiếp theo:"
echo "  git add workspace && git commit -m \"Import MHOT artifact paper-artifact-v1.0.0 (unmodified)\" && git push"
