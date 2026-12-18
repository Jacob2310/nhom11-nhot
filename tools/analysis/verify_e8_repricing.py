#!/usr/bin/env python3
"""E8 repricing audit spreadsheet generator (K6.1): (cAdv / cTrace - 1) * g_atk."""

import argparse
import csv
import json
import statistics
from collections import defaultdict
from pathlib import Path


def load_medians_and_commits(jsonl_paths):
    by_key = defaultdict(list)
    commits = set()
    for p in jsonl_paths:
        if not p.exists():
            continue
        for line in p.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            row = json.loads(line)
            if "commit" in row and row["commit"]:
                commits.add(row["commit"])
            by_key[row["key"]].append(float(row["value"]))
    return {k: statistics.median(v) for k, v in by_key.items() if v}, commits


def compute_rows(vals, g_atk: float, g_lim: float, label: str):
    rows = []
    for scheme, k_adv, k_tr, k_surch, k_up in [
        ("MHOT", "cMAdv", "cMTrace", "surchM", "benignGasUp"),
        ("N-HOT", "cNAdv", "cNTrace", "surchN", "benignGasUpN"),
    ]:
        c_adv = vals.get(k_adv)
        c_tr = vals.get(k_tr)
        tw = vals.get("traceWrites")
        if c_adv is None or c_tr is None:
            rows.append([label, scheme, c_adv, c_tr, g_atk, tw, k_surch, "BLOCKED_MISSING_INPUT", k_up, "BLOCKED_MISSING_INPUT"])
            continue
        ratio = c_adv / c_tr
        surch = (ratio - 1.0) * g_atk
        benign_up = (tw * surch / g_lim) if tw is not None else "BLOCKED_MISSING_E6_traceWrites"
        rows.append([
            label,
            scheme,
            f"{c_adv:.4f}",
            f"{c_tr:.4f}",
            f"{g_atk:.2f}",
            tw,
            k_surch,
            f"{surch:.2f}",
            k_up,
            f"{benign_up:.6f}" if isinstance(benign_up, float) else benign_up,
        ])
    return rows


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--e4", default="results/E4/E4.jsonl")
    parser.add_argument("--e5", default="results/E5/E5.jsonl")
    parser.add_argument("--e6", default="results/E6/E6.jsonl")
    parser.add_argument("--e3", default="results/E3/E3.jsonl")
    parser.add_argument("--g-atk", type=float, default=7750.0, help="Opcode-count g_atk (supp S3)")
    parser.add_argument("--g-lim", type=float, default=60_000_000.0)
    parser.add_argument("--out-dir", default="results/E8")
    args = parser.parse_args()

    vals, commits = load_medians_and_commits([Path(args.e4), Path(args.e5), Path(args.e6), Path(args.e3)])
    commit_str = ",".join(sorted(commits)) if commits else "unknown"
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    g_meas = vals.get("gAtkMeas")
    rows = compute_rows(vals, args.g_atk, args.g_lim, "opcode_7750")
    if g_meas is not None:
        rows.extend(compute_rows(vals, g_meas, args.g_lim, "fork_gAtkMeas"))

    csv_path = out_dir / "repricing_audit.csv"
    with csv_path.open("w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["g_atk_source", "scheme", "cAdv_ms", "cTrace_ms", "g_atk", "traceWrites", "surch_key", "surch_gas", "benign_up_key", "benignGasUp_ratio", "commit"])
        for r in rows:
            w.writerow(list(r) + [commit_str])

    md_lines = [
        f"# E8 Repricing Audit (`K6.1`, commit `{commit_str}`)",
        "",
        "Formula: `surch = (cAdv / cTrace - 1) * g_atk`, `benignGasUp = (traceWrites * surch) / 60_000_000`",
        "",
        "| Source | Scheme | cAdv (ms) | cTrace (ms) | g_atk | traceWrites | Surcharge Key | Surcharge (gas) | Benign Up Key | Benign Gas Up (ratio) |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    for r in rows:
        md_lines.append("| " + " | ".join(str(x) for x in r) + " |")
    (out_dir / "repricing_audit.md").write_text("\n".join(md_lines) + "\n", encoding="utf-8")
    (out_dir / "e8_repricing.json").write_text(
        json.dumps({"commit": commit_str, "g_atk_7750": args.g_atk, "gAtkMeas": g_meas, "rows": rows}, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"Wrote E8 audit -> {csv_path} (commit={commit_str})")


if __name__ == "__main__":
    main()
