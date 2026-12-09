#!/usr/bin/env bash
# K5.3: Repeat headline Table 2 (E4) runs on Ubuntu native (dual-boot) with machine="ryzen7-h260-native".
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK_DIR="${WORK_DIR:-$HOME/kiet_nhot_work}"
export CARGO_TARGET_DIR="${WORK_DIR}/target"
export CMAKE_POLICY_VERSION_MINIMUM=3.5

cd "${REPO_DIR}/workspace"
cargo build --release --features parallel-commit --bin nhot-eval

"${CARGO_TARGET_DIR}/release/nhot-eval" run-e4 \
  --ckpt-root "${WORK_DIR}/checkpoints" \
  --attack-bin "${WORK_DIR}/checkpoints/attack_7741_k32_10m.bin" \
  --work-dir "${WORK_DIR}/tmp/e4_native_run" \
  --out-dir "${REPO_DIR}/results/raw/E4_native" \
  --rounds 10 \
  --units 20 \
  --cache-mb 2048

python3 "${REPO_DIR}/tools/analysis/emit_e4_jsonl.py" \
  --rounds-jsonl "${REPO_DIR}/results/raw/E4_native/e4_rounds_summary.jsonl" \
  --setup-json "${REPO_DIR}/results/raw/E4/setup_and_dirty.json" \
  --e1-json "${REPO_DIR}/results/raw/E1/e1_hot_k32_10m.json" \
  --output "${REPO_DIR}/results/E4/E4_native.jsonl" \
  --machine "ryzen7-h260-native"
