#!/usr/bin/env bash
# Tải 3 gói artifact MHOT paper-artifact-v1.0.0 từ Zenodo, kiểm tra MD5, giải nén vào vendor/.
set -euo pipefail

cd "$(dirname "$0")/.."
RECORD="https://zenodo.org/records/20338741/files"
mkdir -p vendor
cd vendor

declare -A MD5=(
  [authenticated-storage-benchmarks-paper-artifact-v1.0.0.tar.gz]=d6dfd4d2da17b57da2b1df74ac6e9ea1
  [evm-io-fetch-paper-artifact-v1.0.0.tar.gz]=f3bb5628b9bb288efbfaa9e774d50b20
  [exporter-paper-artifact-v1.0.0.tar.gz]=3c277435db87f90b42e7d87b85dbd94c
)

for f in "${!MD5[@]}"; do
  if [ ! -f "$f" ]; then
    echo ">> Tải $f"
    curl -fL --retry 3 -o "$f" "$RECORD/$f?download=1"
  fi
  got=$(md5sum "$f" | cut -d' ' -f1)
  if [ "$got" != "${MD5[$f]}" ]; then
    echo "!! MD5 sai cho $f: $got (mong đợi ${MD5[$f]}). Xoá file và chạy lại." >&2
    exit 1
  fi
  echo "OK  $f"
  dir="${f%.tar.gz}"
  [ -d "$dir" ] || { mkdir -p "$dir" && tar -xzf "$f" -C "$dir"; }
done

echo
echo "Đã giải nén vào vendor/. Bước tiếp theo (chỉ một người làm, lần đầu): bash scripts/import_artifact.sh"
