#!/usr/bin/env python3
"""
Quick Benchmark Script for HOT Migration
Tests write + commit performance for all authenticated algorithms

Usage:
    python3 run_quick.py                          # Run all tests
    python3 run_quick.py --dry-run                # Print commands only, don't execute
    python3 run_quick.py --scale 100k             # Specify scale
    python3 run_quick.py --real-trace             # Run real Ethereum trace test
    python3 run_quick.py --real-trace --group-size 1   # Specify batch size
    python3 run_quick.py --real-trace --group-size 50  # Large batch test
    python3 run_quick.py --proof                  # Run proof generation/verification benchmark
    python3 run_quick.py --synthetic-scale        # HOT vs LVMT vs MPT vs Rain @ 1M/5M/10M keys, 200 epochs
"""

import subprocess
import sys
import os
from datetime import datetime

# ============ Configuration ============

# Test scale configuration
SCALES = {
    "micro": "10k",      # Micro: quick verification
    "small": "100k",     # Small: standard comparison
    "medium": "1m",      # Medium: paper-level
    "large": "10m",      # Large: stress test
}

# Epoch configuration (auto-adjusted based on scale)
EPOCHS = {
    "micro": 10,         # 10k keys -> 10 epochs (~1min/algo)
    "small": 20,         # 100k keys -> 20 epochs (~2min/algo)
    "medium": 50,        # 1m keys -> 50 epochs (~10min/algo)
    "large": 100,        # 10m keys -> 100 epochs (~1h/algo)
}

# Default configuration
DEFAULT_SCALE = "small"  # 100k keys
DEFAULT_EPOCH = 20       # 20 epochs (can be overridden by EPOCHS)
BACKEND = "rocksdb"      # RocksDB backend
CACHE_SIZE = 2048        # Cache size

# All supported algorithms
ALGORITHMS = [
    # Baseline
    "raw",
    # Traditional algorithms
    "mpt",
    "rain",
    "lvmt",
    # HOT (using new command format)
    "hot",                    # HOT + Blake3 + Deferred (default)
]

# HOT 8 variant configurations (hash_algo, async_flush, parallel_commit)
HOT_VARIANTS = [
    # blake3 variants
    ("blake3", False, False),   # hot --hash-algo blake3
    ("blake3", False, True),    # hot --hash-algo blake3 + parallel-commit
    ("blake3", True, False),    # hot --hash-algo blake3 --async-flush
    ("blake3", True, True),     # hot --hash-algo blake3 --async-flush + parallel-commit
    # keccak variants
    ("keccak", False, False),   # hot --hash-algo keccak
    ("keccak", False, True),    # hot --hash-algo keccak + parallel-commit
    ("keccak", True, False),    # hot --hash-algo keccak --async-flush
    ("keccak", True, True),     # hot --hash-algo keccak --async-flush + parallel-commit
]

# Result directory
RESULT_DIR = "./benchmark_results"

# ============ Utility Functions ============

DRY_RUN = False

def run(cmd, output_file=None):
    """Execute command"""
    if isinstance(cmd, str):
        cmd = cmd.split()

    cmd_str = " ".join(cmd)
    if output_file:
        cmd_str += f" | tee {output_file}"

    print(f"\n>>> {cmd_str}")
    sys.stdout.flush()

    if DRY_RUN:
        return

    if output_file:
        with open(output_file, "w") as f:
            process = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            for line in process.stdout:
                print(line, end="")
                f.write(line)
            process.wait()
    else:
        subprocess.run(cmd)

    print("<<< done")
    sys.stdout.flush()

def bench(algo, keys, max_epoch=DEFAULT_EPOCH, backend=BACKEND, cache_size=CACHE_SIZE,
          commit_only=True, output_file=None, extra_args=None):
    """Run a single benchmark"""
    cmd = [
        "cargo", "run", "--release", "-p", "asb-main", "--",
        "-a", algo,
        "-k", keys,
        "-b", backend,
        "--max-epoch", str(max_epoch),
        "--cache-size", str(cache_size),
        "--no-stat",
    ]

    if commit_only:
        cmd.append("--commit-only")

    if extra_args:
        cmd.extend(extra_args)

    run(cmd, output_file)

