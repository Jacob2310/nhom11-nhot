#!/usr/bin/env bash
# K5.3: Repeat headline Table 2 (E4+E5 trace/uniform/attack) and E2 runs on Ubuntu native
# with machine="ryzen7-h260-native" and compute nativeDev across all overlapping headline ratios.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK_DIR="${WORK_DIR:-$HOME/kiet_nhot_work}"
export CARGO_TARGET_DIR="${WORK_DIR}/target"
export CMAKE_POLICY_VERSION_MINIMUM=3.5
export RUSTFLAGS="-C target-cpu=native -C force-frame-pointers=yes"

cd "${REPO_DIR}/workspace"
cargo build --release --features "parallel-commit" --bin nhot-eval
cp "${CARGO_TARGET_DIR}/release/nhot-eval" "${WORK_DIR}/bins/nhot-eval-mhot-native"

cargo build --release --features "parallel-commit d1 d2 d3 d4" --bin nhot-eval
cp "${CARGO_TARGET_DIR}/release/nhot-eval" "${WORK_DIR}/bins/nhot-eval-nhot-native"

mkdir -p "${REPO_DIR}/results/raw/E4_native" "${REPO_DIR}/results/raw/E5_native" "${REPO_DIR}/results/raw/E2_native"

"${WORK_DIR}/bins/nhot-eval-mhot-native" run-e4 \
  --ckpt-root "${WORK_DIR}/checkpoints" \
  --attack-bin "${WORK_DIR}/checkpoints/attack_7741_k32_10m.bin" \
  --work-dir "${WORK_DIR}/tmp/e4_native_run" \
  --out-dir "${REPO_DIR}/results/raw/E4_native" \
  --rounds 10 \
  --units 20 \
  --cache-mb 2048

"${WORK_DIR}/bins/nhot-eval-mhot-native" run-mpt-trace \
  --ckpt-dir "${WORK_DIR}/checkpoints/mpt_trace" \
  --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" \
  --work-dir "${WORK_DIR}/tmp/mpt_tr_native" \
  --out-jsonl "${REPO_DIR}/results/raw/E4_native/e4_rounds_summary.jsonl" \
  --rounds 10 --units 20 --cache-mb 2048 --append

"${WORK_DIR}/bins/nhot-eval-mhot-native" run-hot-only \
  --scheme-name mhot \
  --ckpt-root "${WORK_DIR}/checkpoints" \
  --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" \
  --work-dir "${WORK_DIR}/tmp/mhot_tr_native" \
  --out-dir "${REPO_DIR}/results/raw/E4_native/mhot_tr" \
  --workloads trace --rounds 10 --units 20 --cache-mb 2048

cat "${REPO_DIR}/results/raw/E4_native/mhot_tr/mhot_rounds.jsonl" >> "${REPO_DIR}/results/raw/E4_native/e4_rounds_summary.jsonl"

"${WORK_DIR}/bins/nhot-eval-nhot-native" run-hot-only \
  --scheme-name nhot \
  --ckpt-root "${WORK_DIR}/checkpoints" \
  --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" \
  --attack-bin "${WORK_DIR}/checkpoints/attack_7741_k32_10m.bin" \
  --work-dir "${WORK_DIR}/tmp/nhot_native" \
  --out-dir "${REPO_DIR}/results/raw/E5_native" \
  --workloads trace,uniform,attack --rounds 10 --units 20 --cache-mb 2048

"${WORK_DIR}/bins/nhot-eval-mhot-native" e2-profile \
  --ckpt-dir "${WORK_DIR}/checkpoints/hot_k32_10m" \
  --work-dir "${WORK_DIR}/tmp/e2_native" \
  --out-json "${REPO_DIR}/results/raw/E2_native/e2_profile_10m.json" \
  --pb-dir "${REPO_DIR}/results/raw/E2_native" --warmup 10 --commits 50 --repeats 3 --cache-mb 2048

python3 "${REPO_DIR}/tools/analysis/emit_e4_jsonl.py" \
  --rounds-jsonl "${REPO_DIR}/results/raw/E4_native/e4_rounds_summary.jsonl" \
  --setup-json "${REPO_DIR}/results/raw/E4/setup_and_dirty.json" \
  --e1-json "${REPO_DIR}/results/raw/E1/e1_hot_k32_10m.json" \
  --native-compare-e4 "${REPO_DIR}/results/E4/E4.jsonl" \
  --output "${REPO_DIR}/results/E4/E4_native.jsonl" \
  --machine "ryzen7-h260-native"

python3 - <<'PY' "${REPO_DIR}/results/E4/E4.jsonl" "${REPO_DIR}/results/E4/E4_native.jsonl" "${REPO_DIR}/results/E5/E5.jsonl" "${REPO_DIR}/results/raw/E5_native/nhot_rounds.jsonl"
import json, statistics, sys
from collections import defaultdict

def load_meds(path):
    d = defaultdict(list)
    for l in open(path, encoding="utf-8"):
        if not l.strip(): continue
        r = json.loads(l)
        d[r["key"]].append(float(r["value"]))
    return {k: statistics.median(v) for k, v in d.items() if v}

w4 = load_meds(sys.argv[1])
n4 = load_meds(sys.argv[2])
w5 = load_meds(sys.argv[3])
n5_raw = defaultdict(list)
for l in open(sys.argv[4], encoding="utf-8"):
    if not l.strip(): continue
    r = json.loads(l)
    wk = {"uniform": "NUni", "attack": "NAdv", "trace": "NTrace"}[r["workload"]]
    n5_raw[f"b{wk}"].append(r["bytes_per_write"])
    n5_raw[f"h{wk}"].append(r["perms_per_write"])
    n5_raw[f"c{wk}"].append(r["commit_ms"])
n5 = {k: statistics.median(v) for k, v in n5_raw.items()}

devs = []
for k in sorted(set(w4) & set(n4)):
    if w4[k] > 0 and k.startswith(("b", "h", "c")):
        d = abs(n4[k] - w4[k]) / w4[k]
        devs.append((d, k, w4[k], n4[k]))
for k in sorted(set(w5) & set(n5)):
    if w5[k] > 0:
        d = abs(n5[k] - w5[k]) / w5[k]
        devs.append((d, k, w5[k], n5[k]))
devs.sort(reverse=True)
print("Top deviations (native vs WSL2):")
for d, k, wv, nv in devs[:12]:
    print(f"  {k:12s}: wsl2={wv:.3f}, native={nv:.3f}, dev={d*100:.2f}%")
print(f"nativeDev = {devs[0][0]:.6f}" if devs else "nativeDev = None")
PY
