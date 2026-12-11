#!/usr/bin/env python3
"""Validate E1 trie structure invariants (K2.4, K2.5) and emit results/E1/E1.jsonl."""

import argparse
import csv
import json
import subprocess
import sys
from pathlib import Path


def git_short_commit(repo_dir: Path) -> str:
    return (
        subprocess.check_output(["git", "-C", str(repo_dir), "rev-parse", "--short", "HEAD"])
        .decode("utf-8")
        .strip()
    )


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", default="results/raw/E1/e1_hot_k32_10m.json")
    parser.add_argument("--levels-csv", default="results/raw/E1/e1_level_comparison.csv")
    parser.add_argument("--output", default="results/E1/E1.jsonl")
    parser.add_argument("--machine", default="ryzen7-h260-wsl2")
    parser.add_argument("--commit", default=None)
    args = parser.parse_args()

    repo_dir = Path(__file__).resolve().parents[2]
    data = json.loads(Path(args.input).read_text(encoding="utf-8"))
    raw_commit = data.get("commit", "")
    if not raw_commit or "-dirty" in raw_commit:
        print(f"E1 FAIL: missing or dirty raw commit '{raw_commit}' in {args.input}", file=sys.stderr)
        sys.exit(2)
    if args.commit and args.commit != raw_commit:
        print(f"E1 FAIL: --commit={args.commit} mismatches raw commit={raw_commit}", file=sys.stderr)
        sys.exit(2)
    commit = raw_commit

    occ_keys = ["occA", "occB", "occC", "occD", "occE", "occF", "occG"]
    occ_sum = sum(float(data[k]) for k in occ_keys)

    errors = []
    # K2.4 invariant
    if abs(occ_sum - 1.0) > 0.001:
        errors.append(f"K2.4 FAIL: sum(occA..occG) = {occ_sum:.6f} not within 1.0 +- 0.001")
    if abs(float(data["histFull"]) - float(data["occF"])) > 1e-6:
        errors.append(f"K2.4 FAIL: histFull ({data['histFull']}) != occF ({data['occF']})")

    # K2.5 invariants
    h_meas = int(data["hMeas"])
    if h_meas not in (5, 6, 7):
        errors.append(f"K2.5 FAIL: hMeas = {h_meas} not in {{5, 6, 7}}")

    with Path(args.levels_csv).open(newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            lvl = int(row["level"])
            meas = int(row["measured_nodes"])
            theo = int(row["theory_nodes"])
            rel = abs(meas - theo) / theo
            if rel > 0.20:
                errors.append(
                    f"K2.5 FAIL: level {lvl} node count {meas} vs theory {theo} deviates by {rel*100:.2f}% (> 20%)"
                )

    if errors:
        for e in errors:
            print(e, file=sys.stderr)
        sys.exit(2)

    keys = ["hMeas", "phiMeas", "histFull"] + occ_keys
    records = []
    for k in keys:
        val = int(data[k]) if k == "hMeas" else round(float(data[k]), 6)
        records.append(
            {
                "key": k,
                "value": val,
                "commit": commit,
                "machine": args.machine,
                "run": 1,
                "exp": "E1",
                "note": f"HOT k=32 10M keys Keccak-256 walk (n_by_height={data['n_by_height']})",
            }
        )

    out_path = Path(args.output)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text("\n".join(json.dumps(r) for r in records) + "\n", encoding="utf-8")
    print(f"E1 invariants PASS. Wrote {len(records)} records -> {out_path}")


if __name__ == "__main__":
    main()
