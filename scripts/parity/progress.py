#!/usr/bin/env python3
"""Progress and cancel of a real parse (ledger P1-13). MAT prints a bar with no
numbers, so there is nothing to compare: this checks Mnemosyne by itself.

    python3 scripts/parity/progress.py DUMP

DUMP should take several seconds to parse. The release CLI is used
($MNEMOSYNE_BIN overrides it).
"""

import json
import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
BIN = Path(os.environ.get("MNEMOSYNE_BIN", REPO / "target/release/mnemosyne-cli"))
PHASES = ["parsing", "building-graph", "computing-dominators", "committing"]


def start(dump, cache):
    env = dict(os.environ, MNEMOSYNE_PROGRESS="json", MNEMOSYNE_SNAPSHOT_DIR=str(cache))
    out = tempfile.TemporaryFile(dir=cache.parent)
    child = subprocess.Popen(
        [str(BIN), "run", str(dump), "histogram"],
        env=env, stdout=out, stderr=subprocess.PIPE, text=True,
    )
    return child, out


def event_of(line):
    try:
        event = json.loads(line)
    except ValueError:
        return None
    return event if isinstance(event, dict) and "phase" in event else None


def finish(child, out):
    events = [e for e in map(event_of, child.stderr) if e]
    child.wait()
    out.seek(0)
    return child.returncode, out.read(), events


def check_events(events, size):
    seen = []
    for event in events:
        if event["phase"] not in seen:
            seen.append(event["phase"])
    assert seen == PHASES, f"stages {seen}"
    for phase in PHASES:
        mine = [e for e in events if e["phase"] == phase]
        done = [e["completed"] for e in mine]
        total = mine[0]["total"]
        assert all(e["total"] == total for e in mine), f"{phase}: the total changed"
        assert done == sorted(done), f"{phase}: progress went back"
        assert done[0] == 0 and done[-1] == total, f"{phase}: {done[0]}..{done[-1]} of {total}"
        if phase == "parsing":
            assert total == size, f"parsing total {total}, file {size}"
            assert len(done) > 20, f"only {len(done)} events while reading"


def indexes(cache):
    return [p for p in cache.iterdir() if p.suffix != ".tmp"]


def main():
    dump = Path(sys.argv[1]).resolve()
    (REPO / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=REPO / "target") as work:
        work = Path(work)
        cache = work / "full"
        cache.mkdir()
        began = time.monotonic()
        code, expected, events = finish(*start(dump, cache))
        assert code == 0, f"the whole run failed: {code}"
        check_events(events, dump.stat().st_size)
        print(f"ok   progress: {len(events)} events, {time.monotonic() - began:.1f} s")

        points = [
            ("parsing", lambda e: e["completed"] >= e["total"] * 0.3),
            ("building-graph", lambda e: e["completed"] >= 1),
            ("computing-dominators", lambda e: e["completed"] == 0),
            ("committing", lambda e: e["completed"] == 0),
        ]
        for phase, reached in points:
            cache = work / phase
            cache.mkdir()
            child, out = start(dump, cache)
            for line in child.stderr:
                event = event_of(line)
                if event and event["phase"] == phase and reached(event):
                    break
            else:
                raise AssertionError(f"never reached {phase}")
            sent = time.monotonic()
            child.send_signal(signal.SIGINT)
            code, output, _ = finish(child, out)
            took = time.monotonic() - sent
            assert code == -signal.SIGINT, f"{phase}: exit {code}"
            assert took < 1.0, f"{phase}: took {took:.2f} s to stop"
            assert not output, f"{phase}: printed a partial result"
            assert not indexes(cache), f"{phase}: left {indexes(cache)}"

            code, output, events = finish(*start(dump, cache))
            assert code == 0 and output == expected, f"{phase}: the next run differs"
            check_events(events, dump.stat().st_size)
            print(f"ok   Ctrl-C while {phase}: {took:.2f} s, next run parsed again, same output")


if __name__ == "__main__":
    main()
