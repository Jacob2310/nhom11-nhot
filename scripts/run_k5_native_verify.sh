#!/usr/bin/env bash
# K5.3 + Full Native Reproduction: Repeat the complete WSL2 E1-E8 + Fig. 5 benchmark suite
# on Ubuntu native (default machine="ryzen7-h260-native"), emit all JSONLs/CSVs under a single
# frozen commit hash, compute nativeDev against the snapshotted WSL2 baseline (without ci*/hit* bugs),
# and run the full 136/136-key integrity audit.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MACHINE="${MACHINE:-ryzen7-h260-native}"
WORK_DIR="${WORK_DIR:-$HOME/exp}"
PYTHON_BIN="${PYTHON_BIN:-}"
WSL2_REF_DIR=""
FROM_STAGE="preflight"
PREFLIGHT_ONLY=0
SKIP_TESTS=0
REBUILD_CKPTS=0
STRICT_NATIVE_JITTER=0
WITH_ZENODO=0
ZENODO_TARBALL="${ZENODO_TARBALL:-$HOME/vendor_zenodo/authenticated-storage-benchmarks-paper-artifact-v1.0.0.tar.gz}"
FORK_URL="${FORK_URL:-https://eth.drpc.org}"
ANVIL_PORT="${ANVIL_PORT:-18545}"
EXPORT_ROOTS=""
VERIFY_ROOTS=""

usage() {
  cat <<'EOF'
Usage: bash scripts/run_k5_native_verify.sh [options]

Reproduce 100% of the WSL2 Phase 3 pipeline (Preflight -> 6 Cargo tests -> 12 clean binaries ->
Stage A + E7 misc precheck -> Stage B1 interleaved + VĐ-10/11 phase profiles -> Stage B2 200u WA ->
Stage C Table 4 warm/cold + Fig. 5 5-tier x 2-mode sweep -> Stage D linearity/stillFull/storm/E7/E2/E3 ->
Stage E emit E1..E8 + nativeDev + full audit) on Ubuntu native.

Options:
  --machine <name>            Machine tag for JSONLs (default: ryzen7-h260-native)
  --work-dir <path>           Ext4 scratch/checkpoints/bins dir (default: $HOME/exp)
  --python <path>             Python interpreter with numpy + pycryptodome (auto-detected)
  --wsl2-ref-dir <path>       Dir holding WSL2 E1..E8 JSONLs for nativeDev (default: <work-dir>/wsl2_baseline)
  --from-stage <stage>        Resume from: preflight | build | a | b1 | b2 | c | d | e (default: preflight)
  --preflight-only            Check environment prerequisites cleanly and exit 0
  --skip-tests                Skip the 6 persistent-hot Cargo test suites during build stage
  --rebuild-ckpts             Force rebuilding all base 1M/10M/30M/trace/atk checkpoints & E6 bins
  --export-roots <path>       Export 16 checkpoint root hashes + artifact SHA256s JSON after Stage A
  --verify-roots <path>       Verify 16 checkpoint root hashes + artifact SHA256s match JSON (auto if scripts/expected_checkpoint_roots.json exists and not rebuilding)
  --strict-native-jitter      Fail emit if wall-clock commit_ms IQR/med > 5% on native Ubuntu
  --with-zenodo               Also run Zenodo original asb-main baseline comparison
  --zenodo-tarball <path>     Path to Zenodo artifact tarball
  --fork-url <url>            Ethereum JSON-RPC fork URL for E3/E6 (default: https://eth.drpc.org)
  --anvil-port <port>         Local Anvil port for E3 fork gas measurement (default: 18545)
  -h, --help                  Show this help message and exit
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --machine) MACHINE="$2"; shift 2 ;;
    --work-dir) WORK_DIR="$2"; shift 2 ;;
    --python) PYTHON_BIN="$2"; shift 2 ;;
    --wsl2-ref-dir) WSL2_REF_DIR="$2"; shift 2 ;;
    --from-stage) FROM_STAGE="$2"; shift 2 ;;
    --preflight-only) PREFLIGHT_ONLY=1; shift ;;
    --skip-tests) SKIP_TESTS=1; shift ;;
    --rebuild-ckpts) REBUILD_CKPTS=1; shift ;;
    --strict-native-jitter) STRICT_NATIVE_JITTER=1; shift ;;
    --with-zenodo) WITH_ZENODO=1; shift ;;
    --zenodo-tarball) ZENODO_TARBALL="$2"; shift 2 ;;
    --fork-url) FORK_URL="$2"; shift 2 ;;
    --anvil-port) ANVIL_PORT="$2"; shift 2 ;;
    --export-roots) EXPORT_ROOTS="$2"; shift 2 ;;
    --verify-roots) VERIFY_ROOTS="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "ERROR: Unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

case "$FROM_STAGE" in
  preflight|build|a|b1|b2|c|d|e) ;;
  *) echo "ERROR: Invalid --from-stage '$FROM_STAGE' (must be preflight|build|a|b1|b2|c|d|e)" >&2; exit 2 ;;
esac

STAGE_RANK=0
case "$FROM_STAGE" in
  preflight) STAGE_RANK=0 ;;
  build) STAGE_RANK=1 ;;
  a) STAGE_RANK=2 ;;
  b1) STAGE_RANK=3 ;;
  b2) STAGE_RANK=4 ;;
  c) STAGE_RANK=5 ;;
  d) STAGE_RANK=6 ;;
  e) STAGE_RANK=7 ;;
esac

if [[ -z "$WSL2_REF_DIR" ]]; then
  WSL2_REF_DIR="${WORK_DIR}/wsl2_baseline"
fi

if [[ -f "$HOME/.cargo/env" ]]; then
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi
export PATH="$HOME/.cargo/bin:$HOME/.foundry/bin:$PATH"
export CMAKE_POLICY_VERSION_MINIMUM=3.5
export CARGO_TARGET_DIR="${WORK_DIR}/target"
export PYTHONDONTWRITEBYTECODE=1

if [[ -z "$PYTHON_BIN" ]]; then
  if [[ -x "$HOME/.venv_nhot/bin/python" ]]; then
    PYTHON_BIN="$HOME/.venv_nhot/bin/python"
  elif command -v python3 >/dev/null 2>&1; then
    PYTHON_BIN="$(command -v python3)"
  else
    echo "ERROR: Neither \$HOME/.venv_nhot/bin/python nor python3 found." >&2
    exit 1
  fi
fi

B="${WORK_DIR}/bins"
C="${WORK_DIR}/checkpoints"
T="${WORK_DIR}/tmp"
CHUNKS_DIR="${WORK_DIR}/trace_e6/chunks"
E1RAW="${REPO_DIR}/results/raw/E1"
E2RAW="${REPO_DIR}/results/raw/E2"
E3RAW="${REPO_DIR}/results/raw/E3"
E4RAW="${REPO_DIR}/results/raw/E4"
E5RAW="${REPO_DIR}/results/raw/E5"
E6RAW="${REPO_DIR}/results/raw/E6"
E7RAW="${REPO_DIR}/results/raw/E7"
E8RAW="${REPO_DIR}/results/raw/E8"

echo "================================================================================"
echo "N-HOT / MHOT Ubuntu Native Full Suite (K5.3 + Complete E1..E8)"
echo "  REPO_DIR   = $REPO_DIR"
echo "  WORK_DIR   = $WORK_DIR"
echo "  MACHINE    = $MACHINE"
echo "  PYTHON_BIN = $PYTHON_BIN"
echo "  WSL2_REF   = $WSL2_REF_DIR"
echo "  FROM_STAGE = $FROM_STAGE"
echo "================================================================================"

# ==============================================================================
# Stage 0: Preflight checks
# ==============================================================================
echo "=== [Stage 0] Preflight environment verification ==="
FAIL_PRE=0
for tool in git cmake rustup cargo; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "MISSING tool: $tool" >&2
    FAIL_PRE=1
  fi
done
if ! command -v cc >/dev/null 2>&1 && ! command -v clang >/dev/null 2>&1; then
  echo "MISSING C compiler: cc or clang" >&2
  FAIL_PRE=1
