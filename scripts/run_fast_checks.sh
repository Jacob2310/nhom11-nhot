#!/usr/bin/env bash
set -euo pipefail

BINS=/home/unean/kiet_nhot_work/bins
CKPT=/home/unean/kiet_nhot_work/checkpoints
RAW=/mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw
mkdir -p "$RAW/E2" "$RAW/E3" "$RAW/E5" "$RAW/E7" /home/unean/kiet_nhot_work/tmp

echo "=== 1. I0.7: 500-epoch bit-for-bit MHOT vs N-HOT root & proof equivalence ==="
"$BINS/nhot-eval-mhot" verify-equiv --mode dump --ckpt-dir "$CKPT/hot_k32_1m" --epochs 500 --ref-file /home/unean/kiet_nhot_work/tmp/mhot_500_roots.bin | tee "$RAW/E5/equiv_dump.log"
"$BINS/nhot-eval-nhot" verify-equiv --mode check --ckpt-dir "$CKPT/hot_k32_1m" --epochs 500 --ref-file /home/unean/kiet_nhot_work/tmp/mhot_500_roots.bin --out-json "$RAW/E5/equiv_500.json" | tee "$RAW/E5/equiv_check.log"

echo "=== 2. E3 simRate (16-thread candidate sampling) ==="
"$BINS/nhot-eval-mhot" e3-simrate --db-dir "$CKPT/hot_k32_10m" --out-json "$RAW/E3/simrate.json" --samples 5000000 --runs 10 | tee "$RAW/E3/e3_simrate.log"

echo "=== 3. E2 CPU profile (997 Hz pprof x3) + csMax ==="
"$BINS/nhot-eval-mhot-e2" e2-profile --ckpt-dir "$CKPT/hot_k32_10m" --out-json "$RAW/E2/e2_profile.json" --pb-dir "$RAW/E2" --warmup 10 --commits 50 --repeats 3 | tee "$RAW/E2/e2_profile.log"

echo "=== 4. D6 Consolidation Storm ==="
"$BINS/nhot-eval-nhot" run-storm --ckpt-root "$CKPT" --attack-bin "$CKPT/attack_7741_k32_10m.bin" --out-json "$RAW/E5/storm.json" | tee "$RAW/E5/storm.log"

echo "=== 5. E7 Proof, ReadRatio, maxChainSeen, memOver ==="
"$BINS/nhot-eval-mhot" run-e7-misc --ckpt-root "$CKPT" --out-json "$RAW/E7/e7_misc_mhot.json" | tee "$RAW/E7/e7_misc_mhot.log"
"$BINS/nhot-eval-nhot" run-e7-misc --ckpt-root "$CKPT" --out-json "$RAW/E7/e7_misc_nhot.json" | tee "$RAW/E7/e7_misc_nhot.log"

echo "FAST_CHECKS_COMPLETE"
