#!/usr/bin/env python3
"""E6/L2: Cut 10,000 mainnet trace blocks (13.50M..13.51M) into 60M-gas units,
deduplicate keys within each unit, map to Keccak256(addr)[0..16] || Keccak256(slot)[0..16],
export units_60m.bin + blocks_300.bin + results/E6/E6.jsonl.
"""

import argparse
import gzip
import json
import statistics
import struct
import subprocess
import sys
from pathlib import Path

from Crypto.Hash import keccak as _keccak_mod


def keccak256(data: bytes) -> bytes:
    h = _keccak_mod.new(digest_bits=256)
    h.update(data)
    return h.digest()


def verify_keccak_empty():
    digest = keccak256(b"").hex()
    assert digest == "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470", f"Bad keccak: {digest}"


def parse_hex_fixed(h: str, nbytes: int) -> bytes:
    s = h[2:] if h.startswith(("0x", "0X")) else h
    if len(s) > nbytes * 2:
        s = s[-(nbytes * 2):]
    elif len(s) < nbytes * 2:
        s = s.zfill(nbytes * 2)
    return bytes.fromhex(s)


def git_short_commit(repo_dir: Path) -> str:
    return (
        subprocess.check_output(["git", "-C", str(repo_dir), "rev-parse", "--short", "HEAD"])
        .decode("utf-8")
        .strip()
    )


