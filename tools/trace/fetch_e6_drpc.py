#!/usr/bin/env python3
"""Fetch Ethereum mainnet blocks 13,500,000..13,509,999 traces via https://eth.drpc.org (E6 / L1)."""

import argparse
import concurrent.futures
import gzip
import http.client
import json
import os
import random
import sys
import threading
import time
from pathlib import Path

RPC_HOST = "eth.drpc.org"
RPC_PATH = "/"
HEADERS = {
    "Content-Type": "application/json",
    "User-Agent": "nhot-e6-fetcher/1.0",
    "Connection": "keep-alive",
}

_tls = threading.local()


def get_conn():
    conn = getattr(_tls, "conn", None)
    if conn is None:
        conn = http.client.HTTPSConnection(RPC_HOST, timeout=60)
        _tls.conn = conn
    return conn


def reset_conn():
    conn = getattr(_tls, "conn", None)
    if conn is not None:
        try:
            conn.close()
        except Exception:
            pass
    _tls.conn = None


def rpc_call(method: str, params, max_retries: int = 12):
    payload = json.dumps({"jsonrpc": "2.0", "method": method, "params": params, "id": 1}).encode("utf-8")
    last_err = None
    for attempt in range(max_retries):
        try:
            conn = get_conn()
            conn.request("POST", RPC_PATH, body=payload, headers=HEADERS)
            resp = conn.getresponse()
            raw = resp.read()
            if resp.status == 429 or resp.status >= 500:
                last_err = f"HTTP {resp.status}: {raw[:200]!r}"
                reset_conn()
            elif resp.status != 200:
                last_err = f"HTTP {resp.status}: {raw[:200]!r}"
                reset_conn()
                if resp.status in (400, 401, 403):
                    time.sleep(min(30.0, 1.5 ** attempt))
                    continue
            else:
                obj = json.loads(raw)
                if "error" in obj and obj["error"] is not None:
                    last_err = f"RPC error: {obj['error']}"
                    reset_conn()
                elif "result" not in obj:
                    last_err = f"Missing result: {raw[:200]!r}"
                    reset_conn()
                else:
                    return obj["result"]
        except Exception as e:
            last_err = repr(e)
            reset_conn()

        sleep_s = min(30.0, (0.5 * (1.6 ** attempt)) + random.uniform(0.0, 0.5))
        time.sleep(sleep_s)

    raise RuntimeError(f"RPC {method} failed after {max_retries} retries: {last_err}")


def fetch_block(block_num: int):
    h = hex(block_num)
    blk = rpc_call("eth_getBlockByNumber", [h, False])
    if not blk or "gasUsed" not in blk:
        raise RuntimeError(f"Block {block_num}: null eth_getBlockByNumber result")
    gas_used = int(blk["gasUsed"], 16)

    traces = rpc_call(
        "debug_traceBlockByNumber",
        [h, {"tracer": "prestateTracer", "tracerConfig": {"diffMode": True}}],
    )
    if traces is None or not isinstance(traces, list):
        raise RuntimeError(f"Block {block_num}: invalid debug_traceBlockByNumber result")

    writes = []
    for tx in traces:
        res = tx.get("result")
        if not isinstance(res, dict):
            continue
        post = res.get("post") or {}
        pre = res.get("pre") or {}
        for addr, obj in post.items():
            storage = (obj or {}).get("storage") or {}
            if not storage:
                continue
            al = addr.lower()
            for slot, val in storage.items():
                writes.append([al, slot.lower(), (val or "0x0").lower()])
        for addr, obj in pre.items():
            storage = (obj or {}).get("storage") or {}
            if not storage:
                continue
            post_storage = (post.get(addr) or {}).get("storage") or {}
            al = addr.lower()
            for slot in storage:
                if slot not in post_storage:
                    writes.append([al, slot.lower(), "0x0"])

    return {
        "block": block_num,
        "gas_used": gas_used,
        "tx_count": len(traces),
        "writes": writes,
    }