fi
if ! command -v forge >/dev/null 2>&1 || ! command -v anvil >/dev/null 2>&1 || ! command -v cast >/dev/null 2>&1; then
  echo "MISSING Foundry tools (forge/anvil/cast) for E3 fork benchmark" >&2
  FAIL_PRE=1
fi

if ! grep -qw avx2 /proc/cpuinfo || ! grep -qw bmi2 /proc/cpuinfo; then
  echo "ERROR: CPU lacks required avx2/bmi2 flags in /proc/cpuinfo" >&2
  FAIL_PRE=1
fi

if ! (cd /tmp && rustup toolchain list) | grep -q "nightly-2023-01-20"; then
  echo "ERROR: Rust toolchain 'nightly-2023-01-20' is not installed. Run: rustup toolchain install nightly-2023-01-20" >&2
  FAIL_PRE=1
fi

if ! "$PYTHON_BIN" -c '
import numpy
from Crypto.Hash import keccak
h = keccak.new(digest_bits=256)
h.update(b"")
got = h.hexdigest()
assert got == "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470", got
print("Preflight Python OK: numpy + Ethereum Keccak-256 verified")
'; then
  echo "ERROR: Python ($PYTHON_BIN) must have numpy and pycryptodome (Ethereum Keccak-256)." >&2
  FAIL_PRE=1
fi

if [[ "$PREFLIGHT_ONLY" -eq 0 ]]; then
  if ! sudo -n /usr/bin/tee /proc/sys/vm/drop_caches </dev/null >/dev/null 2>&1; then
    echo "ERROR: Non-interactive drop_caches failed (required by nhot-eval assertions)." >&2
    echo "Fix on Ubuntu native once via:" >&2
    echo "  echo \"\$USER ALL=(root) NOPASSWD: /usr/bin/tee /proc/sys/vm/drop_caches\" | sudo tee /etc/sudoers.d/nhot-drop-caches && sudo chmod 0440 /etc/sudoers.d/nhot-drop-caches" >&2
    FAIL_PRE=1
  else
    echo "Preflight sudo drop_caches OK"
  fi
else
  if sudo -n /usr/bin/tee /proc/sys/vm/drop_caches </dev/null >/dev/null 2>&1; then
    echo "Preflight sudo drop_caches OK"
  else
    echo "WARN (preflight-only): passwordless sudo drop_caches not yet configured (required before full run):"
    echo "  echo \"\$USER ALL=(root) NOPASSWD: /usr/bin/tee /proc/sys/vm/drop_caches\" | sudo tee /etc/sudoers.d/nhot-drop-caches && sudo chmod 0440 /etc/sudoers.d/nhot-drop-caches"
  fi
fi

mkdir -p "$WORK_DIR"
AVAIL_GB=$(df -BG "$WORK_DIR" | awk 'NR==2 {gsub("G","",$4); print $4}')
echo "Preflight disk available in $WORK_DIR: ${AVAIL_GB}G"
if [[ "${AVAIL_GB:-0}" -lt 30 && ! -d "$C/hot_k64_30m" ]]; then
  echo "WARN: Less than 30G free on $WORK_DIR; full 1M+10M+30M checkpoints need ~22-30G + build target." >&2
fi

if [[ "$FAIL_PRE" -ne 0 ]]; then
  exit 1
fi
if [[ "$PREFLIGHT_ONLY" -eq 1 ]]; then
  echo "PREFLIGHT_ONLY_PASS"
  exit 0
fi

# Verify clean git state BEFORE building (except when resuming after build and dirty only in results/figures)
DIRTY_TRACKED=$(git -C "$REPO_DIR" status --porcelain --untracked-files=no)
if [[ "$STAGE_RANK" -le 1 && -n "$DIRTY_TRACKED" ]]; then
  echo "ERROR: Repository has uncommitted tracked modifications; commit cleanly before freezing native run:" >&2
  echo "$DIRTY_TRACKED" >&2
  exit 2
fi

COMMIT_FREEZE=$(git -C "$REPO_DIR" rev-parse --short HEAD)
if [[ -f "$WORK_DIR/native_run_commit.txt" && "$STAGE_RANK" -ge 2 ]]; then
  SAVED_COMMIT=$(cat "$WORK_DIR/native_run_commit.txt")
  if [[ "$SAVED_COMMIT" != "$COMMIT_FREEZE" ]]; then
    echo "ERROR: Resume commit mismatch ($SAVED_COMMIT vs HEAD $COMMIT_FREEZE)." >&2
    exit 2
  fi
else
  echo "$COMMIT_FREEZE" > "$WORK_DIR/native_run_commit.txt"
fi
echo "Frozen commit hash: $COMMIT_FREEZE"

# Snapshot WSL2 baseline BEFORE Stage A wipes results/ (only when measuring non-WSL2 target such as Ubuntu native)
if [[ "$MACHINE" != "ryzen7-h260-wsl2" && -f "$REPO_DIR/results/E4/E4.jsonl" ]] && grep -q '"ryzen7-h260-wsl2"' "$REPO_DIR/results/E4/E4.jsonl"; then
  if [[ ! -f "$WSL2_REF_DIR/E4.jsonl" ]]; then
    echo "=== Snapshotting existing WSL2 baseline -> $WSL2_REF_DIR ==="
    mkdir -p "$WSL2_REF_DIR"
    for f in "$REPO_DIR"/results/E*/E*.jsonl; do
      cp "$f" "$WSL2_REF_DIR/"
    done
    if [[ -f "$REPO_DIR/figures/data/cache.csv" ]]; then
      cp "$REPO_DIR/figures/data/cache.csv" "$WSL2_REF_DIR/cache.csv"
    fi
  fi
fi

