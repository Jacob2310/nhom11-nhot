#!/usr/bin/env python3
"""Measure E3 gAtkMeas locally on an Anvil Ethereum mainnet fork (block 19000000)."""

import json
import os
import subprocess
import sys
import time
from pathlib import Path

FOUNDRY_BIN = "/home/unean/.foundry/bin"
ENV = {**os.environ, "PATH": f"{FOUNDRY_BIN}:{os.environ.get('PATH', '')}"}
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
    out_dir = proj_dir.parents[1] / "results" / "raw" / "E3"
    out_dir.mkdir(parents=True, exist_ok=True)

    run(["forge", "build"], cwd=str(proj_dir))
    print("[E3] forge build OK")

    anvil = subprocess.Popen(
        [
            f"{FOUNDRY_BIN}/anvil",
            "--fork-url",
            FORK_URL,
            "--fork-block-number",
            "19000000",
            "--port",
            "18545",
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

        # Setup 100 holders = 50 disjoint pairs (batches of 50 with --gas-limit to skip duplicate eth_estimateGas RPCs)
        setup_gas_total = 0
        for b_idx, salt_start in enumerate([0, 50]):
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

        # Attack 50 disjoint pairs = 100 cold storage writes (CREATE2 addresses derived in memory)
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
                    "0",
                    "50",
                ]
            )
        )
        g_atk_50 = int(tx50["gasUsed"], 16) if str(tx50["gasUsed"]).startswith("0x") else int(tx50["gasUsed"])
        tx_hash = tx50["transactionHash"]
        receipt = json.loads(run(["cast", "receipt", "--rpc-url", RPC_URL, "--json", tx_hash]))
        writes = 100
        g_atk_meas = g_atk_50 / writes

        tx50_b = json.loads(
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
                    "0",
                    "50",
                ]
            )
        )
        g_atk_50_b = int(tx50_b["gasUsed"], 16) if str(tx50_b["gasUsed"]).startswith("0x") else int(tx50_b["gasUsed"])

        result = {
            "fork_block": 19000000,
            "token": "WETH9 (0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2)",
            "contract": addr,
            "setup_holders": 100,
            "setup_gas_total": setup_gas_total,
            "setup_gas_per_holder": round(setup_gas_total / 100.0, 2),
            "attack_pairs": 50,
            "attack_writes": writes,
            "attack_tx_gas_used": g_atk_50,
            "attack_tx_gas_used_repeat": g_atk_50_b,
            "gAtkMeas": round(g_atk_meas, 2),
            "gAtkMeas_repeat": round(g_atk_50_b / writes, 2),
            "tx_hash": tx_hash,
            "receipt_status": receipt.get("status"),
        }
        (out_dir / "e3_fork_gas.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        print(f"[E3] gAtkMeas = {g_atk_meas:.2f} gas/write (repeat={g_atk_50_b / writes:.2f}, total {g_atk_50} gas / {writes} writes)", flush=True)
        if not (6500.0 <= g_atk_meas <= 9500.0):
            print(f"FAIL: gAtkMeas={g_atk_meas} outside [6500, 9500]", file=sys.stderr)
            sys.exit(2)
    finally:
        anvil.terminate()
        try:
            anvil.wait(timeout=5)
        except subprocess.TimeoutExpired:
            anvil.kill()


if __name__ == "__main__":
    main()