def bench_parallel(algo, keys, **kwargs):
    """Run benchmark with parallel-commit"""
    cmd = [
        "cargo", "run", "--release", "-p", "asb-main",
        "--features", "parallel-commit", "--",
        "-a", algo,
        "-k", keys,
        "-b", kwargs.get("backend", BACKEND),
        "--max-epoch", str(kwargs.get("max_epoch", DEFAULT_EPOCH)),
        "--cache-size", str(kwargs.get("cache_size", CACHE_SIZE)),
        "--no-stat",
    ]

    if kwargs.get("commit_only", True):
        cmd.append("--commit-only")

    run(cmd, kwargs.get("output_file"))

def bench_hot(keys, hash_algo="blake3", async_flush=True, parallel_commit=True,
              max_epoch=DEFAULT_EPOCH, backend=BACKEND, cache_size=CACHE_SIZE,
              commit_only=True, output_file=None, flush_interval=10):
    """Run HOT benchmark (async-flush + parallel-commit enabled by default)

    Args:
        hash_algo: "blake3" or "keccak"
        async_flush: Whether to enable async flush (default True)
        parallel_commit: Whether to enable parallel commit (default True)
    """
    features = []
    if async_flush:
        features.append("async-flush")
    if parallel_commit:
        features.append("parallel-commit")

    cmd = ["cargo", "run", "--release", "-p", "asb-main"]

    if features:
        cmd.extend(["--features", ",".join(features)])

    cmd.extend([
        "--",
        "-a", "hot",
        "-k", keys,
        "-b", backend,
        "--max-epoch", str(max_epoch),
        "--cache-size", str(cache_size),
        "--no-stat",
        "--hash-algo", hash_algo,
    ])

    if async_flush:
        cmd.append("--async-flush")
        cmd.extend(["--flush-interval", str(flush_interval)])

    if commit_only:
        cmd.append("--commit-only")

    run(cmd, output_file)

def get_hot_variant_name(hash_algo, async_flush, parallel_commit):
    """Generate HOT variant name"""
    name = f"hot-{hash_algo}"
    if async_flush:
        name += "-async"
    if parallel_commit:
        name += "-parallel"
    return name

def bench_real_trace(algo, backend=BACKEND, cache_size=CACHE_SIZE,
                     commit_only=True, output_file=None, trace_dir="./trace",
                     group_size=None, storage_wa=True):
    """Run real-trace benchmark"""
    cmd = [
        "cargo", "run", "--release", "-p", "asb-main", "--",
        "-a", algo,
        "--real-trace",
        "--trace", trace_dir,
        "-b", backend,
        "--cache-size", str(cache_size),
        "--no-stat",
    ]

    if commit_only:
        cmd.append("--commit-only")

    if storage_wa and backend == "rocksdb":
        cmd.append("--storage-wa")

    if group_size is not None:
        cmd.extend(["--group-size", str(group_size)])

    run(cmd, output_file)

def bench_real_trace_parallel(algo, backend=BACKEND, cache_size=CACHE_SIZE,
                              commit_only=True, output_file=None, trace_dir="./trace",
                              group_size=None, storage_wa=True):
    """Run real-trace + parallel-commit benchmark"""
    cmd = [
        "cargo", "run", "--release", "-p", "asb-main",
        "--features", "parallel-commit", "--",
        "-a", algo,
        "--real-trace",
        "--trace", trace_dir,
        "-b", backend,
        "--cache-size", str(cache_size),
        "--no-stat",
    ]

    if commit_only:
        cmd.append("--commit-only")

    if storage_wa and backend == "rocksdb":
        cmd.append("--storage-wa")

    if group_size is not None:
        cmd.extend(["--group-size", str(group_size)])

    run(cmd, output_file)

# ============ Test Suites ============