def chunk_valid(path: Path, expected_count: int) -> bool:
    if not path.exists() or path.stat().st_size == 0:
        return False
    try:
        cnt = 0
        with gzip.open(path, "rt", encoding="utf-8") as f:
            for line in f:
                if line.strip():
                    cnt += 1
        return cnt == expected_count
    except Exception:
        return False


def main():
    repo_dir = Path(__file__).resolve().parents[2]
    ap = argparse.ArgumentParser()
    ap.add_argument("--start", type=int, default=13_500_000)
    ap.add_argument("--end", type=int, default=13_509_999)
    ap.add_argument("--chunk-size", type=int, default=100)
    ap.add_argument("--workers", type=int, default=12)
    ap.add_argument("--out-dir", default=str(Path.home() / "exp" / "trace_e6" / "chunks"))
    ap.add_argument("--log-file", default=str(repo_dir / "results" / "raw" / "E6" / "fetch_e6.log"))
    args = ap.parse_args()

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    log_path = Path(args.log_file)
    log_path.parent.mkdir(parents=True, exist_ok=True)

    chunks = []
    cur = args.start
    while cur <= args.end:
        c_end = min(args.end, cur + args.chunk_size - 1)
        chunks.append((cur, c_end))
        cur = c_end + 1

    total_chunks = len(chunks)
    done_blocks = 0
    total_writes = 0
    t0 = time.time()

    with log_path.open("a", encoding="utf-8") as logf:
        def log(msg: str):
            line = f"[{time.strftime('%Y-%m-%d %H:%M:%S')}] {msg}"
            print(line, flush=True)
            logf.write(line + "\n")
            logf.flush()

        log(f"Starting E6 dRPC fetch {args.start}..{args.end} ({total_chunks} chunks, workers={args.workers})")

        with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as ex:
            for c_idx, (c_start, c_end) in enumerate(chunks, 1):
                c_path = out_dir / f"chunk_{c_start}_{c_end}.jsonl.gz"
                expected = c_end - c_start + 1
                if chunk_valid(c_path, expected):
                    done_blocks += expected
                    if c_idx % 10 == 0 or c_idx == total_chunks:
                        log(f"Chunk {c_idx}/{total_chunks} ({c_start}..{c_end}) already valid, skipped")
                    continue

                t_c = time.time()
                rows = list(ex.map(fetch_block, range(c_start, c_end + 1)))
                rows.sort(key=lambda r: r["block"])
                assert len(rows) == expected and rows[0]["block"] == c_start and rows[-1]["block"] == c_end

                tmp_path = out_dir / f"chunk_{c_start}_{c_end}.jsonl.gz.tmp"
                with gzip.open(tmp_path, "wt", encoding="utf-8") as gz:
                    for r in rows:
                        gz.write(json.dumps(r, separators=(",", ":")) + "\n")
                os.replace(tmp_path, c_path)

                done_blocks += expected
                c_writes = sum(len(r["writes"]) for r in rows)
                total_writes += c_writes
                elapsed = time.time() - t0
                rate = done_blocks / max(elapsed, 0.001)
                log(
                    f"Chunk {c_idx}/{total_chunks} ({c_start}..{c_end}) OK in {time.time()-t_c:.1f}s: "
                    f"writes={c_writes}, done={done_blocks}/{args.end-args.start+1} ({rate:.2f} blk/s)"
                )

        # Final verification across all chunks
        missing = []
        for c_start, c_end in chunks:
            c_path = out_dir / f"chunk_{c_start}_{c_end}.jsonl.gz"
            if not chunk_valid(c_path, c_end - c_start + 1):
                missing.append((c_start, c_end))
        if missing:
            log(f"ERROR: missing/invalid chunks: {missing}")
            sys.exit(2)
        log(f"COMPLETE: All {args.end - args.start + 1} blocks fetched cleanly in {time.time()-t0:.1f}s!")


if __name__ == "__main__":
    main()
