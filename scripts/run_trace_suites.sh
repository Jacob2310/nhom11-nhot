#!/usr/bin/env bash
set -euo pipefail

BINS=/home/unean/kiet_nhot_work/bins
CKPT=/home/unean/kiet_nhot_work/checkpoints
TRACE=/home/unean/kiet_nhot_work/trace_e6
RAW=/mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw
PY=/home/unean/.venv_nhot/bin/python

mkdir -p "$RAW/E4" "$RAW/E5" "$RAW/E6"

echo "=== 1. Build E6 trace checkpoints (hot_k32_trace, mpt_trace) ==="
"$BINS/nhot-eval-mhot" build-trace-ckpts \
    --ckpt-root "$CKPT" \
    --trace-bin "$TRACE/units_60m.bin" | tee "$RAW/E6/build_trace_ckpts.log"

echo "=== 2. E4 & E5 Trace Workloads (10 rounds x 20 units) ==="
"$BINS/nhot-eval-mhot" run-mpt-trace \
    --ckpt-dir "$CKPT/mpt_trace" \
    --trace-bin "$TRACE/units_60m.bin" \
    --out-jsonl "$RAW/E4/mpt_trace_rounds.jsonl" \
    --rounds 10 --units 20 | tee "$RAW/E4/mpt_trace.log"

"$BINS/nhot-eval-mhot" run-hot-only \
    --scheme-name mhot_trace \
    --ckpt-root "$CKPT" \
    --trace-bin "$TRACE/units_60m.bin" \
    --out-dir "$RAW/E4" \
    --workloads trace --rounds 10 --units 20 | tee "$RAW/E4/mhot_trace.log"

"$BINS/nhot-eval-nhot" run-hot-only \
    --scheme-name nhot_trace \
    --ckpt-root "$CKPT" \
    --trace-bin "$TRACE/units_60m.bin" \
    --out-dir "$RAW/E5" \
    --workloads trace --rounds 10 --units 20 | tee "$RAW/E5/nhot_trace.log"

echo "=== 3. Table 4 Throughput (1M, 10M, Trace x 10 rounds) ==="
"$BINS/nhot-eval-nhot" run-throughput --scheme-name nhot --ckpt-root "$CKPT" --trace-bin "$TRACE/units_60m.bin" --out-json "$RAW/E5/throughput_nhot.json" --rounds 10 --units 20 | tee "$RAW/E5/tp_nhot_full.log"
"$BINS/nhot-eval-d1"   run-throughput --scheme-name d1   --ckpt-root "$CKPT" --trace-bin "$TRACE/units_60m.bin" --out-json "$RAW/E5/throughput_d1.json"   --rounds 10 --units 20 | tee "$RAW/E5/tp_d1_full.log"
"$BINS/nhot-eval-mhot" run-throughput --scheme-name mhot --ckpt-root "$CKPT" --trace-bin "$TRACE/units_60m.bin" --out-json "$RAW/E5/throughput_mhot.json" --rounds 10 --units 20 | tee "$RAW/E5/tp_mhot_full.log"
"$BINS/nhot-eval-mhot" run-throughput --scheme-name mpt  --ckpt-root "$CKPT" --trace-bin "$TRACE/units_60m.bin" --out-json "$RAW/E5/throughput_mpt.json"  --rounds 10 --units 20 | tee "$RAW/E5/tp_mpt_full.log"

echo "=== 4. K4.9 Persistence (stillFull) ==="
"$BINS/nhot-eval-mhot" run-stillfull \
    --ckpt-root "$CKPT" \
    --attack-bin "$CKPT/attack_7741_k32_10m.bin" \
    --blocks-bin "$TRACE/blocks_300.bin" \
    --out-json "$RAW/E4/stillfull.json" | tee "$RAW/E4/stillfull.log"

echo "=== 5. Fig. 5 (300 trace blocks, attack at blocks 100..199) ==="
NHOT_CAP="$("$PY" -c "import json; d=json.load(open('$RAW/E7/e7_misc_nhot.json')); print(round(16384.0 / (1.0 + float(d['memOver']))))")"
echo "[Fig5] Using MHOT cap=16384, D4 cap=16384, N-HOT cap=$NHOT_CAP"

"$BINS/nhot-eval-mhot" run-fig5 \
    --scheme-name mhot \
    --ckpt-root "$CKPT" \
    --attack-bin "$CKPT/attack_7741_k32_10m.bin" \
    --blocks-bin "$TRACE/blocks_300.bin" \
    --node-cap 16384 \
    --out-csv "$RAW/E4/fig5_mhot.csv" \
    --out-json "$RAW/E4/fig5_mhot_summary.json" | tee "$RAW/E4/fig5_mhot.log"

"$BINS/nhot-eval-d4" run-fig5 \
    --scheme-name mhot_s3fifo \
    --ckpt-root "$CKPT" \
    --attack-bin "$CKPT/attack_7741_k32_10m.bin" \
    --blocks-bin "$TRACE/blocks_300.bin" \
    --node-cap 16384 \
    --out-csv "$RAW/E5/fig5_mhot_s3fifo.csv" \
    --out-json "$RAW/E5/fig5_mhot_s3fifo_summary.json" | tee "$RAW/E5/fig5_mhot_s3fifo.log"

"$BINS/nhot-eval-nhot" run-fig5 \
    --scheme-name nhot \
    --ckpt-root "$CKPT" \
    --attack-bin "$CKPT/attack_7741_k32_10m.bin" \
    --blocks-bin "$TRACE/blocks_300.bin" \
    --node-cap "$NHOT_CAP" \
    --out-csv "$RAW/E5/fig5_nhot.csv" \
    --out-json "$RAW/E5/fig5_nhot_summary.json" | tee "$RAW/E5/fig5_nhot.log"

echo "TRACE_SUITES_COMPLETE"