def quick_test(scale="small"):
    """Quick comparison test"""
    keys = SCALES.get(scale, scale)
    max_epoch = EPOCHS.get(scale, DEFAULT_EPOCH)
    timestamp = datetime.now().strftime("%Y%m%d_%H%M%S")

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║       Quick Benchmark: {keys:>6} keys, {max_epoch} epochs               ║
╚══════════════════════════════════════════════════════════════╝
""")

    os.makedirs(RESULT_DIR, exist_ok=True)

    # Clean up previous data
    run("rm -rf __benchmarks")

    results = []

    for algo in ALGORITHMS:
        print(f"\n{'='*60}")
        print(f"  Testing: {algo}")
        print(f"{'='*60}")

        output_file = f"{RESULT_DIR}/{timestamp}_{algo}_{keys}.log"
        bench(algo, keys, max_epoch=max_epoch, output_file=output_file)
        results.append((algo, output_file))

    # Additional test: HOT-deferred + parallel-commit
    print(f"\n{'='*60}")
    print(f"  Testing: hot-deferred + parallel-commit")
    print(f"{'='*60}")

    output_file = f"{RESULT_DIR}/{timestamp}_hot-deferred-parallel_{keys}.log"
    bench_parallel("hot-deferred", keys, max_epoch=max_epoch, output_file=output_file)
    results.append(("hot-deferred-parallel", output_file))

    # Print summary
    print(f"""
╔══════════════════════════════════════════════════════════════╗
║                      BENCHMARK COMPLETE                       ║
╚══════════════════════════════════════════════════════════════╝

Results saved to: {RESULT_DIR}/

To analyze results:
    grep "round time" {RESULT_DIR}/{timestamp}_*.log

""")

def comparison_test():
    """HOT vs LVMT vs MPT comparison test"""
    keys = "100k"
    max_epoch = EPOCHS["small"]  # 20 epochs

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║       HOT vs LVMT vs MPT Comparison ({keys}, {max_epoch} epochs)       ║
╚══════════════════════════════════════════════════════════════╝
""")

    run("rm -rf __benchmarks")

    # Main comparison
    for algo in ["mpt", "lvmt", "hot-deferred"]:
        print(f"\n>>> {algo}")
        bench(algo, keys, max_epoch=max_epoch)

    # HOT parallel
    print(f"\n>>> hot-deferred + parallel-commit")
    bench_parallel("hot-deferred", keys, max_epoch=max_epoch)

def hot_variants_test():
    """HOT variant comparison test (all 8 combinations)

    Combination matrix:
    - hash_algo: blake3 / keccak (2)
    - async_flush: yes / no (2)
    - parallel_commit: yes / no (2)
    = 8 combinations
    """
    keys = "100k"
    max_epoch = EPOCHS["small"]  # 20 epochs

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║     HOT Full Variants Test (8 combinations)                  ║
║     {keys} keys, {max_epoch} epochs                                      ║
║                                                              ║
║     hash_algo × async_flush × parallel_commit                ║
║     (blake3/keccak) × (yes/no) × (yes/no) = 8                ║
╚══════════════════════════════════════════════════════════════╝
""")

    os.makedirs(RESULT_DIR, exist_ok=True)
    timestamp = datetime.now().strftime("%Y%m%d_%H%M%S")

    for hash_algo, async_flush, parallel_commit in HOT_VARIANTS:
        # Clean up before each variant
        run("rm -rf __benchmarks")

        variant_name = get_hot_variant_name(hash_algo, async_flush, parallel_commit)
        features_str = []
        if async_flush:
            features_str.append("async-flush")
        if parallel_commit:
            features_str.append("parallel-commit")
        features_display = " + ".join(features_str) if features_str else "(none)"

        print(f"\n{'='*60}")
        print(f"  Variant: {variant_name}")
        print(f"  hash_algo={hash_algo}, async_flush={async_flush}, parallel_commit={parallel_commit}")
        print(f"  features: {features_display}")
        print(f"{'='*60}")

        output_file = f"{RESULT_DIR}/{timestamp}_{variant_name}_{keys}.log"
        bench_hot(keys, hash_algo=hash_algo, async_flush=async_flush,
                  parallel_commit=parallel_commit, max_epoch=max_epoch,
                  output_file=output_file)

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║              HOT VARIANTS TEST COMPLETE                      ║
╚══════════════════════════════════════════════════════════════╝

Results saved to: {RESULT_DIR}/

To analyze results:
    grep "round time" {RESULT_DIR}/{timestamp}_hot-*.log
""")