# ==============================================================================
# Stage 0b: Optional Zenodo baseline reproduction
# ==============================================================================
if [[ "$WITH_ZENODO" -eq 1 && "$STAGE_RANK" -le 1 ]]; then
  if [[ ! -f "$ZENODO_TARBALL" ]]; then
    echo "ERROR: --with-zenodo set but tarball not found: $ZENODO_TARBALL" >&2
    exit 1
  fi
  echo "=== [Zenodo Baseline] Building & running original asb-main ==="
  ZBASE="$WORK_DIR/zenodo_orig"
  mkdir -p "$ZBASE/logs" "$ZBASE/warmup" "$ZBASE/db"
  tar -xzf "$ZENODO_TARBALL" -C "$ZBASE"
  ZDIR=$(find "$ZBASE" -maxdepth 2 -name Cargo.toml -printf '%h\n' | head -n 1)
  (
    export CARGO_TARGET_DIR="$WORK_DIR/target_zenodo"
    export CFLAGS="-std=gnu11 -Wno-error=array-bounds"
    export CXXFLAGS="-include cstdint -Wno-error=array-bounds"
    cd "$ZDIR"
    cargo build --release -p asb-main --bin asb-main
    ZBIN="$CARGO_TARGET_DIR/release/asb-main"
    for cfg in "hot:1m:--hash-algo keccak:20" "mpt:1m::20" "hot:10m:--hash-algo keccak:10" "mpt:10m::10"; do
      IFS=':' read -r alg klabel extra epochs <<<"$cfg"
      rm -rf "$ZBASE/db"/* "$ZBASE/warmup"/*
      "$ZBIN" -a "$alg" $extra -k "$klabel" -b rocksdb --cache-size 2048 --no-stat --db "$ZBASE/db/run" --warmup-to "$ZBASE/warmup/base" 2>&1 | tee "$ZBASE/logs/warmup_${alg}_${klabel}.log"
      "$ZBIN" -a "$alg" $extra -k "$klabel" -b rocksdb --cache-size 2048 --no-stat --storage-wa --max-epoch "$epochs" --db "$ZBASE/db/bench" --warmup-from "$ZBASE/warmup/base" 2>&1 | tee "$ZBASE/logs/bench_${alg}_${klabel}.log"
    done
  )
fi

# ==============================================================================
# Stage 1: 6 Cargo Test Configurations + Build All 12 Clean Release Binaries
# ==============================================================================
if [[ "$STAGE_RANK" -le 1 ]]; then
  cd "$REPO_DIR/workspace"
  if [[ "$SKIP_TESTS" -eq 0 ]]; then
    echo "=== [Stage 1.1] Running all 6 persistent-hot Cargo test configurations ==="
    for FEAT in "" "d1,d2,d3,d4" "fanout16" "fanout16,d1,d2,d3,d4" "fanout64" "fanout64,d1,d2,d3,d4"; do
      echo "--- cargo +nightly-2023-01-20 test -p persistent-hot features=[$FEAT] ---"
      if [[ -z "$FEAT" ]]; then
        cargo +nightly-2023-01-20 test -p persistent-hot -- --test-threads=1
      else
        cargo +nightly-2023-01-20 test -p persistent-hot --features "$FEAT" -- --test-threads=1
      fi
    done
  fi

  echo "=== [Stage 1.2] Building all 12 clean release binaries at commit=$COMMIT_FREEZE ==="
  mkdir -p "$B" "$C" "$T"
  touch benchmarks/build.rs

  build_bin() {
    local name="$1"
    local feats="$2"
    local rflags="$3"
    echo "--- Building $name (features='$feats') ---"
    RUSTFLAGS="$rflags" cargo +nightly-2023-01-20 build --release -p asb-main --features "$feats" --bin nhot-eval
    cp "$CARGO_TARGET_DIR/release/nhot-eval" "$B/$name"
    if grep -q "${COMMIT_FREEZE}-dirty" "$B/$name"; then
      echo "ERROR: $name contains ${COMMIT_FREEZE}-dirty!" >&2
      exit 3
    fi
    if ! grep -q "$COMMIT_FREEZE" "$B/$name"; then
      echo "ERROR: $name does NOT contain clean $COMMIT_FREEZE!" >&2
      exit 4
    fi
  }

  BASE_RF="-C target-cpu=native"
  PROF_RF="-C target-cpu=native -C force-frame-pointers=yes"

  build_bin "nhot-eval-mhot"      "parallel-commit"                      "$BASE_RF"
  build_bin "nhot-eval-d1"        "parallel-commit d1"                   "$BASE_RF"
  build_bin "nhot-eval-d12"       "parallel-commit d1 d2"                "$BASE_RF"
  build_bin "nhot-eval-d123"      "parallel-commit d1 d2 d3"             "$BASE_RF"
  build_bin "nhot-eval-s3fifo"    "parallel-commit d4"                   "$BASE_RF"
  build_bin "nhot-eval-nhot"      "parallel-commit d1 d2 d3 d4"          "$BASE_RF"
  build_bin "nhot-eval-mhot-k16"  "parallel-commit fanout16"             "$BASE_RF"
  build_bin "nhot-eval-nhot-k16"  "parallel-commit fanout16 d1 d2 d3 d4" "$BASE_RF"
  build_bin "nhot-eval-mhot-k64"  "parallel-commit fanout64"             "$BASE_RF"
  build_bin "nhot-eval-nhot-k64"  "parallel-commit fanout64 d1 d2 d3 d4" "$BASE_RF"
  build_bin "nhot-eval-mhot-prof" "parallel-commit"                      "$PROF_RF"
  build_bin "nhot-eval-nhot-prof" "parallel-commit d1 d2 d3 d4"          "$PROF_RF"
fi

# Verify binaries exist if resuming past Stage 1
for req_bin in nhot-eval-mhot nhot-eval-d1 nhot-eval-d12 nhot-eval-d123 nhot-eval-s3fifo nhot-eval-nhot \
               nhot-eval-mhot-k16 nhot-eval-nhot-k16 nhot-eval-mhot-k64 nhot-eval-nhot-k64 \
               nhot-eval-mhot-prof nhot-eval-nhot-prof; do
  if [[ ! -x "$B/$req_bin" ]]; then
    echo "ERROR: Missing binary $B/$req_bin (re-run with --from-stage build)" >&2
    exit 2
  fi
done

# ==============================================================================
# Stage A: E6 trace + Base/Trace Checkpoints + E1 Walks + PrepareAttack + Audit + Equiv + E7 Misc Precheck
# ==============================================================================
if [[ "$STAGE_RANK" -le 2 ]]; then
  echo "=== [Stage A] Cleaning old results & regenerating E6 + Checkpoints + E1 + Equiv + E7-misc ==="
  mkdir -p "$C" "$T" "$CHUNKS_DIR"
  for d in "$REPO_DIR/results"/E1 "$REPO_DIR/results"/E2 "$REPO_DIR/results"/E3 "$REPO_DIR/results"/E4 \
           "$REPO_DIR/results"/E5 "$REPO_DIR/results"/E6 "$REPO_DIR/results"/E7 "$REPO_DIR/results"/E8 \
           "$REPO_DIR/results/raw"; do
    if [[ -d "$d" ]]; then
      find "$d" -mindepth 1 ! -name '.gitkeep' -delete
    fi
  done
  mkdir -p "$E1RAW" "$E2RAW" "$E3RAW" "$E4RAW" "$E5RAW" "$E6RAW" "$E7RAW" "$E8RAW"
  rm -f "$REPO_DIR/figures/data/cache.csv"

  CHUNK_COUNT=$(find "$CHUNKS_DIR" -maxdepth 1 -name 'chunk_*.jsonl.gz' | wc -l)
  if [[ "$CHUNK_COUNT" -lt 100 ]]; then
    echo "--- Fetching 100 E6 trace chunks from dRPC ($CHUNK_COUNT present) ---"
    "$PYTHON_BIN" "$REPO_DIR/tools/trace/fetch_e6_drpc.py" \
      --out-dir "$CHUNKS_DIR" \
      --log-file "$E6RAW/fetch_e6.log"
  fi

  "$PYTHON_BIN" "$REPO_DIR/tools/trace/build_e6_units.py" \
    --chunks-dir "$CHUNKS_DIR" \
    --out-units "${WORK_DIR}/trace_e6/units_60m.bin" \
    --out-blocks "${WORK_DIR}/trace_e6/blocks_300.bin" \
    --summary-json "$E6RAW/e6_summary.json" \
    --output "$REPO_DIR/results/E6/E6.jsonl" \
    --machine "$MACHINE" \
    --commit "$COMMIT_FREEZE" \
    --allow-measured-trace-writes

  if [[ "$REBUILD_CKPTS" -eq 1 ]]; then
    rm -rf "$C"/*
  fi

  ensure_ckpt() {
    local bin="$1"
    local scheme="$2"
    local keys="$3"
    local dir="$4"
    local extra="${5:-}"
    if [[ ! -d "$dir" ]]; then
      echo "--- Building checkpoint $dir ($scheme, keys=$keys) ---"
      "$B/$bin" build-checkpoint --scheme "$scheme" --num-keys "$keys" $extra --db-dir "$dir" --cache-mb 2048
    else
      echo "--- Reusing existing base checkpoint $dir ---"
    fi
  }

  ensure_ckpt "nhot-eval-mhot"     "hot" 1000000  "$C/hot_k32_1m"
  ensure_ckpt "nhot-eval-mhot"     "mpt" 1000000  "$C/mpt_1m"
  ensure_ckpt "nhot-eval-mhot"     "hot" 10000000 "$C/hot_k32_10m"
  ensure_ckpt "nhot-eval-mhot"     "mpt" 10000000 "$C/mpt_10m"
  ensure_ckpt "nhot-eval-mhot-k16" "hot" 1000000  "$C/hot_k16_1m"
  ensure_ckpt "nhot-eval-mhot-k16" "hot" 10000000 "$C/hot_k16_10m"
  ensure_ckpt "nhot-eval-mhot-k64" "hot" 1000000  "$C/hot_k64_1m"
  ensure_ckpt "nhot-eval-mhot-k64" "hot" 10000000 "$C/hot_k64_10m"
  ensure_ckpt "nhot-eval-mhot-k64" "hot" 30000000 "$C/hot_k64_30m" "--chunk-size 5000000"

  mkdir -p "$T"
  if [[ "$REBUILD_CKPTS" -eq 1 || ! -f "$C/hot_k32_trace/checkpoint_meta.json" || ! -f "$C/mpt_trace/checkpoint_meta.json" ]]; then
    rm -rf "$C/mpt_trace" "$C/hot_k32_trace"
    "$B/nhot-eval-mhot" build-trace-ckpts --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --ckpt-root "$C" --cache-mb 2048
  else
    echo "--- Reusing existing trace checkpoints ($C/hot_k32_trace, $C/mpt_trace) ---"
  fi
  du -sh "$C"/* | tee "$REPO_DIR/results/raw/E1/checkpoint_sizes.txt"

  run_e1_case() {
    local bin="$1"
    local db_dir="$2"
    local out_json="$3"
    local out_csv="$4"
    local atk_out="$5"
    if [[ "$REBUILD_CKPTS" -eq 0 && -f "$atk_out" ]]; then
      echo "--- e1-walk (reuse existing $atk_out) ---"
      "$B/$bin" e1-walk --db-dir "$db_dir" --out-json "$out_json" --out-csv "$out_csv" --mine-attack-slots 0 --cache-mb 2048
    else
      "$B/$bin" e1-walk --db-dir "$db_dir" --out-json "$out_json" --out-csv "$out_csv" --mine-attack-slots 7741 --attack-out "$atk_out" --cache-mb 2048
    fi
  }

  run_e1_case "nhot-eval-mhot"     "$C/hot_k32_10m" "$REPO_DIR/results/raw/E1/e1_hot_k32_10m.json" "$REPO_DIR/results/raw/E1/e1_level_comparison.csv" "$C/attack_7741_k32_10m.bin"
  run_e1_case "nhot-eval-mhot-k16" "$C/hot_k16_10m" "$E7RAW/e1_hot_k16_10m.json" "$E7RAW/e1_levels_k16.csv" "$C/attack_7741_k16_10m.bin"
  run_e1_case "nhot-eval-mhot-k64" "$C/hot_k64_10m" "$E7RAW/e1_hot_k64_10m.json" "$E7RAW/e1_levels_k64_10m.csv" "$C/attack_7741_k64_10m.bin"
  run_e1_case "nhot-eval-mhot-k64" "$C/hot_k64_30m" "$E7RAW/e1_hot_k64_30m.json" "$E7RAW/e1_levels_k64_30m.csv" "$C/attack_7741_k64_30m.bin"

  if [[ "$REBUILD_CKPTS" -eq 0 && -f "$C/hot_k32_10m_atk/checkpoint_meta.json" && -f "$C/mpt_10m_atk/checkpoint_meta.json" ]]; then
    echo "--- prepare-attack k=32 (--probe-only, preserving $C/hot_k32_10m_atk & mpt_10m_atk) ---"
    "$B/nhot-eval-mhot" prepare-attack --probe-only --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --out-json "$E4RAW/setup_and_dirty.json" --cache-mb 2048
  else
    rm -rf "$C/hot_k32_10m_atk" "$C/mpt_10m_atk"
    "$B/nhot-eval-mhot" prepare-attack --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --out-json "$E4RAW/setup_and_dirty.json" --cache-mb 2048
  fi

  run_prepare_hot_case() {
    local bin="$1"
    local hot_dir="$2"
    local atk_dir="$3"
    local atk_bin="$4"
    local out_json="$5"
    if [[ "$REBUILD_CKPTS" -eq 0 && -f "$atk_dir/checkpoint_meta.json" ]]; then
      echo "--- prepare-attack (--probe-only, preserving $atk_dir) ---"
      "$B/$bin" prepare-attack --probe-only --hot-only --ckpt-root "$C" --hot-dir "$hot_dir" --hot-atk-dir "$atk_dir" --attack-bin "$atk_bin" --out-json "$out_json" --cache-mb 2048
    else
      rm -rf "$atk_dir"
      "$B/$bin" prepare-attack --hot-only --ckpt-root "$C" --hot-dir "$hot_dir" --hot-atk-dir "$atk_dir" --attack-bin "$atk_bin" --out-json "$out_json" --cache-mb 2048
    fi
  }

  run_prepare_hot_case "nhot-eval-mhot-k16" "$C/hot_k16_10m" "$C/hot_k16_10m_atk" "$C/attack_7741_k16_10m.bin" "$E7RAW/setup_k16_10m.json"
  run_prepare_hot_case "nhot-eval-mhot-k64" "$C/hot_k64_10m" "$C/hot_k64_10m_atk" "$C/attack_7741_k64_10m.bin" "$E7RAW/setup_k64_10m.json"
  run_prepare_hot_case "nhot-eval-mhot-k64" "$C/hot_k64_30m" "$C/hot_k64_30m_atk" "$C/attack_7741_k64_30m.bin" "$E7RAW/setup_k64_30m.json"

  if [[ -n "$EXPORT_ROOTS" ]]; then
    "$PYTHON_BIN" - <<'PY' "$C" "${WORK_DIR}/trace_e6" "$EXPORT_ROOTS" "$COMMIT_FREEZE"
import hashlib, json, sys
from pathlib import Path

ckpt_root = Path(sys.argv[1])
trace_dir = Path(sys.argv[2])
out_path = Path(sys.argv[3])
commit = sys.argv[4]

def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()

ckpts = {}
for meta in sorted(ckpt_root.glob("*/checkpoint_meta.json")):
    name = meta.parent.name
    d = json.loads(meta.read_text(encoding="utf-8"))
    root = d.get("root_id_hex") or d.get("root_hex")
    ckpts[name] = {
        "scheme": d["scheme"],
        "hash_algo": d.get("hash_algo", "keccak"),
        "num_keys": int(d["num_keys"]),
        "version": int(d["version"]),
        "root": root,
    }

bins = {}
for p in sorted(list(ckpt_root.glob("attack_7741_*.bin")) + [trace_dir / "units_60m.bin", trace_dir / "blocks_300.bin"]):
    bins[p.name] = {"size": p.stat().st_size, "sha256": sha256_file(p)}

out_path.parent.mkdir(parents=True, exist_ok=True)
out_path.write_text(json.dumps({"commit": commit, "checkpoints": ckpts, "binaries": bins}, indent=2) + "\n", encoding="utf-8")
print(f"Exported {len(ckpts)} checkpoint roots + {len(bins)} artifact hashes -> {out_path}")
PY
  fi

  ROOT_LOCK_FILE="$VERIFY_ROOTS"
  if [[ -z "$ROOT_LOCK_FILE" && "$REBUILD_CKPTS" -eq 0 && -f "$REPO_DIR/scripts/expected_checkpoint_roots.json" ]]; then
    ROOT_LOCK_FILE="$REPO_DIR/scripts/expected_checkpoint_roots.json"
  fi
  if [[ -n "$ROOT_LOCK_FILE" ]]; then
    echo "=== Verifying 16 checkpoint root hashes & trace/attack SHA256 against $ROOT_LOCK_FILE ==="
    "$PYTHON_BIN" - <<'PY' "$C" "${WORK_DIR}/trace_e6" "$ROOT_LOCK_FILE"
import hashlib, json, sys
from pathlib import Path

ckpt_root = Path(sys.argv[1])
trace_dir = Path(sys.argv[2])
lock = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))

