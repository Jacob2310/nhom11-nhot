#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
export CMAKE_POLICY_VERSION_MINIMUM=3.5
export CARGO_TARGET_DIR=/home/unean/kiet_nhot_work/target_e2
export RUSTFLAGS="-C target-feature=+avx2,+bmi2 -C force-frame-pointers=yes"

cd /mnt/d/UIT/BlockChain/Doan/nhom11-nhot/workspace
cargo +nightly-2023-01-20 build --release --bin nhot-eval --features "parallel-commit"
cp "$CARGO_TARGET_DIR/release/nhot-eval" /home/unean/kiet_nhot_work/bins/nhot-eval-mhot-e2

/home/unean/kiet_nhot_work/bins/nhot-eval-mhot-e2 e2-profile \
    --ckpt-dir /home/unean/kiet_nhot_work/checkpoints/hot_k32_10m \
    --out-json /mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw/E2/e2_profile.json \
    --pb-dir /mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw/E2 \
    --warmup 20 --commits 120 --repeats 3 | tee /mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw/E2/e2_profile.log