def proof_test():
    """Proof generation/verification benchmark (criterion)"""
    print(f"""
╔══════════════════════════════════════════════════════════════╗
║     Proof Benchmark (HOT vs LVMT vs MPT)                     ║
╚══════════════════════════════════════════════════════════════╝
""")

    os.makedirs(RESULT_DIR, exist_ok=True)
    timestamp = datetime.now().strftime("%Y%m%d_%H%M%S")
    output_file = f"{RESULT_DIR}/{timestamp}_proof_benchmark.log"

    cmd = [
        "cargo", "bench", "--bench", "proof_benchmark"
    ]

    run(cmd, output_file)

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║                  PROOF BENCHMARK COMPLETE                    ║
╚══════════════════════════════════════════════════════════════╝

Results saved to: {output_file}
""")

def real_trace_test(group_size=None):
    """Real Ethereum Trace test (commit-only)"""
    gs_info = f", group_size={group_size}" if group_size else " (default)"
    print(f"""
╔══════════════════════════════════════════════════════════════╗
║     Real Trace Benchmark (commit-only{gs_info})
╚══════════════════════════════════════════════════════════════╝
""")

    run("rm -rf __benchmarks")
    os.makedirs(RESULT_DIR, exist_ok=True)
    timestamp = datetime.now().strftime("%Y%m%d_%H%M%S")
    gs_suffix = f"_gs{group_size}" if group_size else ""

    # Test all algorithms
    algos = ["raw", "hot-deferred", "hot-keccak-deferred", "lvmt", "mpt", "rain"]

    for algo in algos:
        print(f"\n{'='*60}")
        print(f"  Testing: {algo} (real-trace)")
        print(f"{'='*60}")
        output_file = f"{RESULT_DIR}/{timestamp}_{algo}_real-trace{gs_suffix}.log"
        bench_real_trace(algo, output_file=output_file, group_size=group_size)

    # HOT parallel variants
    for algo in ["hot-deferred", "hot-keccak-deferred"]:
        print(f"\n{'='*60}")
        print(f"  Testing: {algo} + parallel-commit (real-trace)")
        print(f"{'='*60}")
        output_file = f"{RESULT_DIR}/{timestamp}_{algo}-parallel_real-trace{gs_suffix}.log"
        bench_real_trace_parallel(algo, output_file=output_file, group_size=group_size)

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║                  REAL TRACE BENCHMARK COMPLETE               ║
╚══════════════════════════════════════════════════════════════╝

Results saved to: {RESULT_DIR}/
""")

# ============ Main Program ============

def bench_with_features(algo, keys, max_epoch=DEFAULT_EPOCH, backend=BACKEND,
                        cache_size=CACHE_SIZE, commit_only=True, output_file=None):
    """Run benchmark (unified features enabled to avoid recompilation)"""
    cmd = [
        "cargo", "run", "--release", "-p", "asb-main",
        "--features", "async-flush,parallel-commit", "--",
        "-a", algo,
        "-k", keys,
        "-b", backend,
        "--max-epoch", str(max_epoch),
        "--cache-size", str(cache_size),
        "--no-stat",
    ]
    if commit_only:
        cmd.append("--commit-only")
    run(cmd, output_file)

