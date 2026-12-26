#!/usr/bin/env python3
"""Check saved Accord drives against a local simulator baseline, one drive at a time.

Run with --save BASELINE.json ID [ID ...] to create a new local reference.
Run with --check BASELINE.json to detect changes in inputs, coverage or scores.
A match means the same results on those recordings, not physical validation.
"""
import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys


def capture(db, session):
    row = db.execute("SELECT dir FROM sessions WHERE id = ?", (session,)).fetchone()
    if not row:
        raise ValueError(f"session {session} is missing")
    log = Path(row[0]) / "frames.log"
    if not log.is_file():
        raise ValueError(f"session {session} has no frames.log")
    return log


def score(binary, log):
    request = {"op": "fidelity", "frames": str(log)}
    reply = subprocess.run([str(binary)], input=json.dumps(request) + "\n",
                           text=True, stdout=subprocess.PIPE, check=True, timeout=120)
    result = json.loads(reply.stdout)
    if not result.get("ok"):
        raise ValueError(result.get("error", "simulator failed"))
    report = result["report"]
    for channel in ("rpm", "maf", "knock_deg", "injector_ms"):
        if not report["channels"].get(channel, {}).get("n"):
            raise ValueError(f"missing {channel} observations")
    if not report["throttle_samples"] or not report["shift_map_samples"]:
        raise ValueError("missing driver or CVT inputs")
    return report


def changes(ref, actual, prefix=""):
    if isinstance(ref, dict) and isinstance(actual, dict):
        for key in sorted(ref.keys() | actual.keys()):
            name = f"{prefix}.{key}" if prefix else key
            if key not in ref or key not in actual:
                yield f"{name} coverage changed"
            else:
                yield from changes(ref[key], actual[key], name)
    elif ref != actual:
        yield f"{prefix} changed from {ref} to {actual}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--save", type=Path)
    mode.add_argument("--check", type=Path)
    parser.add_argument("--history", type=Path, default=Path(os.getenv(
        "HONDASCAN_HOME", Path.home() / ".local/share/hondascan")) / "history.db")
    parser.add_argument("--binary", type=Path, default=Path(__file__).resolve().parents[1]
                        / "target/debug/hondascan-twin")
    parser.add_argument("sessions", nargs="*", type=int)
    args = parser.parse_args()
    if args.save and (not args.sessions or len(set(args.sessions)) != len(args.sessions)):
        parser.error("--save requires distinct session numbers")
    if args.check and args.sessions:
        parser.error("--check uses the session numbers saved in the reference")
    if hasattr(os, "nice"):
        os.nice(15)
    expected = json.loads(args.check.read_text()) if args.check else {}
    ids = [int(i) for i in expected] if args.check else args.sessions
    if not ids:
        parser.error("empty reference")
    actual = {}
    failed = False
    with sqlite3.connect(args.history.resolve().as_uri() + "?mode=ro", uri=True) as db:
        print("Session  Samples  RPM MAE  MAF g/s MAE  Retard deg MAE  Injector on/off agreement")
        for i in ids:
            r = score(args.binary, capture(db, i))
            actual[str(i)] = r
            ch = r["channels"]
            print(f"{i:7} {r['samples']:8} {ch['rpm']['mae']:8.1f} {ch['maf']['mae']:12.3f} "
                  f"{ch['knock_deg']['mae']:15.3f} {r['injection_agreement_pct']:25.1f}%", flush=True)
            if args.check:
                differences = list(changes(expected[str(i)], r))
                if differences:
                    failed = True
                    print(f"{i} differs in {len(differences)} fields", *differences[:5],
                          sep="\n  ", file=sys.stderr)
    if args.save:
        with args.save.open("x") as out:
            json.dump(actual, out, indent=2)
            out.write("\n")
    elif not failed:
        print(f"Matched all {len(ids)} saved drive reports.")
    return int(failed)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, sqlite3.Error, subprocess.SubprocessError) as exc:
        sys.exit(str(exc))
