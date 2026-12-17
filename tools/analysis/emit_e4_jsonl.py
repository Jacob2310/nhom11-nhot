#!/usr/bin/env python3
"""Validate E4 invariants (K4.3, K4.6, K4.7, K4.10, C7) and emit E4 JSONL + bootstrap CIs (K5.2)."""

import argparse
import json
import statistics
import subprocess
import sys
from pathlib import Path
from typing import Dict, List

import numpy as np


def git_short_commit(repo_dir: Path) -> str:
    return (
        subprocess.check_output(["git", "-C", str(repo_dir), "rev-parse", "--short", "HEAD"])
        .decode("utf-8")
        .strip()
    )


def iqr_ratio(vals: List[float]) -> float:
    arr = np.array(vals, dtype=float)
    med = float(np.median(arr))
    q75, q25 = np.percentile(arr, [75, 25])
    return float((q75 - q25) / med) if med != 0 else 0.0


def bootstrap_ci_half_rel(vals: List[float], n_boot: int = 10_000, seed: int = 2026) -> float:
    rng = np.random.default_rng(seed)
    arr = np.array(vals, dtype=float)
    n = len(arr)
    idx = rng.integers(0, n, size=(n_boot, n))
    boot_meds = np.median(arr[idx], axis=1)
    lo, hi = np.percentile(boot_meds, [2.5, 97.5])
    med = float(np.median(arr))
    return float((hi - lo) / (2.0 * med)) if med != 0 else 0.0


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--rounds-jsonl", default="results/raw/E4/e4_rounds_summary.jsonl")
    parser.add_argument("--setup-json", default="results/raw/E4/setup_and_dirty.json")
    parser.add_argument("--e1-json", default="results/raw/E1/e1_hot_k32_10m.json")
    parser.add_argument("--linearity-json", default=None)
    parser.add_argument("--stillfull-json", default=None)
    parser.add_argument("--fig5-json", default=None)
    parser.add_argument("--pi-full-field", default="piFull_strict", choices=["piFull_strict", "piFull_any_fill", "hist_key_weighted_m31"])
    parser.add_argument("--allow-measured-pi-full", action="store_true")
    parser.add_argument("--allow-wsl2-jitter", action="store_true")
    parser.add_argument("--wa-override-jsonl", default=None, help="Optional long-window WA JSONL to populate wa* keys")
    parser.add_argument("--native-compare-e4", default=None, help="Optional WSL2 E4.jsonl path to compute nativeDev against")
    parser.add_argument("--native-compare-e5", default=None, help="Optional WSL2 E5.jsonl path to include N-HOT in nativeDev")
    parser.add_argument("--native-e5", default=None, help="Optional freshly emitted native E5.jsonl path for nativeDev")
    parser.add_argument("--native-report-json", default=None, help="Optional output path for structured native vs WSL2 report")
    parser.add_argument("--output", default="results/E4/E4.jsonl")
    parser.add_argument("--machine", default="ryzen7-h260-wsl2")
    parser.add_argument("--commit", default=None)
    args = parser.parse_args()

    e1 = json.loads(Path(args.e1_json).read_text(encoding="utf-8"))
    setup = json.loads(Path(args.setup_json).read_text(encoding="utf-8"))
    rows = [json.loads(line) for line in Path(args.rounds_jsonl).read_text(encoding="utf-8").splitlines() if line.strip()]

    raw_commits = {str(e1.get("commit", "")), str(setup.get("commit", ""))}
    for r in rows:
        raw_commits.add(str(r.get("commit", "")))

    wa_override_grouped: Dict[tuple, List[float]] = {}
    if args.wa_override_jsonl and Path(args.wa_override_jsonl).exists():
        for line in Path(args.wa_override_jsonl).read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            wr = json.loads(line)
            raw_commits.add(str(wr.get("commit", "")))
            wa_override_grouped.setdefault((wr["scheme"], wr["workload"]), []).append(float(wr["wa"]))

    lin = None
    if args.linearity_json and Path(args.linearity_json).exists():
        lin = json.loads(Path(args.linearity_json).read_text(encoding="utf-8"))
        raw_commits.add(str(lin.get("commit", "")))
    sf = None
    if args.stillfull_json and Path(args.stillfull_json).exists():
        sf = json.loads(Path(args.stillfull_json).read_text(encoding="utf-8"))
        raw_commits.add(str(sf.get("commit", "")))
    f5 = None
    if args.fig5_json and Path(args.fig5_json).exists():
        f5 = json.loads(Path(args.fig5_json).read_text(encoding="utf-8"))
        raw_commits.add(str(f5.get("commit", "")))

    if "" in raw_commits or any("-dirty" in c for c in raw_commits) or len(raw_commits) != 1:
        print(f"E4 PROVENANCE FAIL: commits={sorted(raw_commits)}", file=sys.stderr)
        sys.exit(2)
    commit = next(iter(raw_commits))
    if args.commit and args.commit != commit:
        print(f"E4 PROVENANCE FAIL: --commit={args.commit} != raw commit={commit}", file=sys.stderr)
        sys.exit(2)

    errors = []
    setup_full = float(setup["setupFull"])
    if not (0.8 <= setup_full <= 1.0):
        errors.append(f"K4.3 FAIL: setupFull={setup_full} not in [0.8, 1.0]")

    d1, d2, d3 = int(setup["dirtyLOne"]), int(setup["dirtyLTwo"]), int(setup["dirtyLThree"])
    n3 = int(e1["n_by_height"][2]) if len(e1["n_by_height"]) >= 3 else 0
    if d1 != 7741 or d2 != 7741 or d3 > n3:
        errors.append(f"K4.6 FAIL: dirty=({d1},{d2},{d3}) expected (7741, 7741, <= {n3})")

    pi_full = float(e1[args.pi_full_field])
    if not (0.05 <= pi_full <= 0.5) and not args.allow_measured_pi_full:
        errors.append(f"K4.7 FAIL: piFull={pi_full:.6f} not in [0.05, 0.5]")

    grouped: Dict[tuple, List[dict]] = {}
    for r in rows:
        grouped.setdefault((r["scheme"], r["workload"]), []).append(r)

    key_map = {
        ("mpt", "uniform"): ("bPUni", "hPUni", "cPUni", "waPUni"),
        ("mpt", "attack"): ("bPAdv", "hPAdv", "cPAdv", "waPAdv"),
        ("mhot", "uniform"): ("bMUni", "hMUni", "cMUni", "waMUni"),
        ("mhot", "attack"): ("bMAdv", "hMAdv", "cMAdv", "waMAdv"),
        ("mpt", "trace"): ("bPTrace", "hPTrace", "cPTrace", "waPTrace"),
        ("mhot", "trace"): ("bMTrace", "hMTrace", "cMTrace", "waMTrace"),
    }

    records = []
    iqr_max = 0.0
    for (scheme, wk), grp in sorted(grouped.items()):
        grp.sort(key=lambda x: x["round"])
        kb, kh, kc, kwa = key_map[(scheme, wk)]
        for field, kname in [("bytes_per_write", kb), ("perms_per_write", kh), ("commit_ms", kc), ("wa", kwa)]:
            if field == "wa" and (scheme, wk) in wa_override_grouped:
                vals = list(wa_override_grouped[(scheme, wk)])
                src_pairs = [(idx + 1, v) for idx, v in enumerate(vals)]
            else:
                vals = [float(x[field]) for x in grp]
                src_pairs = [(int(x["round"]), float(x[field])) for x in grp]
            if field == "wa" and any(v < 1.0 for v in vals):
                errors.append(f"VD-02 FAIL: {kname} has WA < 1.0: {vals}")
            med = statistics.median(vals)
            iqr_r = iqr_ratio(vals)
            iqr_max = max(iqr_max, iqr_r)
            if iqr_r > 0.10:
                if args.allow_wsl2_jitter and field == "commit_ms":
                    print(f"WARN_K4.10 WSL2_JITTER: {kname} IQR/median = {iqr_r:.4f} > 0.10 (wall-clock WSL2 jitter)", file=sys.stderr)
                else:
                    errors.append(f"K4.10 FAIL: {kname} IQR/median = {iqr_r:.4f} > 0.10")
            elif iqr_r > 0.05:
                msg = f"K4.10 WSL2_JITTER: {kname} IQR/median = {iqr_r:.4f} in (0.05, 0.10]"
                if args.allow_wsl2_jitter and field in ("commit_ms", "wa"):
                    print(f"WARN_{msg}", file=sys.stderr)
                else:
                    errors.append(f"K4.10 FAIL: {kname} IQR/median = {iqr_r:.4f} > 0.05")
            if kname == "bMAdv" and med > 10_171:
                errors.append(f"K4.10 FAIL: bMAdv median={med:.2f} > 10,171 (Theorem 1 bound)")
            if kname == "hMAdv" and med > 71:
                errors.append(f"K4.10 FAIL: hMAdv median={med:.2f} > 71 (Theorem 1 bound)")

            for run_id, v in src_pairs:
                records.append(
                    {
                        "key": kname,
                        "value": round(v, 4),
                        "commit": commit,
                        "machine": args.machine,
                        "run": run_id,
                        "exp": "E4",
                        "note": f"k=32, 10M keys, {scheme} {wk}",
                    }
                )
                # C7 alias mapping for MHOT attack -> ablation baseline & k=32 sensitivity
                if kname in ("bMAdv", "hMAdv", "cMAdv"):
                    aliases = {
                        "bMAdv": ["abBaseB", "skMThirtytwo"],
                        "hMAdv": ["abBaseP"],
                        "cMAdv": ["abBaseC"],
                    }[kname]
                    for ak in aliases:
                        records.append(
                            {
                                "key": ak,
                                "value": round(v, 4),
                                "commit": commit,
                                "machine": args.machine,
                                "run": run_id,
                                "exp": "E4",
                                "note": f"C7 alias of {kname}",
                            }
                        )

    # Single-value E4 structural/stat keys
    for kname, val in [
        ("setupFull", round(setup_full, 6)),
        ("dirtyLOne", d1),
        ("dirtyLTwo", d2),
        ("dirtyLThree", d3),
        ("piFull", round(pi_full, 6)),
        ("iqrMax", round(iqr_max, 6)),
    ]:
        records.append(
            {
                "key": kname,
                "value": val,
                "commit": commit,
                "machine": args.machine,
                "run": 1,
                "exp": "E4",
                "note": "E4 structure/stat invariant",
            }
        )

    # K5.2 Bootstrap 95% CI (10,000 resamples, seed=2026)
    for scheme, prefix in [("mpt", "ciP"), ("mhot", "ciM")]:
        for field, suffix in [("bytes_per_write", "B"), ("commit_ms", "C"), ("perms_per_write", "P"), ("wa", "W")]:
            ci_vals = []
            for (s, wk), grp in grouped.items():
                if s == scheme:
                    if field == "wa" and (s, wk) in wa_override_grouped:
                        vals = list(wa_override_grouped[(s, wk)])
                    else:
                        vals = [float(x[field]) for x in sorted(grp, key=lambda r: r["round"])]
                    ci_vals.append(bootstrap_ci_half_rel(vals, n_boot=10_000, seed=2026))
            if ci_vals:
                records.append(
                    {
                        "key": f"{prefix}{suffix}",
                        "value": round(max(ci_vals), 6),
                        "commit": commit,
                        "machine": args.machine,
                        "run": 1,
                        "exp": "E4",
                        "note": "95% bootstrap CI half-width/median (10000 resamples, seed=2026)",
                    }
                )

    if lin is not None:
        records.append(
            {
                "key": "linDev",
                "value": round(float(lin["linDev"]), 6),
                "commit": commit,
                "machine": args.machine,
                "run": 1,
                "exp": "E4",
                "note": "Max relative deviation from linear across 0.5x/1x/2x writes",
            }
        )

    if sf is not None:
        sf_val = float(sf["stillFull"])
        if not (0.5 <= sf_val <= 1.0):
            print(f"WARN_EXPECTATION K4.9: stillFull={sf_val:.6f} not in [0.5, 1.0]", file=sys.stderr)
        records.append(
            {
                "key": "stillFull",
                "value": round(sf_val, 6),
                "commit": commit,
                "machine": args.machine,
                "run": 1,
                "exp": "E4",
                "note": "Targeted bottom nodes still full after 100 interleaved trace blocks",
            }
        )

    if f5 is not None:
        for ksrc, kdst in [
            ("hitBenign", "hitBenignM"),
            ("hitAttack", "hitAttackM"),
            ("pNineNineBenign", "pNineNineBenignM"),
            ("pNineNineAttack", "pNineNineAttackM"),
        ]:
            runs = f5.get(f"{ksrc}_runs") or [f5[ksrc]]
            for r_idx, v in enumerate(runs, 1):
                records.append(
                    {
                        "key": kdst,
                        "value": round(float(v), 6),
                        "commit": commit,
                        "machine": args.machine,
                        "run": r_idx,
                        "exp": "E4",
                        "note": f"Fig 5 MHOT LRU cache measurement (node_cap={f5.get('node_cap')})",
                    }
                )

    if args.native_compare_e4 and Path(args.native_compare_e4).exists():
        def load_medians_map(path: Path) -> Dict[str, float]:
            by_k: Dict[str, List[float]] = {}
            for l in path.read_text(encoding="utf-8").splitlines():
                if not l.strip():
                    continue
                r = json.loads(l)
                val = r.get("value")
                if isinstance(val, (int, float)):
                    by_k.setdefault(r["key"], []).append(float(val))
            return {k: statistics.median(v) for k, v in by_k.items() if v}

        w_meds = load_medians_map(Path(args.native_compare_e4))
        n_by_k: Dict[str, List[float]] = {}
        for r in records:
            if isinstance(r.get("value"), (int, float)):
                n_by_k.setdefault(r["key"], []).append(float(r["value"]))
        n_meds = {k: statistics.median(v) for k, v in n_by_k.items() if v}

        e4_table2_keys = [
            "bPTrace", "bPUni", "bPAdv", "hPTrace", "hPUni", "hPAdv", "cPTrace", "cPUni", "cPAdv",
            "bMTrace", "bMUni", "bMAdv", "hMTrace", "hMUni", "hMAdv", "cMTrace", "cMUni", "cMAdv",
        ]
        e5_table2_keys = [
            "bNTrace", "bNUni", "bNAdv", "hNTrace", "hNUni", "hNAdv", "cNTrace", "cNUni", "cNAdv",
        ]
        allowed_keys = list(e4_table2_keys)
        has_e5 = bool(
            args.native_compare_e5
            and args.native_e5
            and Path(args.native_compare_e5).exists()
            and Path(args.native_e5).exists()
        )
        if has_e5:
            w_meds.update(load_medians_map(Path(args.native_compare_e5)))
            n_meds.update(load_medians_map(Path(args.native_e5)))
            allowed_keys.extend(e5_table2_keys)

        metric_devs = []
        for k in allowed_keys:
            wm = w_meds.get(k)
            nm = n_meds.get(k)
            if wm is not None and nm is not None and wm > 0:
                metric_devs.append({
                    "key": k,
                    "wsl2": round(wm, 6),
                    "native": round(nm, 6),
                    "rel_dev": round(abs(nm - wm) / wm, 6),
                })

        ratio_specs = [
            ("bPAdv/bPTrace", "bPAdv", "bPTrace"),
            ("hPAdv/hPTrace", "hPAdv", "hPTrace"),
            ("cPAdv/cPTrace", "cPAdv", "cPTrace"),
            ("bMAdv/bMTrace", "bMAdv", "bMTrace"),
            ("hMAdv/hMTrace", "hMAdv", "hMTrace"),
            ("cMAdv/cMTrace", "cMAdv", "cMTrace"),
        ]
        if has_e5:
            ratio_specs.extend([
                ("bNAdv/bNTrace", "bNAdv", "bNTrace"),
                ("hNAdv/hNTrace", "hNAdv", "hNTrace"),
                ("cNAdv/cNTrace", "cNAdv", "cNTrace"),
                ("bMAdv/bNAdv", "bMAdv", "bNAdv"),
                ("hMAdv/hNAdv", "hMAdv", "hNAdv"),
                ("cMAdv/cNAdv", "cMAdv", "cNAdv"),
                ("cPAdv/cNAdv", "cPAdv", "cNAdv"),
            ])

        ratio_devs = []
        for rname, num_k, den_k in ratio_specs:
            wn, wd = w_meds.get(num_k), w_meds.get(den_k)
            nn, nd = n_meds.get(num_k), n_meds.get(den_k)
            if wn and wd and nn and nd and wd > 0 and nd > 0:
                wr = wn / wd
                nr = nn / nd
                if wr > 0:
                    ratio_devs.append({
                        "ratio": rname,
                        "wsl2": round(wr, 6),
                        "native": round(nr, 6),
                        "rel_dev": round(abs(nr - wr) / wr, 6),
                    })

        if ratio_devs or metric_devs:
            native_dev = max([d["rel_dev"] for d in ratio_devs]) if ratio_devs else max([d["rel_dev"] for d in metric_devs])
            records.append(
                {
                    "key": "nativeDev",
                    "value": round(native_dev, 6),
                    "commit": commit,
                    "machine": args.machine,
                    "run": 1,
                    "exp": "E4",
                    "note": "Max relative deviation across Table 2 headline ratios, native Ubuntu vs WSL2",
                }
            )
            if args.native_report_json:
                rep_p = Path(args.native_report_json)
                rep_p.parent.mkdir(parents=True, exist_ok=True)
                rep_p.write_text(
                    json.dumps(
                        {
                            "commit": commit,
                            "machine": args.machine,
                            "includes_e5_nhot": has_e5,
                            "nativeDev": round(native_dev, 6),
                            "max_metric_dev": round(max((d["rel_dev"] for d in metric_devs), default=0.0), 6),
                            "ratio_devs": sorted(ratio_devs, key=lambda x: -x["rel_dev"]),
                            "metric_devs": sorted(metric_devs, key=lambda x: -x["rel_dev"]),
                        },
                        indent=2,
                    )
                    + "\n",
                    encoding="utf-8",
                )

    if errors:
        for e in errors:
            print(e, file=sys.stderr)
        sys.exit(2)

    out_path = Path(args.output)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text("\n".join(json.dumps(r) for r in records) + "\n", encoding="utf-8")
    print(f"E4 invariants PASS. Wrote {len(records)} records -> {out_path}")


if __name__ == "__main__":
    main()