def synthetic_scale_test():
    """Synthetic data scale test: HOT vs LVMT vs MPT vs Rain

    Test scales: 100k, 500k, 1M keys
    Epoch: 100
    Backend: RocksDB
    Mode: commit-only
    HOT: Tests both async and sync modes
    """
    scales = ["100k", "500k", "1m"]
    max_epoch = 100
    other_algos = ["lvmt", "mpt", "rain"]
    # HOT variants: (hash_algo, async_flush, name)
    hot_variants = [
        ("blake3", True, "hot-async-blake3"),
        ("blake3", False, "hot-blake3"),
        ("keccak", True, "hot-async-keccak"),
        ("keccak", False, "hot-keccak"),
    ]

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║  Synthetic Scale Test: HOT vs LVMT vs MPT vs Rain            ║
║  Scales: {', '.join(scales):40} ║
║  Epochs: {max_epoch}, Backend: RocksDB, Mode: commit-only         ║
║  HOT: async + sync modes, blake3 + keccak                    ║
║  All use --features async-flush,parallel-commit (no recompile)║
╚══════════════════════════════════════════════════════════════╝
""")

    os.makedirs(RESULT_DIR, exist_ok=True)
    timestamp = datetime.now().strftime("%Y%m%d_%H%M%S")

    for scale in scales:
        print(f"""
╔══════════════════════════════════════════════════════════════╗
║  Scale: {scale:52} ║
╚══════════════════════════════════════════════════════════════╝
""")
        # HOT variants (async + sync)
        for hash_algo, async_flush, name in hot_variants:
            run("rm -rf __benchmarks")
            print(f"\n{'='*60}")
            print(f"  Testing: {name} @ {scale} keys, {max_epoch} epochs")
            print(f"{'='*60}")
            output_file = f"{RESULT_DIR}/{timestamp}_{name}_{scale}_{max_epoch}ep.log"
            bench_hot(scale, hash_algo=hash_algo, async_flush=async_flush,
                      max_epoch=max_epoch, output_file=output_file)

        # Other algorithms (with features to avoid recompile)
        for algo in other_algos:
            run("rm -rf __benchmarks")
            print(f"\n{'='*60}")
            print(f"  Testing: {algo} @ {scale} keys, {max_epoch} epochs")
            print(f"{'='*60}")
            output_file = f"{RESULT_DIR}/{timestamp}_{algo}_{scale}_{max_epoch}ep.log"
            bench_with_features(algo, scale, max_epoch=max_epoch, output_file=output_file)

    print(f"""
╔══════════════════════════════════════════════════════════════╗
║              SYNTHETIC SCALE TEST COMPLETE                   ║
╚══════════════════════════════════════════════════════════════╝

Results saved to: {RESULT_DIR}/

To analyze results:
    grep "round time" {RESULT_DIR}/{timestamp}_*.log
""")


def main():
    global DRY_RUN

    # Set environment variables
    os.environ["CXXFLAGS"] = "-include cstdint -Wno-error=array-bounds"

    # Parse arguments
    args = sys.argv[1:]
    scale = DEFAULT_SCALE
    test_type = "quick"
    group_size = None

    if "--dry-run" in args:
        DRY_RUN = True
        args.remove("--dry-run")

    if "--scale" in args:
        idx = args.index("--scale")
        scale = args[idx + 1]
        args = args[:idx] + args[idx+2:]

    if "--group-size" in args:
        idx = args.index("--group-size")
        group_size = int(args[idx + 1])
        args = args[:idx] + args[idx+2:]

    if "--hot-only" in args:
        test_type = "hot"
        args.remove("--hot-only")

    if "--compare" in args:
        test_type = "compare"
        args.remove("--compare")

    if "--real-trace" in args:
        test_type = "real-trace"
        args.remove("--real-trace")

    if "--proof" in args:
        test_type = "proof"
        args.remove("--proof")

    if "--synthetic-scale" in args:
        test_type = "synthetic-scale"
        args.remove("--synthetic-scale")

    # Run tests
    if test_type == "hot":
        hot_variants_test()
    elif test_type == "compare":
        comparison_test()
    elif test_type == "real-trace":
        real_trace_test(group_size=group_size)
    elif test_type == "proof":
        proof_test()
    elif test_type == "synthetic-scale":
        synthetic_scale_test()
    else:
        quick_test(scale)

if __name__ == "__main__":
    main()