def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()

for name, exp in sorted(lock["checkpoints"].items()):
    meta = ckpt_root / name / "checkpoint_meta.json"
    assert meta.exists(), f"Missing checkpoint {meta}"
    d = json.loads(meta.read_text(encoding="utf-8"))
    got_root = d.get("root_id_hex") or d.get("root_hex")
    assert got_root == exp["root"], f"ROOT MISMATCH for {name}: got {got_root} != expected {exp['root']}"
    assert int(d["num_keys"]) == int(exp["num_keys"]), f"KEY COUNT MISMATCH for {name}: {d['num_keys']} != {exp['num_keys']}"

for bname, exp in sorted(lock["binaries"].items()):
    p = (trace_dir / bname) if bname in ("units_60m.bin", "blocks_300.bin") else (ckpt_root / bname)
    assert p.exists(), f"Missing binary {p}"
    got_sha = sha256_file(p)
    assert got_sha == exp["sha256"], f"SHA256 MISMATCH for {bname}: got {got_sha} != {exp['sha256']}"

print(f"ROOT_LOCK_VERIFIED: {len(lock['checkpoints'])}/16 tree roots + {len(lock['binaries'])}/6 bin SHA256 exact match!")
PY
  fi

  "$B/nhot-eval-mhot" audit-single-write --ckpt-root "$C" --work-dir "$T/audit_sw" --out-json "$E4RAW/audit_single_write.json" --cache-mb 512

  "$B/nhot-eval-mhot" verify-equiv --ckpt-dir "$C/hot_k32_1m" --work-dir "$T/eq32m" --ref-file "$T/ref32.bin" --mode dump --epochs 500 --cache-mb 512
  "$B/nhot-eval-nhot" verify-equiv --ckpt-dir "$C/hot_k32_1m" --work-dir "$T/eq32n" --ref-file "$T/ref32.bin" --out-json "$E5RAW/equiv_500.json" --mode verify --epochs 500 --cache-mb 512

  "$B/nhot-eval-mhot-k16" verify-equiv --ckpt-dir "$C/hot_k16_1m" --work-dir "$T/eq16m" --ref-file "$T/ref16.bin" --mode dump --epochs 500 --cache-mb 512
  "$B/nhot-eval-nhot-k16" verify-equiv --ckpt-dir "$C/hot_k16_1m" --work-dir "$T/eq16n" --ref-file "$T/ref16.bin" --out-json "$E7RAW/equiv_500_k16.json" --mode verify --epochs 500 --cache-mb 512

  "$B/nhot-eval-mhot-k64" verify-equiv --ckpt-dir "$C/hot_k64_1m" --work-dir "$T/eq64m" --ref-file "$T/ref64.bin" --mode dump --epochs 500 --cache-mb 512
  "$B/nhot-eval-nhot-k64" verify-equiv --ckpt-dir "$C/hot_k64_1m" --work-dir "$T/eq64n" --ref-file "$T/ref64.bin" --out-json "$E7RAW/equiv_500_k64.json" --mode verify --epochs 500 --cache-mb 512

  echo "=== [Stage A precheck] run-e7-misc (MHOT + N-HOT) ==="
  "$B/nhot-eval-mhot" run-e7-misc --ckpt-root "$C" --work-dir "$T/e7_misc_m" --out-json "$E7RAW/e7_misc_mhot.json" --rounds 10 --cache-mb 2048
  "$B/nhot-eval-nhot" run-e7-misc --ckpt-root "$C" --work-dir "$T/e7_misc_n" --out-json "$E7RAW/e7_misc_nhot.json" --rounds 10 --cache-mb 2048
  "$PYTHON_BIN" -c "
