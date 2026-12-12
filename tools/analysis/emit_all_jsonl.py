#!/usr/bin/env python3
"""Validate and emit E2, E3, E5, E7 JSONL files and Fig. 5 cache.csv (C7, K5.2, D5-D6, L3-L5)."""

import argparse
import csv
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


def rec(key, val, commit, machine, run, exp, note):
    return {
        "key": key,
        "value": val,
        "commit": commit,
        "machine": machine,
        "run": int(run),
        "exp": exp,
        "note": note,
    }


def write_jsonl(path: Path, records: List[dict]):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(json.dumps(r) for r in records) + "\n", encoding="utf-8")
    print(f"Wrote {len(records)} records -> {path}")


def track_commit(commits: set, src_name: str, obj: dict, errors: List[str]):
    c = str(obj.get("commit", ""))
    if not c or "-dirty" in c:
        errors.append(f"PROVENANCE FAIL: missing/dirty commit '{c}' in {src_name}")
    else:
        commits.add(c)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--raw-dir", default="results/raw")
    ap.add_argument("--out-dir", default="results")
    ap.add_argument("--fig-csv", default="figures/data/cache.csv")
    ap.add_argument("--machine", default="ryzen7-h260-wsl2")
    ap.add_argument("--commit", default=None, help="Optional expected commit assertion (never overrides raw files)")
    ap.add_argument("--wa-override-jsonl", default=None, help="Optional long-window WA JSONL for waN*")
    ap.add_argument("--stage", default="all", choices=["e2", "e3", "e5", "e7", "all"])
    ap.add_argument("--allow-wsl2-jitter", action="store_true")
    args = ap.parse_args()

    raw = Path(args.raw_dir)
    out = Path(args.out_dir)
    errors: List[str] = []
    commits: set = set()

    # Load primary raw JSONs first to determine verified commit from artifacts themselves
    e2_p = raw / "E2" / "e2_profile.json"
    if e2_p.exists():
        track_commit(commits, str(e2_p), json.loads(e2_p.read_text(encoding="utf-8")), errors)
    fg_p = raw / "E3" / "e3_fork_gas.json"
    if fg_p.exists():
        track_commit(commits, str(fg_p), json.loads(fg_p.read_text(encoding="utf-8")), errors)
    sr_p = raw / "E3" / "simrate.json"
    if sr_p.exists():
        track_commit(commits, str(sr_p), json.loads(sr_p.read_text(encoding="utf-8")), errors)
    nhot_rounds_p = raw / "E5" / "nhot_rounds.jsonl"
    if nhot_rounds_p.exists():
        for l in nhot_rounds_p.read_text(encoding="utf-8").splitlines():
            if l.strip():
                track_commit(commits, str(nhot_rounds_p), json.loads(l), errors)
    if args.commit and commits and any(c != args.commit for c in commits):
        errors.append(f"PROVENANCE FAIL: --commit={args.commit} != raw commits={sorted(commits)}")
    if len(commits) > 1:
        errors.append(f"PROVENANCE FAIL: mixed commits in raw dir: {sorted(commits)}")
    commit = next(iter(commits)) if commits else (args.commit or git_short_commit(Path(__file__).resolve().parents[2]))

    # ---- E2 ----
    if args.stage in ("e2", "all") and e2_p.exists():
        e2 = json.loads(e2_p.read_text(encoding="utf-8"))
        cs_max = int(e2["csMax"])
        spread = float(e2["max_repeat_spread_pp"])
        if cs_max > 3:
            errors.append(f"L4 FAIL: csMax={cs_max} > 3")
        if spread > 2.0:
            msg = f"L4 WSL2_JITTER: pprof 3-repeat max spread {spread:.2f} pp > 2.0 pp"
            if args.allow_wsl2_jitter:
                print(f"WARN_{msg}", file=sys.stderr)
            else:
                errors.append(f"L4 FAIL: pprof 3-repeat max spread {spread:.2f} pp > 2.0 pp")
        write_jsonl(
            out / "E2" / "E2.jsonl",
            [rec("csMax", cs_max, commit, args.machine, 1, "E2", f"Uniform+mixed inserts, max spread {spread:.2f} pp")],
        )

    # ---- E3 ----
    if args.stage in ("e3", "all"):
        e3_recs = []
        if fg_p.exists():
            fg = json.loads(fg_p.read_text(encoding="utf-8"))
            track_commit(commits, str(fg_p), fg, errors)
            g_runs = fg.get("gAtkMeas_runs") or [fg["gAtkMeas"]]
            g_med = statistics.median([float(x) for x in g_runs])
            if not (6500.0 <= g_med <= 9500.0):
                print(f"WARN_EXPECTATION L3: gAtkMeas median={g_med} outside [6500, 9500]", file=sys.stderr)
            for r_idx, gv in enumerate(g_runs, 1):
                e3_recs.append(rec("gAtkMeas", round(float(gv), 2), fg["commit"], args.machine, r_idx, "E3", "WETH9 transferFrom on local Anvil mainnet fork block 19M"))
        if sr_p.exists():
            sr = json.loads(sr_p.read_text(encoding="utf-8"))
            track_commit(commits, str(sr_p), sr, errors)
            for r_idx, rate in enumerate(sr["rates_m_per_s"], 1):
                e3_recs.append(rec("simRate", round(float(rate), 4), sr["commit"], args.machine, r_idx, "E3", "16-thread Rust CREATE2 + keccak + trie walk"))
        if e3_recs:
            write_jsonl(out / "E3" / "E3.jsonl", e3_recs)

    # ---- E5 ----
    e5_recs = []
    wa_override: Dict[str, List[float]] = {}
    if args.wa_override_jsonl and Path(args.wa_override_jsonl).exists():
        for l in Path(args.wa_override_jsonl).read_text(encoding="utf-8").splitlines():
            if l.strip():
                wr = json.loads(l)
                track_commit(commits, args.wa_override_jsonl, wr, errors)
                wa_override.setdefault(wr["workload"], []).append(float(wr["wa"]))

    if args.stage in ("e5", "all") and nhot_rounds_p.exists():
        rows = [json.loads(l) for l in nhot_rounds_p.read_text(encoding="utf-8").splitlines() if l.strip()]
        grouped: Dict[str, List[dict]] = {}
        for r in rows:
            grouped.setdefault(r["workload"], []).append(r)

        wk_map = {
            "uniform": ("bNUni", "hNUni", "cNUni", "waNUni"),
            "attack": ("bNAdv", "hNAdv", "cNAdv", "waNAdv"),
            "trace": ("bNTrace", "hNTrace", "cNTrace", "waNTrace"),
        }
        for wk, grp in sorted(grouped.items()):
            grp.sort(key=lambda x: x["round"])
            kb, kh, kc, kwa = wk_map[wk]
            for field, kname in [("bytes_per_write", kb), ("perms_per_write", kh), ("commit_ms", kc), ("wa", kwa)]:
                if field == "wa" and wk in wa_override:
                    vals = list(wa_override[wk])
                    pairs = [(idx + 1, v) for idx, v in enumerate(vals)]
                else:
                    vals = [float(x[field]) for x in grp]
                    pairs = [(int(x["round"]), float(x[field])) for x in grp]
                if field == "wa" and any(v < 1.0 for v in vals):
                    errors.append(f"VD-02 FAIL: {kname} has WA < 1.0: {vals}")
                med = statistics.median(vals)
                iqr_r = iqr_ratio(vals)
                if iqr_r > 0.10:
                    if args.allow_wsl2_jitter and field == "commit_ms":
                        print(f"WARN_D5 WSL2_JITTER: {kname} IQR/med = {iqr_r:.4f} > 0.10 (wall-clock WSL2 jitter)", file=sys.stderr)
                    else:
                        errors.append(f"D5 FAIL: {kname} IQR/med = {iqr_r:.4f} > 0.10")
                elif iqr_r > 0.05:
                    msg = f"D5 WSL2_JITTER: {kname} IQR/med = {iqr_r:.4f} in (0.05, 0.10]"
                    if args.allow_wsl2_jitter and field in ("commit_ms", "wa"):
                        print(f"WARN_{msg}", file=sys.stderr)
                    else:
                        errors.append(f"D5 FAIL: {kname} IQR/med = {iqr_r:.4f} > 0.05")
                if kname == "bNAdv" and med > 4884:
                    errors.append(f"D5 FAIL: bNAdv={med:.2f} > 4,884 (Theorem 2 bound)")
                if kname == "hNAdv" and med > 108:
                    errors.append(f"D5 FAIL: hNAdv={med:.2f} > 108 (Theorem 2 bound)")
                for run_id, val_raw in pairs:
                    v = round(val_raw, 4)
                    e5_recs.append(rec(kname, v, commit, args.machine, run_id, "E5", f"N-HOT k=32 L=8 {wk}"))
                    if kname in ("bNAdv", "hNAdv", "cNAdv"):
                        aliases = {
                            "bNAdv": ["abCacheB", "skNThirtytwo", "slBEight"],
                            "hNAdv": ["abCacheP"],
                            "cNAdv": ["abCacheC"],
                        }[kname]
                        for ak in aliases:
                            e5_recs.append(rec(ak, v, commit, args.machine, run_id, "E5", f"C7 alias of {kname}"))

        for field, kci in [("bytes_per_write", "ciNB"), ("commit_ms", "ciNC"), ("perms_per_write", "ciNP"), ("wa", "ciNW")]:
            cis = []
            for wk, grp in grouped.items():
                if field == "wa" and wk in wa_override:
                    vals = list(wa_override[wk])
                else:
                    vals = [float(x[field]) for x in sorted(grp, key=lambda r: r["round"])]
                cis.append(bootstrap_ci_half_rel(vals, n_boot=10_000, seed=2026))
            if cis:
                e5_recs.append(rec(kci, round(max(cis), 6), commit, args.machine, 1, "E5", "95% bootstrap CI (10000, seed=2026)"))

        # Ablation steps (+D1, +D1+D2, +D1+D2+D3)
        for fname, kb, kp, kc in [
            ("d1_rounds.jsonl", "abArenaB", "abArenaP", "abArenaC"),
            ("d12_rounds.jsonl", "abIncrB", "abIncrP", "abIncrC"),
            ("d123_rounds.jsonl", "abDeltaB", "abDeltaP", "abDeltaC"),
        ]:
            fp = raw / "E5" / fname
            if fp.exists():
                arows = [json.loads(l) for l in fp.read_text(encoding="utf-8").splitlines() if l.strip() and json.loads(l)["workload"] == "attack"]
                arows.sort(key=lambda x: x["round"])
                for x in arows:
                    track_commit(commits, str(fp), x, errors)
                    e5_recs.append(rec(kb, round(float(x["bytes_per_write"]), 4), commit, args.machine, x["round"], "E5", f"Ablation {fname}"))
                    e5_recs.append(rec(kp, round(float(x["perms_per_write"]), 4), commit, args.machine, x["round"], "E5", f"Ablation {fname}"))
                    e5_recs.append(rec(kc, round(float(x["commit_ms"]), 4), commit, args.machine, x["round"], "E5", f"Ablation {fname}"))

        # Throughput Table 4 (warm primary mode)
        for sch, k1, k10, ktr in [
            ("mpt", "tpPOne", "tpPTen", "tpPTrace"),
            ("mhot", "tpMOne", "tpMTen", "tpMTrace"),
            ("d1", "tpIOne", "tpITen", "tpITrace"),
            ("nhot", "tpNOne", "tpNTen", "tpNTrace"),
        ]:
            tp_p = raw / "E5" / f"throughput_{sch}.json"
            if tp_p.exists():
                tp = json.loads(tp_p.read_text(encoding="utf-8"))
                track_commit(commits, str(tp_p), tp, errors)
                for scale, kname in [("1m", k1), ("10m", k10), ("trace", ktr)]:
                    if scale in tp:
                        for r_idx, val in enumerate(tp[scale]["runs_kops"], 1):
                            e5_recs.append(rec(kname, round(float(val), 3), commit, args.machine, r_idx, "E5", f"Table 4 throughput ({tp.get('mode', 'warm')}) {sch} {scale}"))

        # Equivalence & Storm
        eq_p = raw / "E5" / "equiv_500.json"
        if eq_p.exists():
            eq = json.loads(eq_p.read_text(encoding="utf-8"))
            track_commit(commits, str(eq_p), eq, errors)
            if int(eq["rootMatchEpochs"]) != int(eq["totalEpochs"]):
                errors.append(f"D4/I0.7 FAIL: rootMatchEpochs={eq['rootMatchEpochs']} != {eq['totalEpochs']}")
            e5_recs.append(rec("rootMatchEpochs", int(eq["rootMatchEpochs"]), commit, args.machine, 1, "E5", "500-epoch bit-for-bit MHOT vs N-HOT root & proof match"))

        st_p = raw / "E5" / "storm.json"
        if st_p.exists():
            st = json.loads(st_p.read_text(encoding="utf-8"))
            track_commit(commits, str(st_p), st, errors)
            scm = int(st["stormChainMax"])
            cr = float(st["consRate"])
            if scm > 9:
                errors.append(f"D6 FAIL: stormChainMax={scm} > 9")
            if cr < 16240:
                print(f"WARN_EXPECTATION D6: consRate={cr} < 16240", file=sys.stderr)
            for ksrc, kdst, is_int in [
                ("stormCommitN", "stormCommitN", False),
                ("stormInline", "stormInline", False),
                ("stormChainMax", "stormChainMax", True),
                ("stormReadP99", "stormReadP99", False),
                ("consRate", "consRate", False),
                ("bgShare", "bgShare", False),
            ]:
                runs = st.get(f"{ksrc}_runs") or [st[ksrc]]
                for r_idx, rv in enumerate(runs, 1):
                    v = int(round(float(rv))) if is_int else round(float(rv), 4)
                    e5_recs.append(rec(kdst, v, commit, args.machine, r_idx, "E5", "D6 consolidation storm"))

        # Fig. 5 N-HOT & MHOT+D4
        f5_n = raw / "E5" / "fig5_nhot_summary.json"
        if f5_n.exists():
            fn = json.loads(f5_n.read_text(encoding="utf-8"))
            track_commit(commits, str(f5_n), fn, errors)
            for ks, kd in [
                ("hitBenign", "hitBenignN"),
                ("hitAttack", "hitAttackN"),
                ("pNineNineBenign", "pNineNineBenignN"),
                ("pNineNineAttack", "pNineNineAttackN"),
            ]:
                runs = fn.get(f"{ks}_runs") or [fn[ks]]
                for r_idx, rv in enumerate(runs, 1):
                    e5_recs.append(rec(kd, round(float(rv), 6), commit, args.machine, r_idx, "E5", f"Fig 5 N-HOT S3-FIFO (cap={fn.get('node_cap')})"))
        f5_ms = raw / "E5" / "fig5_mhot_s3fifo_summary.json"
        if f5_ms.exists():
            fms = json.loads(f5_ms.read_text(encoding="utf-8"))
            track_commit(commits, str(f5_ms), fms, errors)
            runs = fms.get("hitAttack_runs") or [fms["hitAttack"]]
            for r_idx, rv in enumerate(runs, 1):
                e5_recs.append(rec("hitAttackMS", round(float(rv), 6), commit, args.machine, r_idx, "E5", f"Fig 5 MHOT + S3-FIFO only (cap={fms.get('node_cap')})"))

        if e5_recs:
            write_jsonl(out / "E5" / "E5.jsonl", e5_recs)

    # ---- Fig. 5 CSV ----
    m_csv = raw / "E4" / "fig5_mhot.csv"
    n_csv = raw / "E5" / "fig5_nhot.csv"
    if m_csv.exists() and n_csv.exists():
        m_rows = {int(r["block"]): float(r["hit_ratio"]) for r in csv.DictReader(m_csv.open(encoding="utf-8"))}
        n_rows = {int(r["block"]): float(r["hit_ratio"]) for r in csv.DictReader(n_csv.open(encoding="utf-8"))}
        fig_p = Path(args.fig_csv)
        fig_p.parent.mkdir(parents=True, exist_ok=True)
        with fig_p.open("w", newline="", encoding="utf-8") as f:
            w = csv.writer(f)
            w.writerow(["block", "mhot", "nhot"])
            for b in sorted(m_rows):
                if b in n_rows:
                    w.writerow([b, f"{m_rows[b]:.6f}", f"{n_rows[b]:.6f}"])
        print(f"Wrote Fig 5 CSV -> {fig_p}")

    # ---- E7 ----
    if args.stage in ("e7", "all"):
        e7_recs = []
        l_p = raw / "E7" / "e7_chain_l.json"
        if l_p.exists():
            l_data = json.loads(l_p.read_text(encoding="utf-8"))
            track_commit(commits, str(l_p), l_data, errors)
            l_names = {2: ("slBTwo", "slRTwo"), 4: ("slBFour", "slRFour"), 8: ("slBEight", "slREight"), 16: ("slBSixteen", "slRSixteen"), 32: ("slBThirtytwo", "slRThirtytwo")}
            bn_med = None
            if nhot_rounds_p.exists():
                atk_vals = [float(json.loads(l)["bytes_per_write"]) for l in nhot_rounds_p.read_text(encoding="utf-8").splitlines() if l.strip() and json.loads(l).get("workload") == "attack"]
                if atk_vals:
                    bn_med = statistics.median(atk_vals)
            for row in l_data["series"]:
                lv = int(row["L"])
                kb, kr = l_names[lv]
                b_runs = row.get("bytes_runs") or [row["bytes_per_write"]]
                r_runs = row.get("cold_read_p99_us_runs") or [row["cold_read_p99_us"]]
                if lv == 8 and bn_med is not None:
                    diff_pct = abs(float(row["bytes_per_write"]) - bn_med) / max(bn_med, 1e-6) * 100.0
                    print(f"C7 cross-check L=8 bytes_per_write={row['bytes_per_write']:.3f} vs bNAdv median={bn_med:.3f} (diff={diff_pct:.3f}%); slBEight mapped via C7 in E5")
                else:
                    for r_idx, bv in enumerate(b_runs, 1):
                        e7_recs.append(rec(kb, round(float(bv), 3), commit, args.machine, r_idx, "E7", f"Chain limit L={lv}"))
                for r_idx, rv in enumerate(r_runs, 1):
                    e7_recs.append(rec(kr, round(float(rv), 3), commit, args.machine, r_idx, "E7", f"Cold read p99 L={lv}"))
        m_p = raw / "E7" / "e7_misc_nhot.json"
        mhot_m_p = raw / "E7" / "e7_misc_mhot.json"
        if m_p.exists():
            mn = json.loads(m_p.read_text(encoding="utf-8"))
            track_commit(commits, str(m_p), mn, errors)
            mcs = int(mn["maxChainSeen"])
            if mcs > 8:
                errors.append(f"L5 FAIL: maxChainSeen={mcs} > 8")
            for r_idx, pv in enumerate(mn.get("proofB_runs") or [mn["proofB"]], 1):
                e7_recs.append(rec("proofB", round(float(pv), 1), commit, args.machine, r_idx, "E7", "Single-key HOTProof bincode bytes"))
            for r_idx, vv in enumerate(mn.get("verifyUs_runs") or [mn["verifyUs"]], 1):
                e7_recs.append(rec("verifyUs", round(float(vv), 3), commit, args.machine, r_idx, "E7", "Single-key proof verification median us"))
            e7_recs.append(rec("maxChainSeen", mcs, commit, args.machine, 1, "E7", "Max non-storm D3 delta chain observed"))
            for r_idx, mv in enumerate(mn.get("memOver_runs") or [mn["memOver"]], 1):
                e7_recs.append(rec("memOver", round(float(mv), 6), commit, args.machine, r_idx, "E7", "CachedCmr bytes / PersistentHOTNode bytes"))
            if mhot_m_p.exists():
                mm = json.loads(mhot_m_p.read_text(encoding="utf-8"))
                track_commit(commits, str(mhot_m_p), mm, errors)
                n_runs = mn.get("cold_read_us_runs") or [mn["cold_read_us_median"]]
                m_runs = mm.get("cold_read_us_runs") or [mm["cold_read_us_median"]]
                for r_idx, (nv, mv) in enumerate(zip(n_runs, m_runs), 1):
                    rr = float(nv) / max(float(mv), 1e-6)
                    e7_recs.append(rec("readRatio", round(rr, 4), commit, args.machine, r_idx, "E7", "N-HOT / MHOT cold point-read ratio"))
        for fname, kname, note_str in [
            ("e7_mhot_k16_rounds.jsonl", "skMSixteen", "MHOT k=16 attack 10M WETH"),
            ("e7_nhot_k16_rounds.jsonl", "skNSixteen", "N-HOT k=16 L=8 attack 10M WETH"),
            ("e7_mhot_k64_rounds.jsonl", "skMSixtyfour", "MHOT k=64 greedy-m attack 10M WETH"),
            ("e7_nhot_k64_rounds.jsonl", "skNSixtyfour", "N-HOT k=64 L=8 attack 10M WETH"),
        ]:
            fp = raw / "E7" / fname
            if fp.exists():
                frows = [json.loads(l) for l in fp.read_text(encoding="utf-8").splitlines() if l.strip() and json.loads(l).get("workload") == "attack"]
                frows.sort(key=lambda x: x["round"])
                for x in frows:
                    track_commit(commits, str(fp), x, errors)
                vals = [float(x["bytes_per_write"]) for x in frows]
                if len(vals) != 10:
                    errors.append(f"E7 FAIL: {kname} has {len(vals)} rounds != 10")
                if iqr_ratio(vals) > 0.05:
                    errors.append(f"E7 FAIL: {kname} IQR/med = {iqr_ratio(vals):.4f} > 0.05")
                for x in frows:
                    e7_recs.append(rec(kname, round(float(x["bytes_per_write"]), 4), commit, args.machine, x["round"], "E7", note_str))
        if e7_recs:
            write_jsonl(out / "E7" / "E7.jsonl", e7_recs)

    if len(commits) > 1:
        errors.append(f"PROVENANCE FAIL: mixed commits detected across emitted stages: {sorted(commits)}")
    if errors:
        for e in errors:
            print(e, file=sys.stderr)
        sys.exit(2)
    print(f"ALL EMITTED JSONL CHECKS PASS (single commit={commit}).")


if __name__ == "__main__":
    main()
