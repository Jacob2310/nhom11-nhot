#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
export CMAKE_POLICY_VERSION_MINIMUM=3.5
export CARGO_TARGET_DIR=/home/unean/kiet_nhot_work/target

BINS=/home/unean/kiet_nhot_work/bins
LOG=/mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw/build_6_bins.log
mkdir -p "$BINS" "$(dirname "$LOG")"
cd /mnt/d/UIT/BlockChain/Doan/nhom11-nhot/workspace
: > "$LOG"

build_one() {
    local name="$1"
    local feats="$2"
    echo "=== Building $name ($feats) ===" | tee -a "$LOG"
    cargo +nightly-2023-01-20 build --release --bin nhot-eval --features "$feats" >> "$LOG" 2>&1
    cp "$CARGO_TARGET_DIR/release/nhot-eval" "$BINS/$name"
}

build_one nhot-eval-mhot "parallel-commit"
build_one nhot-eval-d1   "parallel-commit,d1"
build_one nhot-eval-d12  "parallel-commit,d1,d2"
build_one nhot-eval-d123 "parallel-commit,d1,d2,d3"
build_one nhot-eval-nhot "parallel-commit,d1,d2,d3,d4"
build_one nhot-eval-d4   "parallel-commit,d4"

echo "=== Building nhot-eval-mhot-e2 (frame pointers) ===" | tee -a "$LOG"
RUSTFLAGS="-C target-feature=+avx2,+bmi2 -C force-frame-pointers=yes" \
    CARGO_TARGET_DIR=/home/unean/kiet_nhot_work/target_e2 \
    cargo +nightly-2023-01-20 build --release --bin nhot-eval --features "parallel-commit" >> "$LOG" 2>&1
cp /home/unean/kiet_nhot_work/target_e2/release/nhot-eval "$BINS/nhot-eval-mhot-e2"

echo "ALL_BINS_OK"
ls -lh "$BINS"