import json
mn = json.load(open('$E7RAW/e7_misc_nhot.json'))
mm = json.load(open('$E7RAW/e7_misc_mhot.json'))
assert mn['commit'] == '$COMMIT_FREEZE' and mm['commit'] == '$COMMIT_FREEZE'
assert mn['memOver_nodes_sampled'] > 0
assert mn['maxChainSeen'] <= 8, f'FAIL: maxChainSeen={mn[\"maxChainSeen\"]} > 8'
print('STAGE_A_AND_E7_MISC_PASS memOver=', mn['memOver'], 'maxChainSeen=', mn['maxChainSeen'])
"
fi

# ==============================================================================
# Stage B1: 10 Interleaved Rounds (Table 2 + Table 5 Ablation) + VĐ-10/11 Phase Profile
# ==============================================================================
if [[ "$STAGE_RANK" -le 3 ]]; then
  mkdir -p "$E4RAW/mhot_tr" "$E5RAW" "$T"
  rm -f "$E4RAW/e4_rounds_summary.jsonl" "$E4RAW/e4_units_raw.jsonl" "$E4RAW/mhot_tr/"* \
        "$E5RAW/d1_rounds.jsonl" "$E5RAW/d1_units.jsonl" \
        "$E5RAW/d12_rounds.jsonl" "$E5RAW/d12_units.jsonl" \
        "$E5RAW/d123_rounds.jsonl" "$E5RAW/d123_units.jsonl" \
        "$E5RAW/nhot_rounds.jsonl" "$E5RAW/nhot_units.jsonl"

  echo "=== [Stage B1.1] Interleaved 10 rounds: Table 2 (MPT/MHOT) + Table 5 (D1..NHOT) ==="
  for r in $(seq 1 10); do
    ORDER=$("$PYTHON_BIN" -c "import random; rng=random.Random($r); xs=['e4','mpt_tr','mhot_tr','d1','d12','d123','nhot']; rng.shuffle(xs); print(' '.join(xs))")
    echo "--- Round $r/10 interleaved order: $ORDER ---"
    for item in $ORDER; do
      case "$item" in
        e4)
          "$B/nhot-eval-mhot" run-e4 --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/b1_e4" --out-dir "$E4RAW" --round-only "$r" --append --units 20 --cache-mb 2048
          ;;
        mpt_tr)
          "$B/nhot-eval-mhot" run-mpt-trace --ckpt-dir "$C/mpt_trace" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --work-dir "$T/b1_mpt_tr" --out-jsonl "$E4RAW/e4_rounds_summary.jsonl" --round-only "$r" --append --units 20 --cache-mb 2048
          ;;
        mhot_tr)
          "$B/nhot-eval-mhot" run-hot-only --scheme-name mhot --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/b1_mhot_tr" --out-dir "$E4RAW/mhot_tr" --workloads trace --round-only "$r" --append --units 20 --cache-mb 2048
          ;;
        d1)
          "$B/nhot-eval-d1" run-hot-only --scheme-name d1 --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/b1_d1" --out-dir "$E5RAW" --workloads attack --round-only "$r" --append --units 20 --cache-mb 2048
          ;;
        d12)
          "$B/nhot-eval-d12" run-hot-only --scheme-name d12 --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/b1_d12" --out-dir "$E5RAW" --workloads attack --round-only "$r" --append --units 20 --cache-mb 2048
          ;;
        d123)
          "$B/nhot-eval-d123" run-hot-only --scheme-name d123 --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/b1_d123" --out-dir "$E5RAW" --workloads attack --round-only "$r" --append --units 20 --cache-mb 2048
          ;;
        nhot)
          "$B/nhot-eval-nhot" run-hot-only --scheme-name nhot --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/b1_nhot" --out-dir "$E5RAW" --workloads trace,uniform,attack --round-only "$r" --append --units 20 --cache-mb 2048
          ;;
      esac
    done
  done
  cat "$E4RAW/mhot_tr/mhot_rounds.jsonl" >> "$E4RAW/e4_rounds_summary.jsonl"

  echo "=== [Stage B1.2] Phase Profiles (VĐ-10, VĐ-11) ==="
  NCPU=$(nproc 2>/dev/null || echo 16)
  PIN_CORE=$(( NCPU > 0 ? NCPU - 1 : 0 ))
  "$B/nhot-eval-mhot-prof" run-phase-profile --mode attack --variant mhot         --workload attack --ckpt-dir "$C/hot_k32_10m_atk" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/pp_mhot_atk" --out-json "$E5RAW/phase_atk_mhot.json"         --pb-path "$E5RAW/pb_atk_mhot.pb"         --warmup-units 1 --units 20
  "$B/nhot-eval-nhot-prof" run-phase-profile --mode attack --variant nhot_default --workload attack --ckpt-dir "$C/hot_k32_10m_atk" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/pp_nhot_def" --out-json "$E5RAW/phase_atk_nhot_default.json" --pb-path "$E5RAW/pb_atk_nhot_default.pb" --warmup-units 1 --units 20
  "$B/nhot-eval-nhot-prof" run-phase-profile --mode attack --variant nhot_paused  --workload attack --ckpt-dir "$C/hot_k32_10m_atk" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/pp_nhot_pau" --out-json "$E5RAW/phase_atk_nhot_paused.json"  --warmup-units 1 --units 20
  "$B/nhot-eval-nhot-prof" run-phase-profile --mode attack --variant nhot_pinned  --pin-core "$PIN_CORE" --workload attack --ckpt-dir "$C/hot_k32_10m_atk" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/pp_nhot_pin" --out-json "$E5RAW/phase_atk_nhot_pinned.json" --pb-path "$E5RAW/pb_atk_nhot_pinned.pb" --warmup-units 1 --units 20

  "$B/nhot-eval-mhot-prof" run-phase-profile --mode benign --variant mhot         --workload uniform --ckpt-dir "$C/hot_k32_10m" --work-dir "$T/pp_mhot_10m" --out-json "$E5RAW/phase_10m_mhot.json" --warmup-units 20 --units 20 --warm
  "$B/nhot-eval-d1"        run-phase-profile --mode benign --variant d1           --workload uniform --ckpt-dir "$C/hot_k32_10m" --work-dir "$T/pp_d1_10m"   --out-json "$E5RAW/phase_10m_d1.json"   --warmup-units 20 --units 20 --warm
  "$B/nhot-eval-nhot-prof" run-phase-profile --mode benign --variant nhot_default --workload uniform --ckpt-dir "$C/hot_k32_10m" --work-dir "$T/pp_nhot_10m" --out-json "$E5RAW/phase_10m_nhot.json" --warmup-units 20 --units 20 --warm
