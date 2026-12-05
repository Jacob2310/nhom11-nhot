#!/bin/bash
# run_all_benchmarks.sh - Run all benchmarks and save results

set -e

TIMESTAMP=$(date +%Y%m%d_%H%M%S)
LOG_DIR="./benchmark_results/full_run_${TIMESTAMP}"
mkdir -p "$LOG_DIR"

# Set environment variables
export CXXFLAGS="-include cstdint -Wno-error=array-bounds"

echo "╔══════════════════════════════════════════════════════════════╗"
echo "║           Full Benchmark Run: $TIMESTAMP              ║"
echo "╚══════════════════════════════════════════════════════════════╝"
echo ""
echo "Results will be saved to: $LOG_DIR"
echo ""

# 1. Quick test (100k keys)
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "[1/6] Quick test (100k keys, 20 epochs)"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
python3 run_quick.py --scale small 2>&1 | tee "$LOG_DIR/quick_100k.log"

# 2-5. Real-trace tests with multiple batch sizes
BATCH_SIZES=(1 5 10 25)
STEP=2
for gs in "${BATCH_SIZES[@]}"; do
    echo ""
    echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
    echo "[$STEP/6] Real-trace (group_size=$gs, epochs=$((175/gs)))"
    echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
    python3 run_quick.py --real-trace --group-size $gs 2>&1 | tee "$LOG_DIR/real_trace_gs${gs}.log"
    STEP=$((STEP+1))
done

# 6. Proof benchmark
echo ""
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "[6/6] Proof benchmark (HOT vs LVMT vs MPT)"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
python3 run_quick.py --proof 2>&1 | tee "$LOG_DIR/proof.log"

echo ""
echo "╔══════════════════════════════════════════════════════════════╗"
echo "║              ALL BENCHMARKS COMPLETE                         ║"
echo "╚══════════════════════════════════════════════════════════════╝"
echo ""
echo "Results saved to: $LOG_DIR"
echo ""
echo "Log files:"
ls -la "$LOG_DIR"
