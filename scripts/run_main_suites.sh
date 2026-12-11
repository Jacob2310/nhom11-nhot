#!/usr/bin/env bash
set -euo pipefail

BINS=/home/unean/kiet_nhot_work/bins
CKPT=/home/unean/kiet_nhot_work/checkpoints
RAW=/mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw
mkdir -p "$RAW/E4" "$RAW/E5" "$RAW/E7"

echo "=== 1. E4 MPT/MHOT 10 interleaved rounds (uniform + attack) + K5.1 Linearity ==="
"$BINS/nhot-eval-mhot" run-e4 --ckpt-root "$CKPT" --attack-bin "$CKPT/attack_7741_k32_10m.bin" --out-dir "$RAW/E4" --rounds 10 --units 20 | tee "$RAW/E4/run_e4.log"
"$BINS/nhot-eval-mhot" run-linearity --ckpt-root "$CKPT" --out-json "$RAW/E4/linearity.json" | tee "$RAW/E4/linearity.log"

echo "=== 2. E5 N-HOT 10 interleaved rounds (uniform + attack) & Table 5 Ablation ==="
"$BINS/nhot-eval-nhot" run-hot-only --scheme-name nhot --ckpt-root "$CKPT" --attack-bin "$CKPT/attack_7741_k32_10m.bin" --out-dir "$RAW/E5" --workloads uniform,attack --rounds 10 --units 20 | tee "$RAW/E5/run_nhot.log"
"$BINS/nhot-eval-d1"   run-hot-only --scheme-name d1   --ckpt-root "$CKPT" --attack-bin "$CKPT/attack_7741_k32_10m.bin" --out-dir "$RAW/E5" --workloads attack --rounds 10 --units 20 | tee "$RAW/E5/run_d1.log"
"$BINS/nhot-eval-d12"  run-hot-only --scheme-name d12  --ckpt-root "$CKPT" --attack-bin "$CKPT/attack_7741_k32_10m.bin" --out-dir "$RAW/E5" --workloads attack --rounds 10 --units 20 | tee "$RAW/E5/run_d12.log"
"$BINS/nhot-eval-d123" run-hot-only --scheme-name d123 --ckpt-root "$CKPT" --attack-bin "$CKPT/attack_7741_k32_10m.bin" --out-dir "$RAW/E5" --workloads attack --rounds 10 --units 20 | tee "$RAW/E5/run_d123.log"

echo "=== 3. Table 4 Throughput (1M & 10M keys x 10 rounds) ==="
"$BINS/nhot-eval-nhot" run-throughput --scheme-name nhot --ckpt-root "$CKPT" --out-json "$RAW/E5/throughput_nhot.json" --rounds 10 --units 20 | tee "$RAW/E5/tp_nhot.log"
"$BINS/nhot-eval-d1"   run-throughput --scheme-name d1   --ckpt-root "$CKPT" --out-json "$RAW/E5/throughput_d1.json"   --rounds 10 --units 20 | tee "$RAW/E5/tp_d1.log"
"$BINS/nhot-eval-mhot" run-throughput --scheme-name mhot --ckpt-root "$CKPT" --out-json "$RAW/E5/throughput_mhot.json" --rounds 10 --units 20 | tee "$RAW/E5/tp_mhot.log"
"$BINS/nhot-eval-mhot" run-throughput --scheme-name mpt  --ckpt-root "$CKPT" --out-json "$RAW/E5/throughput_mpt.json"  --rounds 10 --units 20 | tee "$RAW/E5/tp_mpt.log"

echo "=== 4. E7 L-sensitivity (L in {2,4,8,16,32}) ==="
"$BINS/nhot-eval-nhot" run-e7-l --ckpt-root "$CKPT" --attack-bin "$CKPT/attack_7741_k32_10m.bin" --out-json "$RAW/E7/e7_chain_l.json" --rounds 5 --units 20 | tee "$RAW/E7/e7_l.log"

echo "MAIN_SUITES_COMPLETE"