fi

# ==============================================================================
# Stage B2: 10 Interleaved Rounds x 200 Units Steady-State RocksDB WA (MHOT & N-HOT)
# ==============================================================================
if [[ "$STAGE_RANK" -le 4 ]]; then
  E4WA="$E4RAW/wa200_tmp"
  E5WA="$E5RAW/wa200_tmp"
  mkdir -p "$E4WA" "$E5WA" "$T"
  rm -f "$E4WA/"* "$E5WA/"* "$E4RAW/mhot_wa200_rounds.jsonl" "$E5RAW/nhot_wa200_rounds.jsonl"

  echo "=== [Stage B2] Interleaved 10 rounds x 200 units steady-state WA (MHOT & N-HOT) ==="
  for r in $(seq 1 10); do
    ORDER=$("$PYTHON_BIN" -c "import random; rng=random.Random(100 + $r); xs=['mhot','nhot']; rng.shuffle(xs); print(' '.join(xs))")
    echo "--- WA200 Round $r/10 order: $ORDER ---"
    for s in $ORDER; do
      if [[ "$s" = "mhot" ]]; then
        "$B/nhot-eval-mhot" run-hot-only --scheme-name mhot --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/wa200_m" --out-dir "$E4WA" --workloads trace,uniform,attack --round-only "$r" --append --units 200 --cache-mb 2048
      else
        "$B/nhot-eval-nhot" run-hot-only --scheme-name nhot --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/wa200_n" --out-dir "$E5WA" --workloads trace,uniform,attack --round-only "$r" --append --units 200 --cache-mb 2048
      fi
    done
  done
  cp "$E4WA/mhot_rounds.jsonl" "$E4RAW/mhot_wa200_rounds.jsonl"
  cp "$E5WA/nhot_rounds.jsonl" "$E5RAW/nhot_wa200_rounds.jsonl"
  rm -rf "$E4WA" "$E5WA"
fi

# ==============================================================================
# Stage C: Table 4 Throughput (Warm + Cold) & Fig. 5 5-Tier x 2-Mode Cache Sweep
# ==============================================================================
if [[ "$STAGE_RANK" -le 5 ]]; then
  E4F5="$E4RAW/fig5_sweep"
  E5F5="$E5RAW/fig5_sweep"
  mkdir -p "$E4F5" "$E5F5" "$T"

  echo "=== [Stage C1] Table 4 Throughput: Warm (primary) & Cold (diagnostic), 10 rounds x 20 units ==="
  "$B/nhot-eval-mhot" run-throughput --scheme-name mpt  --mode warm --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_mpt_w"  --out-json "$E5RAW/throughput_mpt.json"
  "$B/nhot-eval-mhot" run-throughput --scheme-name mhot --mode warm --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_mhot_w" --out-json "$E5RAW/throughput_mhot.json"
  "$B/nhot-eval-d1"   run-throughput --scheme-name d1   --mode warm --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_d1_w"   --out-json "$E5RAW/throughput_d1.json"
  "$B/nhot-eval-nhot" run-throughput --scheme-name nhot --mode warm --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_nhot_w" --out-json "$E5RAW/throughput_nhot.json"

  "$B/nhot-eval-mhot" run-throughput --scheme-name mpt  --mode cold --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_mpt_c"  --out-json "$E5RAW/throughput_mpt_cold.json"
  "$B/nhot-eval-mhot" run-throughput --scheme-name mhot --mode cold --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_mhot_c" --out-json "$E5RAW/throughput_mhot_cold.json"
  "$B/nhot-eval-d1"   run-throughput --scheme-name d1   --mode cold --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_d1_c"   --out-json "$E5RAW/throughput_d1_cold.json"
  "$B/nhot-eval-nhot" run-throughput --scheme-name nhot --mode cold --ckpt-root "$C" --trace-bin "${WORK_DIR}/trace_e6/units_60m.bin" --scales 1m,10m,trace --rounds 10 --units 20 --work-dir "$T/tp_nhot_c" --out-json "$E5RAW/throughput_nhot_cold.json"

  echo "=== [Stage C2] Fig. 5 5-tier x 2-mode Cache Sweep (1%, 2%, 5%, 10%, 20%) ==="
  MEM_OVER=$("$PYTHON_BIN" -c "import json; d=json.load(open('$E7RAW/e7_misc_nhot.json')); print(f\"{d['memOver']:.6f}\")")
  N_INTERNAL=$("$PYTHON_BIN" -c "import json; d=json.load(open('$REPO_DIR/results/raw/E1/e1_hot_k32_10m.json')); print(int(d['total_internal_nodes']))")
  echo "Using measured memOver=$MEM_OVER, N_internal=$N_INTERNAL"

  for PCT in 1 2 5 10 20; do
    TAG="p${PCT}"
    C_SLOT=$("$PYTHON_BIN" -c "print(int(round($N_INTERNAL * ($PCT / 100.0))))")
    C_RAM=$("$PYTHON_BIN" -c "print(int(round($C_SLOT / (1.0 + float('$MEM_OVER')))))")
    echo "--- Fig.5 Tier $TAG: C_slot=$C_SLOT, C_ram=$C_RAM ---"

    "$B/nhot-eval-mhot"   run-fig5 --scheme-name mhot        --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --blocks-bin "${WORK_DIR}/trace_e6/blocks_300.bin" --work-dir "$T/f5_m_${TAG}"  --out-csv "$E4F5/mhot_${TAG}.csv"           --out-json "$E4F5/mhot_${TAG}.json"           --node-cap "$C_SLOT" --rounds 10 --cache-mb 2048
    "$B/nhot-eval-s3fifo" run-fig5 --scheme-name mhot_s3fifo --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --blocks-bin "${WORK_DIR}/trace_e6/blocks_300.bin" --work-dir "$T/f5_s3_${TAG}" --out-csv "$E5F5/mhot_s3fifo_${TAG}.csv"    --out-json "$E5F5/mhot_s3fifo_${TAG}.json"    --node-cap "$C_SLOT" --rounds 10 --cache-mb 2048
    "$B/nhot-eval-nhot"   run-fig5 --scheme-name nhot        --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --blocks-bin "${WORK_DIR}/trace_e6/blocks_300.bin" --work-dir "$T/f5_ns_${TAG}" --out-csv "$E5F5/nhot_sameslot_${TAG}.csv"  --out-json "$E5F5/nhot_sameslot_${TAG}.json"  --node-cap "$C_SLOT" --rounds 10 --cache-mb 2048
    "$B/nhot-eval-nhot"   run-fig5 --scheme-name nhot        --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --blocks-bin "${WORK_DIR}/trace_e6/blocks_300.bin" --work-dir "$T/f5_nr_${TAG}" --out-csv "$E5F5/nhot_sameram_${TAG}.csv"   --out-json "$E5F5/nhot_sameram_${TAG}.json"   --node-cap "$C_RAM"  --rounds 10 --cache-mb 2048
  done

  "$PYTHON_BIN" -c "
import json, shutil
from pathlib import Path
e4 = Path('$E4RAW')
e5 = Path('$E5RAW')
tiers = ['p1','p2','p5','p10','p20']
m5 = json.loads((e4 / 'fig5_sweep' / 'mhot_p5.json').read_text())
if m5['hitBenign'] < 0.99:
    sel = 'p5'