def main():
    verify_keccak_empty()
    ap = argparse.ArgumentParser()
    ap.add_argument("--chunks-dir", default="/home/unean/kiet_nhot_work/trace_e6/chunks")
    ap.add_argument("--out-units", default="/home/unean/kiet_nhot_work/trace_e6/units_60m.bin")
    ap.add_argument("--out-blocks", default="/home/unean/kiet_nhot_work/trace_e6/blocks_300.bin")
    ap.add_argument("--summary-json", default="/mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/raw/E6/e6_summary.json")
    ap.add_argument("--output", default="/mnt/d/UIT/BlockChain/Doan/nhom11-nhot/results/E6/E6.jsonl")
    ap.add_argument("--unit-gas", type=int, default=60_000_000)
    ap.add_argument("--start", type=int, default=13_500_000)
    ap.add_argument("--end", type=int, default=13_509_999)
    ap.add_argument("--machine", default="ryzen7-h260-wsl2")
    ap.add_argument("--commit", default=None)
    ap.add_argument("--allow-measured-trace-writes", action="store_true")
    args = ap.parse_args()

    repo_dir = Path(__file__).resolve().parents[2]
    commit = args.commit or git_short_commit(repo_dir)

    chunks_dir = Path(args.chunks_dir)
    blocks_by_num = {}
    for p in sorted(chunks_dir.glob("chunk_*.jsonl.gz")):
        with gzip.open(p, "rt", encoding="utf-8") as f:
            for line in f:
                if not line.strip():
                    continue
                obj = json.loads(line)
                blocks_by_num[int(obj["block"])] = obj

    expected_blocks = args.end - args.start + 1
    missing = [b for b in range(args.start, args.end + 1) if b not in blocks_by_num]
    if missing:
        print(f"ERROR: Missing {len(missing)} blocks (first 10: {missing[:10]})", file=sys.stderr)
        sys.exit(2)

    addr_cache = {}
    slot_cache = {}

    def map_key(addr_hex: str, slot_hex: str) -> bytes:
        ah = addr_cache.get(addr_hex)
        if ah is None:
            ah = keccak256(parse_hex_fixed(addr_hex, 20))[:16]
            addr_cache[addr_hex] = ah
        sh = slot_cache.get(slot_hex)
        if sh is None:
            sh = keccak256(parse_hex_fixed(slot_hex, 32))[:16]
            slot_cache[slot_hex] = sh
        return ah + sh

    # 1) Cut into 60M-gas units (deduplicating repeated writes per unit)
    units = []
    cur_map = {}
    cur_gas = 0
    raw_writes_total = 0

    first_300 = []
    for idx, b in enumerate(range(args.start, args.end + 1)):
        blk = blocks_by_num[b]
        blk_map = {}
        for addr_hex, slot_hex, val_hex in blk["writes"]:
            k32 = map_key(addr_hex, slot_hex)
            v32 = parse_hex_fixed(val_hex, 32)
            cur_map[k32] = v32
            blk_map[k32] = v32
            raw_writes_total += 1
        if idx < 300:
            first_300.append(list(blk_map.items()))
        cur_gas += int(blk["gas_used"])
        if cur_gas >= args.unit_gas:
            units.append(list(cur_map.items()))
            cur_map = {}
            cur_gas = 0

    if not units:
        print("ERROR: 0 complete units produced", file=sys.stderr)
        sys.exit(2)

    unit_sizes = [len(u) for u in units]
    raw_unit_counts = []
    # Also track raw writes per 60M-gas unit for LOG diagnostics
    _cur_raw = 0
    _cur_gas = 0
    for b in range(args.start, args.end + 1):
        blk = blocks_by_num[b]
        _cur_raw += len(blk["writes"])
        _cur_gas += int(blk["gas_used"])
        if _cur_gas >= args.unit_gas:
            raw_unit_counts.append(_cur_raw)
            _cur_raw = 0
            _cur_gas = 0
    mean_raw_tw = statistics.mean(raw_unit_counts) if raw_unit_counts else 0.0
    mean_tw = statistics.mean(unit_sizes)
    med_tw = statistics.median(unit_sizes)
    if not (2000.0 <= mean_tw <= 12000.0):
        msg = f"traceWrites={mean_tw:.2f} (median={med_tw:.2f}, raw_mean={mean_raw_tw:.2f}) outside [2000, 12000]"
        if args.allow_measured_trace_writes:
            print(f"WARN_MEASURED_E6: {msg}", file=sys.stderr)
        else:
            print(f"ERROR: {msg}", file=sys.stderr)
            sys.exit(2)

    # Write units_60m.bin and blocks_300.bin
    out_u = Path(args.out_units)
    out_u.parent.mkdir(parents=True, exist_ok=True)
    with out_u.open("wb") as f:
        f.write(struct.pack("<I", len(units)))
        for u in units:
            f.write(struct.pack("<I", len(u)))
            for k32, v32 in u:
                f.write(k32)
                f.write(v32)

    out_b = Path(args.out_blocks)
    with out_b.open("wb") as f:
        f.write(struct.pack("<I", len(first_300)))
        for blk in first_300:
            f.write(struct.pack("<I", len(blk)))
            for k32, v32 in blk:
                f.write(k32)
                f.write(v32)

    summary = {
        "traceBlocks": expected_blocks,
        "missingBlocks": 0,
        "units_60m_count": len(units),
        "raw_writes_total": raw_writes_total,
        "raw_writes_per_unit_mean": round(mean_raw_tw, 2),
        "traceWrites": round(mean_tw, 2),
        "traceWrites_median": round(med_tw, 2),
        "unique_addresses": len(addr_cache),
        "unique_slots": len(slot_cache),
    }
    sum_p = Path(args.summary_json)
    sum_p.parent.mkdir(parents=True, exist_ok=True)
    sum_p.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    records = [
        {
            "key": "traceBlocks",
            "value": expected_blocks,
            "commit": commit,
            "machine": args.machine,
            "run": 1,
            "exp": "E6",
            "note": f"Ethereum mainnet blocks {args.start}..{args.end} (0 missing)",
        },
        {
            "key": "traceWrites",
            "value": round(mean_tw, 2),
            "commit": commit,
            "machine": args.machine,
            "run": 1,
            "exp": "E6",
            "note": f"Mean distinct Keccak(addr)[..16]||Keccak(slot)[..16] keys per 60M-gas unit across {len(units)} units",
        },
    ]
    out_j = Path(args.output)
    out_j.parent.mkdir(parents=True, exist_ok=True)
    out_j.write_text("\n".join(json.dumps(r) for r in records) + "\n", encoding="utf-8")
    print(f"E6 L2 PASS: {expected_blocks} blocks -> {len(units)} units, mean traceWrites={mean_tw:.2f}")


if __name__ == "__main__":
    main()
