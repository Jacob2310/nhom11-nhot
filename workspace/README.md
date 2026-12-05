# Authenticated Storage Benchmarks

## Introduction

This program is a modular benchmarking tool for authenticated storage, designed to support various key-value based backends, authenticated storage, and tasks while collecting a wide range of metrics data. The currently supported backends are:

- An [in-memory database](https://github.com/openethereum/openethereum/tree/main/crates/db/memory-db) that organizes key-value pairs in a hashmap, implemented in [OpenEthereum](https://github.com/openethereum/openethereum)
- [RocksDB](https://rocksdb.org/), a popular choice for Rust-based public chains
- [MDBX](https://github.com/erthink/libmdbx), utilized by [Erigon](https://github.com/ledgerwatch/erigon)

The authenticated storage systems supported include:

### Our Implementation

- **[PersistentHOT](./asb-authdb/persistent-hot)**: A persistent Rust implementation of the Height Optimized Trie (HOT) [5], based on Binna et al. 2018 SIGMOD paper. Features include:
  - Content-addressed storage with version isolation
  - SIMD-accelerated (AVX2) parallel node search
  - Copy-on-Write (COW) design for concurrent access
  - Implements the `AuthDB` trait for benchmark integration

### Baseline Implementations

- The [original Merkle Patricia Trie (MPT)](https://github.com/openethereum/openethereum/tree/main/crates/db/patricia-trie-ethereum) implementation from OpenEthereum
- The [Layered Merkle Patricia Tries (LMPTs)](https://github.com/Conflux-Chain/conflux-rust/tree/master/core/storage) [1] used in Conflux
- A modified version of [RainBlock's MPT](https://github.com/RainBlock/merkle-patricia-tree) [2], which stores the bottom layers locally on storage instead of using a distributed in-memory system as in the original work
- The [multi-Layer Versioned Multipoint Trie (LVMT)](https://github.com/ChenxingLi/authenticated-storage-benchmarks/tree/master/asb-authdb/lvmt-db)[3] in our new work.
- A single Authenticated Multipoint evaluation Tree (AMT)[4], which also serves as a building block within the multi-Layer Versioned Multipoint Trie (LVMT).

The available tasks are:

- Random workload, which accesses random keys
- Real traces from Ethereum, generated with [`SipengXie2024/evm-io-fetch`](https://github.com/SipengXie2024/evm-io-fetch)

The collected metrics data includes:

- Execution time of tasks
- The average and percentiles of read and write amplifications to the backend database
- The percentiles of time cost for reading and writing to the backend database
- Memory usage of the program
- CPU profiling data caught by [pprof-rs](https://github.com/tikv/pprof-rs)

This comprehensive toolset is developed for tuning and evaluating PersistentHOT against established baseline implementations. It enables users to benchmark and compare various authenticated storage solutions, providing valuable insights into their performance and resource utilization.

## Building the Project

The following steps outline how to build the project on Ubuntu 22.04.

### Prerequisites

Before building the project, ensure that you have the following prerequisites installed:

- Ubuntu 22.04
- Rust (version 1.67.0)
- Build tools: `build-essential`, `libssl-dev`, `pkg-config`, `libclang-dev`, `cmake`

### Steps

Follow the steps below to build the project:

1. Update the package list:

    ```bash
    sudo apt update
    ```

2. Install Rust and Cargo:

    ```bash
    sudo apt install rustc cargo
    ```

3. Install additional dependencies:

    ```bash
    sudo apt install build-essential libssl-dev pkg-config libclang-dev cmake
    ```

4. Install Python3 and Pip:

    ```bash
    sudo apt install python3 python3-pip
    ```

5. Install the required modules:
    ```bash
    pip3 install numpy
    ```


6. Clone the repository and navigate to the project directory:

    ```bash
    git clone https://github.com/ChenxingLi/authenticated-storage-benchmarks.git
    cd authenticated-storage-benchmarks
    ```

7. Build the project:

    ```bash
    cargo build --release
    ```

    Note: The build time may take about minutes to complete.

8. Before evaluating LVMT and AMT, create a designated folder named `pp` that will be used for storing all cryptography parameters.

    ```bash
    mkdir pp
    ```

    **Note:** When using AMT or LVMT for the first time, it may take anywhere from minutes to hours to initialize the cryptography parameters. Alternatively, you can [download the generated cryptography parameters](https://drive.google.com/file/d/1pHiHpZ4eNee17C63tSDEvmcEVtv23-jK/view?usp=sharing) and place the files in the folder `./pp`, but this option is only available for `lvmt` and `amt16`. (See the [section](#authenticated-storage-selection) below.)

9. Prepare the benchmark data from the two maintained data exporters:
    - ASB trace data comes from [`SipengXie2024/evm-io-fetch`](https://github.com/SipengXie2024/evm-io-fetch). Place the sealed task files under `./trace` or pass the directory with `--trace`.
    - `authdb-evm-bench` mainnet replay data comes from the [`SipengXie2024/exporter`](https://github.com/SipengXie2024/exporter) branch `codex/authdb-evm-bench-export`.

10. Now you can execute the preconfigured evaluation tasks by running the following command (requires 300GB free storage):

    ```bash
    python3 run.py
    ```

    This [instruction](#running-experiments-with-memory-constraints) can help you apply the memory limit constraint for specific tasks.

11. Use [asb-plotter](https://github.com/ChenxingLi/asb-plotter) to parse the experiment traces and plot figures.

## Mapping MHOT Research Questions to Benchmark Commands

This section maps the semantic questions from the MHOT evaluation to the runnable entry points in this repository. It is intended for researchers who want to answer a paper-style question first, then choose the right benchmark command.

### Q1. Does MHOT improve write throughput compared to existing authenticated data structures?

Semantic question: under synthetic workloads and real Ethereum traces, which authenticated storage processes writes and commits faster?

Recommended commands:

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
python3 run_quick.py --synthetic-scale
python3 run_quick.py --real-trace --group-size 50
```

Notes:
- These are the closest repository-level entry points to the throughput experiments in the MHOT evaluation.
- `--synthetic-scale` covers `100k`, `500k`, and `1m` keys across HOT, LVMT, MPT, and Rain.
- `--real-trace --group-size 50` matches the paper's real-trace batching granularity.

### Q2. Does MHOT reduce write amplification through batched persistence?

Semantic question: for each logical write, how many backend KV writes does each authenticated storage cause, and does MHOT reduce that amplification relative to MPT and other baselines?

Recommended commands:

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
python3 run_quick.py --synthetic-scale
python3 run_quick.py --real-trace --group-size 50
```

Notes:
- Q2 reuses the same benchmark families as Q1, but the output of interest is write amplification rather than throughput.
- In the real-trace path, `run_quick.py` enables RocksDB storage-layer write amplification collection with `--storage-wa`.

### Q3. How do tree height and proof costs vary across workloads?

Semantic question: does MHOT maintain a stable and relatively shallow tree under both synthetic and real workloads, and how does that translate into proof size, prove latency, and verify latency?

Recommended commands:

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
python3 run_quick.py --synthetic-scale
python3 run_quick.py --real-trace --group-size 50
cargo bench --bench proof_benchmark
cargo bench --bench proof_advanced_benchmark
```

Notes:
- The synthetic and real-trace benchmarks provide the tree-shape context.
- `proof_benchmark` is the direct single-point proof benchmark.
- `proof_advanced_benchmark` is the closer match for multi-point and range-proof scalability.

### Q4. Does MHOT mitigate Nurgle-style prefix-collision attacks?

Semantic question: if an attacker can generate many keys sharing the target prefix, can they force the target key deeper in the authenticated structure, or does MHOT absorb the collision without depth inflation?

Recommended command:

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
cargo run --release -p nurgle -- \
  unified-nurgle \
  --trace-dir ./trace \
  --group-size 50 \
  --warmup-epochs 200 \
  --prefix-bits 52 \
  --block-gas-limit 300000000 \
  --sample-size 10000
```

Notes:
- This is the closest semantic match to the MHOT paper's Nurgle evaluation.
- If LVMT public parameters are unavailable, add `--skip-lvmt`.
- To inspect all supported attack modes first, run:

```bash
cargo run --release -p nurgle -- --help
```

### Q5. [Optional] Does the improvement hold in an end-to-end mainnet-trace execution harness?

Semantic question: if authenticated storage is embedded in a revm execution pipeline with warmup, execute, and commit stages, does HOT still outperform MPT on real Ethereum blocks?

This is the mainnet replay task. It is answered by `authdb-evm-bench`, not by `asb-main`, and is optional because the paper revision comments do not require adding this experiment.

#### Step 0: prepare mainnet replay data

Generate the `authdb-evm-bench` bincode replay dataset with the exporter branch
dedicated to this repository:

```bash
cd /home/ubuntu/sipeng/exporter
git fetch origin
git switch codex/authdb-evm-bench-export

cargo run --release -- \
  --chain ethereum \
  --start 13000000 \
  --end 13009999 \
  --output-dir /home/ubuntu/sipeng/bench_mainnet_13m_data \
  --threads 4
```

The output directory should contain:

```text
manifest.json
block_hashes.bin
block_meta_aux.bin
headers/{block}.bin
txs/{block}.bin
raw_txs/{block}.bin
states/{block}.bin
```

That branch writes `states/{block}.bin` in the legacy
`authdb-evm-bench/src/types.rs` schema and generates both `block_hashes.bin` and
`block_meta_aux.bin`. `block_meta_aux.bin` covers `start-256..=end` because EVM
`BLOCKHASH` can query recent historical blocks; for pre-Merge mainnet data it
also carries uncle metadata.

#### Step 1: run the MPT baseline

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
cargo run --release -p authdb-evm-bench --bin bench -- \
  --backend MPT \
  --bench-dir /home/ubuntu/sipeng/bench_mainnet_13m_data \
  --output-dir ./reports
```

#### Step 2: run the HOT optimized configuration

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
export CXXFLAGS="-include cstdint -Wno-error=array-bounds"
cargo run --release -p authdb-evm-bench --bin bench -- \
  --backend HOT \
  --hash-algo blake3 \
  --bench-dir /home/ubuntu/sipeng/bench_mainnet_13m_data \
  --output-dir ./reports \
  --report-every 100
```

Notes:
- `authdb-evm-bench` is an end-to-end `revm EVM execution -> AuthDB commit` harness over mainnet blocks `13000000..=13009999`.
- The current repository directly exposes an MPT baseline and a HOT optimized path.
- The paper's three-way split (`MPT baseline`, `MHOT baseline`, `MHOT optimized`) is not reproduced one-to-one by the current bench CLI. In the current implementation, the HOT path is built with `parallel-commit` and `async-flush` support, and `bench.rs` enables deferred mode with async flush for HOT.
- Quick smoke check for the generated mainnet replay dataset:

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
cargo run --release -p authdb-evm-bench --bin bench -- \
  --backend MPT \
  --bench-dir /home/ubuntu/sipeng/bench_mainnet_13m_data \
  --output-dir /tmp/authdb-evm-bench-reports \
  --db-dir /tmp/authdb-evm-bench-MPT-smoke \
  --start 13000000 \
  --end 13000000 \
  --max-blocks 1 \
  --report-every 1

cargo run --release -p authdb-evm-bench --bin bench -- \
  --backend HOT \
  --hash-algo blake3 \
  --bench-dir /home/ubuntu/sipeng/bench_mainnet_13m_data \
  --output-dir /tmp/authdb-evm-bench-reports-hot \
  --db-dir /tmp/authdb-evm-bench-HOT-smoke \
  --start 13000000 \
  --end 13000000 \
  --max-blocks 1 \
  --report-every 1
```

## Conduct the Evaluation

If you want to customize the evaluation, you can modify the parameters of the `asb-main` program to suit your requirements. The following command is an example of how to run the program:

```bash
./target/release/asb-main --no-stat -k 1m -a mpt
```

This command will evaluate the performance of OpenEthereum's MPT by performing random read/write operations using 1 million distinct keys and outputting the benchmark metrics.

By default, the program will request the merkle root from OpenEthereum's MPT every 10,000 operations (which we refer to as one epoch), and it will print evaluation metrics every 2 epochs.

Note: You can combine the compile step and running step into one command by replacing `build` with `run`, followed by `--`and the program parameters. For example:

```bash
cargo run --release -- --no-stat -k 1m -a mpt
```

This command will build the project and then run the result with the provided parameters. This is useful when running with different compile options.

## Compile Features

To add features to `cargo run` and `cargo build`, use the syntax `cargo build --features --asb-authdb/light-hash`. Available features include:

- `asb-authdb/light-hash`: Replaces `keccak256` with the faster `blake2b` hash function.
- `asb-authdb/thread-safe`: Enable a thread-safe implementation for authenticated storage systems. (Currently, only RainBlock's MPT (Modified Patricia Trie) has different implementations between thread-safe and non-thread-safe modes. )

## Program Options

### Backend Selection

Specify the backend using `--backend <name>` or `-b <name>` from three key-value based databases:

- `rocksdb`: RocksDB, the default option.
- `memory`: In-memory database.
- `mdbx`: MDBX (not fully tested).

For non-memory backends, set the data storage path with `--db <dir>` (default: `./__benchmarks`). For RocksDB, configure cache size using `--cache-size <cache-size-in-MB>` (default: 1500).

### Authenticated Storage Selection

Choose an authenticated storage with `-a <name>` or `--algorithm <name>`. Options include:

- `raw`: No authenticated storage; writes changes directly to the backend.
- `lvmt`: The multi-Layer Versioned Multipoint Trie (LVMT)[3].
- `mpt`: OpenEthereum's MPT implementation.
- `rain`: A variant of RainBlocks's MPT[2].
- `amt<n>`: A single AMT with `n` heights (e.g., `amt20`). Maximum `n` value: 28.
- `lmpts`: The Layered Merkle Patricia Tries (LMPTs) [1] used in Conflux. It is tricky to evaluate LMPTs. See the last section for details.

For LVMT, configure the number of shards in proof sharding with `--shards <shards>`. Shard numbers must be a power of two (from 1 to 65536). Without this option, LVMT won't maintain associated information for proof.

### Task Types

Two types of tasks are available: random tasks and real Ethereum traces.

For random tasks, set the number of distinct keys using `--total-keys <number>` or `-k <number>`. You can also use the suffixes `k`, `m`, and `g` to represent kilo, million, and billion, respectively. For example, `2m` represents 2 million keys. By default, the program requests the Merkle root from authenticated storage every 10,000 operations (one epoch). Change this setting with `--epoch-size <operations>`.

For real Ethereum traces, enable with `--real-trace`. ASB trace data is generated with [`SipengXie2024/evm-io-fetch`](https://github.com/SipengXie2024/evm-io-fetch), then passed with `--trace <trace-dir>` (default: `./trace`). This path consumes sealed task files, not the `authdb-evm-bench` mainnet replay bincode dataset:

```text
trace/
  real_trace.init
  real_trace.0.data
  real_trace.1.data
  ...
```

Use an archive RPC that supports `debug_traceBlockByNumber` with `prestateTracer` diff mode. Use the Alchemy API key from the environment instead of writing raw keys into scripts:

```bash
cd /home/ubuntu/sipeng
git clone https://github.com/SipengXie2024/evm-io-fetch.git
cd evm-io-fetch
cargo build --release

mkdir -p data
./target/release/evm-io-tracker fetch \
  --node-url "https://eth-mainnet.g.alchemy.com/v2/${ALCHEMY_API_KEY}" \
  --start-block 13000000 \
  --batch-size 1

./target/release/evm-io-tracker combine \
  --start-block 13000000 \
  --end-block 13000001 \
  --path data

rm -rf /tmp/asb-real-trace-smoke
./target/release/evm-io-tracker seal \
  --input data/combined_13000000_1.trace \
  --output /tmp/asb-real-trace-smoke
```

Current `evm-io-fetch seal` writes `real_trace.data`, while this repository's loader reads numbered files. For this repository, rename or copy it to `real_trace.0.data`:

```bash
cp /tmp/asb-real-trace-smoke/real_trace.data \
  /tmp/asb-real-trace-smoke/real_trace.0.data
```

Quick smoke check for one old ASB trace epoch:

```bash
cd /home/ubuntu/sipeng/authenticated-storage-benchmarks
cargo run --release --bin asb-main -- \
  -a hot \
  --backend memory \
  --real-trace \
  --trace /tmp/asb-real-trace-smoke \
  --group-size 1 \
  --max-epoch 2 \
  --report-epoch 1 \
  --no-stat \
  --db /tmp/asb-real-trace-hot-smoke \
  --hash-algo blake3
```

`--max-epoch 2` processes one trace epoch because the current loop checks the limit before executing an epoch.

### Warmup Process

Before performance evaluation, the program warms up by inserting random values for keys in random tasks or importing initial ledger states for real traces.

For random tasks, the warmup process can be disabled with `--no-warmup`.

To share warmed-up databases between benchmark tasks, save warmup results using `--warmup-to` and load existing results with `--warmup-from`.

### Metric Data Collection

Customize metric data collection with the following options:

- `--report-epoch <epoch-number>` (default: 2): Sets the period for printing metric results to stdout.
- `--no-stat`: Disables backend statistics processing for more accurate running time measurements.
- `--stat-mem`: Periodically outputs memory usage data.
- `--pprof-report-to <report_dir>`: Enables pprof profiling and saves results to `report_dir`. If enabled, configure the report period in epochs using `--profile-epoch <epochs>`.

### Evaluation Duration

Control the evaluation duration using `--max-time <duration-in-seconds>` and `--max-epoch <max-epochs>`. The evaluation stops when either threshold is reached.

### Debugging Options

Use the following options for debugging purposes:

- `--seed <seed>`: Sets the random seed.
- `--print-root`: Prints the storage root every epoch

## Running Experiments with Memory Constraints

Our paper's experiments were conducted with a memory limit of 8GB. If you don't have a machine with exactly 8GB of memory, you'll need to limit the memory through cgroup, Docker, or some other method. Below is a solution using cgroup, **assuming you have sudo privileges on the system.**

### Install CGroup and Set Memory Limit

Firstly, you need to install cgroup on your system. On Ubuntu, you can do this using the following command:

```bash
sudo apt-get install cgroup-bin
```

Then, create a cgroup named `lvmt` with a memory limit of 8GB:

```bash
sudo cgcreate -g memory:/lvmt
sudo cgset -r memory.limit_in_bytes=$((8*1024*1024*1024)) lvmt
```

### Configure Sudo Permissions

Next, ensure that `cgclassify` and `sysctl` can be run with sudo command without requiring a password. You can achieve this by adding the following lines to your sudoers:

```bash
<your_username> ALL=NOPASSWD: /usr/bin/cgclassify
<your_username> ALL=NOPASSWD: /sbin/sysctl
```

Replace `<your_username>` with your actual username. You can edit the sudoers file using `sudo visudo`, or use `vim` as your editor by:

```bash
sudo update-alternatives --set editor /usr/bin/vim.basic
sudo visudo
```

### Create and Configure the Shell Script

Create a shell script with the following content:

```bash
#!/bin/bash

# Classify the current shell into the 'lvmt' memory cgroup
sudo cgclassify -g memory:/lvmt $$
COMMAND=$@

bash -c "$COMMAND"
# Alternatively, if you want to load your custom environment
# (e.g., defined in .zprofile) before executing the command,
# run the following line instead.
# bash -c "source ~/.zprofile && $COMMAND"
```

This script allows you to execute a task with a constrained memory limit under regular user mode rather than a superuser mode.

Make sure to give this script execute permissions:

```
chmod +x <your_script.sh>
```

### Modify the Preconfigured Run Script

Edit the `run.py` file to replace the `CGRUN_PREFIX` with the path to the script you created in the previous step, e.g., `CGRUN_PREFIX=/path/to/your_script.sh`.

This setup will ensure that your experiments run with a memory constraint of 8GB, closely replicating the conditions of the experiments in our paper.

## Evaluating LMPTs: A Special Case

Evaluating Lightweight MPTs (LMPTs) can be challenging due to the strong coupling between its authenticated storage and the RocksDB backend. Additionally, since RocksDB is a C++ library, Rust allows only one crate to depend on the same C++ library, leading to a dependency conflict when compiling LMPTs with RocksDB in this tool.

To assess LMPTs, you'll need to make manual adjustments to the `asb-backend/Cargo.toml` file. Specifically, comment out the current dependency `cfx-kvdb-rocksdb` and uncomment the dependencies for the `lmpts-backend`. Then, compile using the `asb-authdb/lmpts` feature to evaluate LMPTs. This workaround enables you to properly benchmark LMPTs without encountering dependency conflicts in Rust.

To build with the `asb-authdb/lmpts` feature, use the following command:

```
cargo build --release --features asb-authdb/lmpts
```

## References

[1] Choi, Jemin Andrew, Sidi Mohamed Beillahi, Peilun Li, Andreas Veneris, and Fan Long. "LMPTs: Eliminating Storage Bottlenecks for Processing Blockchain Transactions." In *2022 IEEE International Conference on Blockchain and Cryptocurrency (ICBC)*, pp. 1-9. IEEE, 2022.

[2] Ponnapalli, Soujanya, Aashaka Shah, Souvik Banerjee, Dahlia Malkhi, Amy Tai, Vijay Chidambaram, and Michael Wei. "RainBlock: Faster Transaction Processing in Public Blockchains." In *USENIX Annual Technical Conference*, pp. 333-347. 2021.

[3] Chenxing Li, Sidi Mohamed Beillahi, Guang Yang, Ming Wu, Wei Xu, and Fan Long. "LVMT: An Efﬁcient Authenticated Storage for Blockchain". In *USENIX Symposium on Operating Systems Design and Implementation (OSDI)*. 2023.

[4] Alin Tomescu, Robert Chen, Yiming Zheng, Ittai Abraham, Benny Pinkas, Guy Golan Gueta, and Srinivas Devadas. Towards scalable threshold cryptosystems. In Proceedings of the *2020 IEEE Symposium on Security and Privacy, pages 877–893*. IEEE, 2020.

[5] Robert Binna, Eva Zangerle, Martin Pichl, Günther Specht, and Viktor Leis. "HOT: A Height Optimized Trie Index for Main-Memory Database Systems." In *Proceedings of the 2018 International Conference on Management of Data (SIGMOD '18)*, pp. 521-534. ACM, 2018.