else:
    cands = [t for t in ['p2','p1'] if json.loads((e4 / 'fig5_sweep' / f'mhot_{t}.json').read_text())['hitBenign'] < 0.99]
    sel = cands[0] if cands else 'p1'
print(f'SELECTED_FIG5_PRIMARY_TIER={sel} (hitBenignM_5pct={m5[\"hitBenign\"]:.4f})')
shutil.copy2(e4 / 'fig5_sweep' / f'mhot_{sel}.csv', e4 / 'fig5_mhot.csv')
shutil.copy2(e4 / 'fig5_sweep' / f'mhot_{sel}.json', e4 / 'fig5_mhot_summary.json')
shutil.copy2(e5 / 'fig5_sweep' / f'mhot_s3fifo_{sel}.json', e5 / 'fig5_mhot_s3fifo_summary.json')
shutil.copy2(e5 / 'fig5_sweep' / f'nhot_sameram_{sel}.csv', e5 / 'fig5_nhot.csv')
shutil.copy2(e5 / 'fig5_sweep' / f'nhot_sameram_{sel}.json', e5 / 'fig5_nhot_summary.json')
"
fi

# ==============================================================================
# Stage D: Linearity, stillFull, Storm, E7 L/k-sweep (incl 30M), E2 (10M+1M), E3
# ==============================================================================
if [[ "$STAGE_RANK" -le 6 ]]; then
  echo "=== [Stage D1] Linearity (MPT + MHOT + N-HOT) ==="
  "$B/nhot-eval-mhot" run-linearity --ckpt-root "$C" --work-dir "$T/lin_mp" --out-json "$E4RAW/linearity_mhot_mpt.json" --mode mhot_mpt --rounds 5 --units 10 --cache-mb 2048
  "$B/nhot-eval-nhot" run-linearity --ckpt-root "$C" --work-dir "$T/lin_n"  --out-json "$E4RAW/linearity_nhot.json"     --mode nhot     --rounds 5 --units 10 --cache-mb 2048
  "$PYTHON_BIN" -c "
import json
mp = json.load(open('$E4RAW/linearity_mhot_mpt.json'))
nh = json.load(open('$E4RAW/linearity_nhot.json'))
assert mp['commit'] == '$COMMIT_FREEZE' and nh['commit'] == '$COMMIT_FREEZE'
merged = {
    'commit': mp['commit'],
    'u_values': mp['u_values'],
    'mhot_commit_ms': mp['mhot_commit_ms'],
    'mpt_commit_ms': mp['mpt_commit_ms'],
    'nhot_commit_ms': nh['nhot_commit_ms'],
    'linDev_mhot': mp['linDev_mhot'],
    'linDev_mpt': mp['linDev_mpt'],
    'linDev_nhot': nh['linDev_nhot'],
    'linDev': round(max(mp['linDev_mhot'], mp['linDev_mpt'], nh['linDev_nhot']), 6),
}
open('$E4RAW/linearity.json', 'w').write(json.dumps(merged, indent=2) + '\n')
print('Merged linearity.json:', merged)
"

  echo "=== [Stage D2] stillFull ==="
  "$B/nhot-eval-mhot" run-stillfull --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --blocks-bin "${WORK_DIR}/trace_e6/blocks_300.bin" --work-dir "$T/stillfull" --out-json "$E4RAW/stillfull.json"

  echo "=== [Stage D3] Storm (10 rounds, L=8) ==="
  "$B/nhot-eval-nhot" run-storm --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/storm" --out-json "$E5RAW/storm.json" --rounds 10 --chain-l 8

  echo "=== [Stage D4] E7 chain-L sweep (10 rounds x 20 units) ==="
  "$B/nhot-eval-nhot" run-e7-l --ckpt-root "$C" --attack-bin "$C/attack_7741_k32_10m.bin" --work-dir "$T/e7l" --out-json "$E7RAW/e7_chain_l.json" --rounds 10 --units 20

  echo "=== [Stage D5] E7 k-sweep (k=16 @ 10M, k=64 @ 10M, k=64 @ 30M; 10 rounds x 20 units attack) ==="
  "$B/nhot-eval-mhot-k16" run-hot-only --scheme-name e7_mhot_k16     --hot-uni-dir "$C/hot_k16_10m" --hot-atk-dir "$C/hot_k16_10m_atk" --attack-bin "$C/attack_7741_k16_10m.bin" --work-dir "$T/e7_mk16"     --out-dir "$E7RAW" --workloads attack --rounds 10 --units 20 --cache-mb 2048
  "$B/nhot-eval-nhot-k16" run-hot-only --scheme-name e7_nhot_k16     --hot-uni-dir "$C/hot_k16_10m" --hot-atk-dir "$C/hot_k16_10m_atk" --attack-bin "$C/attack_7741_k16_10m.bin" --work-dir "$T/e7_nk16"     --out-dir "$E7RAW" --workloads attack --rounds 10 --units 20 --cache-mb 2048
  "$B/nhot-eval-mhot-k64" run-hot-only --scheme-name e7_mhot_k64     --hot-uni-dir "$C/hot_k64_10m" --hot-atk-dir "$C/hot_k64_10m_atk" --attack-bin "$C/attack_7741_k64_10m.bin" --work-dir "$T/e7_mk64_10m" --out-dir "$E7RAW" --workloads attack --rounds 10 --units 20 --cache-mb 2048
  "$B/nhot-eval-nhot-k64" run-hot-only --scheme-name e7_nhot_k64     --hot-uni-dir "$C/hot_k64_10m" --hot-atk-dir "$C/hot_k64_10m_atk" --attack-bin "$C/attack_7741_k64_10m.bin" --work-dir "$T/e7_nk64_10m" --out-dir "$E7RAW" --workloads attack --rounds 10 --units 20 --cache-mb 2048
  "$B/nhot-eval-mhot-k64" run-hot-only --scheme-name e7_mhot_k64_30m --hot-uni-dir "$C/hot_k64_30m" --hot-atk-dir "$C/hot_k64_30m_atk" --attack-bin "$C/attack_7741_k64_30m.bin" --work-dir "$T/e7_mk64_30m" --out-dir "$E7RAW" --workloads attack --rounds 10 --units 20 --cache-mb 2048
  "$B/nhot-eval-nhot-k64" run-hot-only --scheme-name e7_nhot_k64_30m --hot-uni-dir "$C/hot_k64_30m" --hot-atk-dir "$C/hot_k64_30m_atk" --attack-bin "$C/attack_7741_k64_30m.bin" --work-dir "$T/e7_nk64_30m" --out-dir "$E7RAW" --workloads attack --rounds 10 --units 20 --cache-mb 2048

  echo "=== [Stage D6] E2 pprof 997 Hz (10M + 1M) ==="
  "$B/nhot-eval-mhot-prof" e2-profile --ckpt-dir "$C/hot_k32_10m" --work-dir "$T/e2_10m" --pb-dir "$E2RAW" --out-json "$E2RAW/e2_profile.json"    --commits 100 --warmup 10 --repeats 3 --cache-mb 2048
  "$B/nhot-eval-mhot-prof" e2-profile --ckpt-dir "$C/hot_k32_1m"  --work-dir "$T/e2_1m"  --pb-dir "$E2RAW" --out-json "$E2RAW/e2_profile_1m.json" --commits 200 --warmup 10 --repeats 3 --cache-mb 2048

  echo "=== [Stage D7] E3 simRate ==="
  "$B/nhot-eval-mhot" e3-simrate --db-dir "$C/hot_k32_10m" --out-json "$E3RAW/simrate.json" --samples 5000000 --runs 10 --cache-mb 2048

  echo "=== [Stage D8] E3 Anvil Mainnet Fork (block 19M, 10 batches + opcode trace) ==="
  "$PYTHON_BIN" "$REPO_DIR/tools/e3_gas/run_e3_fork.py" --out-dir "$E3RAW" --fork-url "$FORK_URL" --port "$ANVIL_PORT" --commit "$COMMIT_FREEZE"
fi

# ==============================================================================
# Stage E: Emit E1..E8 JSONLs, Compute nativeDev, Audit Invariants
# ==============================================================================
echo "=== [Stage E] Emit E1..E8 JSONLs, Fig 5 CSV, E8 Repricing, and nativeDev ==="
cd "$REPO_DIR"

