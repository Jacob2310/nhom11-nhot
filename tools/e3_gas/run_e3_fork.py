#!/usr/bin/env python3
"""Measure E3 gAtkMeas locally on an Anvil Ethereum mainnet fork (block 19000000)."""

import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
import time
import urllib.request
from collections import defaultdict
from pathlib import Path

ENV = {**os.environ, "PATH": f"{Path.home() / '.foundry' / 'bin'}:{os.environ.get('PATH', '')}"}
ANVIL_BIN = shutil.which("anvil", path=ENV["PATH"])
RPC_URL = "http://127.0.0.1:18545"
FORK_URL = "https://eth.drpc.org"
# Anvil account #0 default private key (local test key only)
ANVIL_PK = "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80"


def run(cmd, cwd=None):
    p = subprocess.run(cmd, cwd=cwd, env=ENV, text=True, capture_output=True)
    if p.returncode != 0:
        raise RuntimeError(f"Command failed: {' '.join(cmd)}\nSTDOUT:\n{p.stdout}\nSTDERR:\n{p.stderr}")
    return p.stdout.strip()


def main():
    proj_dir = Path(__file__).resolve().parent
    ap = argparse.ArgumentParser()
    ap.add_argument("--out-dir", default=str(proj_dir.parents[1] / "results" / "raw" / "E3"))
    ap.add_argument("--fork-url", default=FORK_URL)
    ap.add_argument("--port", type=int, default=18545)
    ap.add_argument("--commit", default=None)
    args = ap.parse_args()

    if not ANVIL_BIN or not shutil.which("forge", path=ENV["PATH"]) or not shutil.which("cast", path=ENV["PATH"]):
        raise RuntimeError(f"Foundry binaries (anvil/forge/cast) not found in PATH={ENV['PATH']}")

    global RPC_URL
    RPC_URL = f"http://127.0.0.1:{args.port}"
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    run(["forge", "build"], cwd=str(proj_dir))
    print("[E3] forge build OK")

    anvil = subprocess.Popen(
        [
            ANVIL_BIN,
            "--fork-url",
            args.fork_url,
            "--fork-block-number",
            "19000000",
            "--port",
            str(args.port),
            "--steps-tracing",
            "--compute-units-per-second",
            "25",
            "--retries",
            "20",
            "--timeout",
            "60000",
            "--silent",
        ],
        env=ENV,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )
    try:
        for _ in range(60):
            if anvil.poll() is not None:
                stderr = anvil.stderr.read().decode("utf-8", errors="replace") if anvil.stderr else ""
                raise RuntimeError(f"Anvil exited early ({anvil.returncode}): {stderr}")
            try:
                bn = run(["cast", "block-number", "--rpc-url", RPC_URL])
                print(f"[E3] anvil fork ready at block {bn}", flush=True)
                break
            except Exception:
                time.sleep(0.5)
        else:
            stderr = anvil.stderr.read().decode("utf-8", errors="replace") if anvil.stderr else ""
            raise RuntimeError(f"Anvil failed to start: {stderr}")

        deploy_out = json.loads(
            run(
                [
                    "forge",
                    "create",
                    "--rpc-url",
                    RPC_URL,
                    "--private-key",
                    ANVIL_PK,
                    "--broadcast",
                    "--json",
                    "src/AttackE3.sol:AttackE3",
                ],
                cwd=str(proj_dir),
            )
        )
        addr = deploy_out["deployedTo"]
        print(f"[E3] Deployed AttackE3 at {addr}")

        # Setup 1,000 holders = 500 disjoint pairs (batches of 50 with --gas-limit to skip duplicate eth_estimateGas RPCs)
        setup_gas_total = 0
        for b_idx, salt_start in enumerate(range(0, 1000, 50)):
            val = "1000000000000000000wei" if b_idx == 0 else "0wei"
            tx_json = json.loads(
                run(
                    [
                        "cast",
                        "send",
                        "--rpc-url",
                        RPC_URL,
                        "--private-key",
                        ANVIL_PK,
                        "--gas-limit",
                        "8000000",
                        "--timeout",
                        "180",
                        "--value",
                        val,
                        "--json",
                        addr,
                        "setupHolders(uint256,uint256)",
                        str(salt_start),
                        "50",
                    ]
                )
            )
            g = int(tx_json["gasUsed"], 16) if str(tx_json["gasUsed"]).startswith("0x") else int(tx_json["gasUsed"])
            setup_gas_total += g
            print(f"[E3] setupHolders({salt_start}, 50) gasUsed={g} ({g / 50:.1f} gas/holder)", flush=True)

        # Attack 10 independent rounds of 50 disjoint pairs = 100 cold storage writes/round
        writes = 100
        tx_hashes = []
        g_atk_runs = []
        g_atk_totals = []
        for r_idx in range(10):
            salt_base = r_idx * 100
            tx50 = json.loads(
                run(
                    [
                        "cast",
                        "send",
                        "--rpc-url",
                        RPC_URL,
                        "--private-key",
                        ANVIL_PK,
                        "--gas-limit",
                        "5000000",
                        "--timeout",
                        "180",
                        "--json",
                        addr,
                        "attackBatchCreate2(uint256,uint256)",
                        str(salt_base),
                        "50",
                    ]
                )
            )
            g_tot = int(tx50["gasUsed"], 16) if str(tx50["gasUsed"]).startswith("0x") else int(tx50["gasUsed"])
            g_atk_totals.append(g_tot)
            g_atk_runs.append(round(g_tot / writes, 2))
            tx_hashes.append(tx50["transactionHash"])
            print(f"[E3 round {r_idx + 1}/10] gasUsed={g_tot} -> {g_tot / writes:.2f} gas/write", flush=True)

        tx_hash = tx_hashes[0]
        receipt = json.loads(run(["cast", "receipt", "--rpc-url", RPC_URL, "--json", tx_hash]))
        g_atk_meas = statistics.median(g_atk_runs)

        # Opcode breakdown on tx_hashes[0] via Anvil debug_traceTransaction (plus cast run --trace log)
        req_body = json.dumps({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "debug_traceTransaction",
            "params": [tx_hash, {"disableStorage": True, "disableStack": True, "disableMemory": True}],
        }).encode("utf-8")
        req = urllib.request.Request(RPC_URL, data=req_body, headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=60) as resp:
            trace_resp = json.loads(resp.read().decode("utf-8"))
        logs = trace_resp.get("result", {}).get("structLogs", [])
        op_counts = defaultdict(int)
        op_gas = defaultdict(int)
        for step in logs:
            op = step.get("op", "UNKNOWN")
            op_counts[op] += 1
            op_gas[op] += int(step.get("gasCost", 0))
        cat_gas = defaultdict(int)
        for op, gc in op_gas.items():
            if op == "SSTORE":
                cat = "SSTORE"
            elif op == "SLOAD":
                cat = "SLOAD"
            elif op in ("CREATE", "CREATE2"):
                cat = "CREATE2"
            elif op in ("CALL", "STATICCALL", "DELEGATECALL", "CALLCODE"):
                cat = "CALL_DISPATCH"
            elif op in ("SHA3", "KECCAK256"):
                cat = "KECCAK256"
            else:
                cat = "STACK_MEM_ALU"
            cat_gas[cat] += gc
        total_exec_gas = sum(cat_gas.values())
        intrinsic_rem = g_atk_totals[0] - total_exec_gas
        op_breakdown = {
            "tx_hash": tx_hash,
            "attack_writes": writes,
            "tx_gas_used": g_atk_totals[0],
            "exec_opcode_gas_total": total_exec_gas,
            "intrinsic_and_calldata_remainder": intrinsic_rem,
            "per_write_gas_breakdown": {k: round(v / writes, 2) for k, v in sorted(cat_gas.items(), key=lambda kv: -kv[1])},
            "top_opcodes": [
                {"op": op, "count": op_counts[op], "gas": op_gas[op], "gas_per_write": round(op_gas[op] / writes, 2)}
                for op in sorted(op_gas, key=lambda o: -op_gas[o])[:15]
            ],
            "supp_s3_baseline": 7750.0,
            "measured_gAtkMeas": round(g_atk_meas, 2),
        }
        (out_dir / "e3_opcode_breakdown.json").write_text(json.dumps(op_breakdown, indent=2) + "\n", encoding="utf-8")
        md = [
            f"# E3 Opcode Breakdown (`tx={tx_hash}`)",
            "",
            f"- Total `gasUsed` (100 cold writes / 50 pairs): `{g_atk_totals[0]}` -> `{g_atk_totals[0] / writes:.2f}` gas/write (median over 10 batches: `{g_atk_meas:.2f}` vs `supp S3` `7750`)",
            f"- Executed opcode gas: `{total_exec_gas}`, intrinsic/overhead diff: `{intrinsic_rem}`",
            "",
            "| Category | Total gas (100 writes) | Gas / write |",
            "|---|---|---|",
        ]
        for cat, gv in sorted(cat_gas.items(), key=lambda kv: -kv[1]):
            md.append(f"| `{cat}` | {gv} | {gv / writes:.2f} |")
        (out_dir / "e3_opcode_breakdown.md").write_text("\n".join(md) + "\n", encoding="utf-8")

        commit = args.commit or (
            subprocess.check_output(["git", "-C", str(proj_dir.parents[1]), "rev-parse", "--short", "HEAD"])
            .decode("utf-8")
            .strip()
        )
        result = {
            "commit": commit,
            "fork_block": 19000000,
            "token": "WETH9 (0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2)",
            "contract": addr,
            "setup_holders": 1000,
            "setup_gas_total": setup_gas_total,
            "setup_gas_per_holder": round(setup_gas_total / 1000.0, 2),
            "attack_pairs_per_round": 50,
            "attack_writes_per_round": writes,
            "rounds": 10,
            "attack_tx_gas_totals": g_atk_totals,
            "gAtkMeas_runs": g_atk_runs,
            "gAtkMeas": round(g_atk_meas, 2),
            "tx_hashes": tx_hashes,
            "receipt_status": receipt.get("status"),
        }
        (out_dir / "e3_fork_gas.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        print(f"[E3] gAtkMeas = {g_atk_meas:.2f} gas/write (runs={g_atk_runs})", flush=True)
        if not (6500.0 <= g_atk_meas <= 9500.0):
            print(f"WARN_EXPECTATION: gAtkMeas={g_atk_meas} outside [6500, 9500]", file=sys.stderr)
    finally:
        anvil.terminate()
        try:
            anvil.wait(timeout=5)
        except subprocess.TimeoutExpired:
            anvil.kill()


if __name__ == "__main__":
    main()