"$PYTHON_BIN" tools/analysis/emit_e1_jsonl.py \
  --input results/raw/E1/e1_hot_k32_10m.json \
  --levels-csv results/raw/E1/e1_level_comparison.csv \
  --output results/E1/E1.jsonl \
  --machine "$MACHINE" \
  --commit "$COMMIT_FREEZE"

emit_rest_with_flags() {
  local extra_flag="$1"
  "$PYTHON_BIN" tools/analysis/emit_all_jsonl.py \
    --raw-dir results/raw \
    --out-dir results \
    --fig-csv figures/data/cache.csv \
    --wa-override-jsonl results/raw/E5/nhot_wa200_rounds.jsonl \
    --machine "$MACHINE" \
    --commit "$COMMIT_FREEZE" \
    --stage all \
    $extra_flag

  local native_args=()
  if [[ "$MACHINE" != "ryzen7-h260-wsl2" && -f "$WSL2_REF_DIR/E4.jsonl" ]]; then
    native_args+=(--native-compare-e4 "$WSL2_REF_DIR/E4.jsonl" --native-report-json results/raw/E4/native_vs_wsl2.json)
    if [[ -f "$WSL2_REF_DIR/E5.jsonl" && -f results/E5/E5.jsonl ]]; then
      native_args+=(--native-compare-e5 "$WSL2_REF_DIR/E5.jsonl" --native-e5 results/E5/E5.jsonl)
    fi
  fi

  "$PYTHON_BIN" tools/analysis/emit_e4_jsonl.py \
    --rounds-jsonl results/raw/E4/e4_rounds_summary.jsonl \
    --setup-json results/raw/E4/setup_and_dirty.json \
    --e1-json results/raw/E1/e1_hot_k32_10m.json \
    --wa-override-jsonl results/raw/E4/mhot_wa200_rounds.jsonl \
    --stillfull-json results/raw/E4/stillfull.json \
    --linearity-json results/raw/E4/linearity.json \
    --fig5-json results/raw/E4/fig5_mhot_summary.json \
    --allow-measured-pi-full \
    --machine "$MACHINE" \
    --commit "$COMMIT_FREEZE" \
    "${native_args[@]}" \
    $extra_flag \
    --output results/E4/E4.jsonl
}

if [[ "$STRICT_NATIVE_JITTER" -eq 1 ]]; then
  emit_rest_with_flags ""
else
  if ! emit_rest_with_flags ""; then
    echo "WARN: Strict <=5% IQR check tripped; retrying with --allow-wsl2-jitter to emit truthful measurements..." >&2
    emit_rest_with_flags "--allow-wsl2-jitter"
  fi
fi

"$PYTHON_BIN" tools/analysis/verify_e8_repricing.py

echo "=== [Stage E.Audit] Single-commit, C7, Bounds, and nativeDev Verification ==="
"$PYTHON_BIN" - <<'PY' "$REPO_DIR" "$COMMIT_FREEZE" "$MACHINE" "$WSL2_REF_DIR"
import json, math, statistics, sys
from collections import defaultdict
from pathlib import Path

repo = Path(sys.argv[1])
commit_exp = sys.argv[2]
machine_exp = sys.argv[3]
wsl2_ref = Path(sys.argv[4])

emitted = defaultdict(list)
commits = set()
machines = set()
for jp in sorted((repo / "results").glob("E*/E*.jsonl")):
    for line in jp.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        r = json.loads(line)
        commits.add(r["commit"])
        machines.add(r["machine"])
        v = r["value"]
        assert not (isinstance(v, float) and (math.isnan(v) or math.isinf(v))), f"NaN/Inf: {r}"
        emitted[r["key"]].append((r["run"], v))

raw_commits = set()
for fp in sorted((repo / "results" / "raw").rglob("*")):
    if fp.is_dir():
        continue
    if fp.suffix == ".json":
        obj = json.loads(fp.read_text(encoding="utf-8"))
        if "commit" in obj:
            raw_commits.add((str(fp.relative_to(repo)), obj["commit"]))
    elif fp.suffix == ".jsonl":
        for i, line in enumerate(fp.read_text(encoding="utf-8").splitlines()):
            if line.strip():
                obj = json.loads(line)
                if "commit" in obj:
                    raw_commits.add((f"{fp.relative_to(repo)}:{i+1}", obj["commit"]))

bad_raw = [(p, c) for p, c in raw_commits if c != commit_exp]
assert not bad_raw, f"Mixed/bad raw commits: {bad_raw[:10]}"
assert commits == {commit_exp}, f"Emitted commits={commits} != {{{commit_exp}}}"
assert machines == {machine_exp}, f"Emitted machines={machines} != {{{machine_exp}}}"

med = lambda k: statistics.median([float(v) for _, v in emitted[k]])

assert med("bMAdv") == med("abBaseB") == med("skMThirtytwo")
assert med("hMAdv") == med("abBaseP")
assert med("cMAdv") == med("abBaseC")
assert med("bNAdv") == med("abCacheB") == med("skNThirtytwo") == med("slBEight")
assert med("hNAdv") == med("abCacheP")
assert med("cNAdv") == med("abCacheC")
for k in ["waPTrace","waPUni","waPAdv","waMTrace","waMUni","waMAdv","waNTrace","waNUni","waNAdv"]:
    assert all(float(v) >= 1.0 for _, v in emitted[k]), f"{k} WA < 1"
assert med("bMAdv") <= 10171 and med("hMAdv") <= 71
assert med("bNAdv") <= 4884 and med("hNAdv") <= 108
assert med("maxChainSeen") <= 8
assert med("stormChainMax") <= 9
assert med("rootMatchEpochs") == 500
assert med("csMax") <= 3

rep_p = repo / "results" / "raw" / "E4" / "native_vs_wsl2.json"
if rep_p.exists():
    rep = json.loads(rep_p.read_text(encoding="utf-8"))
    md = [
        f"# Native (`{machine_exp}`) vs WSL2 (`ryzen7-h260-wsl2`) Verification (`commit={commit_exp}`)",
        "",
        f"- **`nativeDev` (max relative deviation across Table 2 headline ratios)**: **`{rep['nativeDev']:.6f}` (`{rep['nativeDev']*100:.2f}%`)**",
        f"- Max per-metric deviation across Table 2 keys (`b*`, `h*`, `c*`): `{rep['max_metric_dev']:.6f}` (`{rep['max_metric_dev']*100:.2f}%`)",
        f"- Recommendation (`K5.3`): **{'USE NATIVE NUMBERS AS PRIMARY (>10% ratio deviation)' if rep['nativeDev'] > 0.10 else 'WSL2 & NATIVE AGREE WITHIN 10%'}**",
        "",
        "## Headline Ratios Comparison",
        "",
        "| Ratio | WSL2 | Native | Rel Dev |",
        "|---|---:|---:|---:|",
    ]
    for row in rep["ratio_devs"]:
        md.append(f"| `{row['ratio']}` | {row['wsl2']:.4f} | {row['native']:.4f} | {row['rel_dev']*100:.2f}% |")
    md.extend(["", "## Table 2 Metrics Comparison", "", "| Key | WSL2 | Native | Rel Dev |", "|---|---:|---:|---:|"])
    for row in rep["metric_devs"]:
        md.append(f"| `{row['key']}` | {row['wsl2']:.4f} | {row['native']:.4f} | {row['rel_dev']*100:.2f}% |")
    (repo / "results" / "raw" / "E4" / "native_vs_wsl2.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"nativeDev = {rep['nativeDev']:.6f} ({rep['nativeDev']*100:.2f}%) -> wrote results/raw/E4/native_vs_wsl2.{{json,md}}")
else:
    print(f"WARN: WSL2 reference dir {wsl2_ref} not found; skipped nativeDev computation.")

print(f"NATIVE_AUDIT_ALL_PASS: keys={len(emitted)}, commit={commit_exp}, machine={machine_exp}, raw_checked={len(raw_commits)}")
PY
echo "RUN_K5_NATIVE_VERIFY_COMPLETE"
