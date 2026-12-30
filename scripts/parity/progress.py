#!/usr/bin/env python3
"""Progress and cancel of a real parse (ledger P1-13), and the progress of
queries, analyses, path searches (P1-58), diffs, flame graphs and the first
inbounds question (P1-63). MAT prints a bar with no numbers,
so there is nothing to compare: this checks Mnemosyne by itself.

    python3 scripts/parity/progress.py DUMP

DUMP should take several seconds to parse. The release CLI and local server are
used ($MNEMOSYNE_BIN and $MNEMOSYNE_WEB override them).
"""

import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
BIN = Path(os.environ.get("MNEMOSYNE_BIN", REPO / "target/release/mnemosyne-cli"))
WEB = Path(os.environ.get("MNEMOSYNE_WEB", REPO / "tauri/target/release/mnemosyne-web"))
# (name, arguments after the dump, the stages of the work after the parse as
# (stage, unit)).
WORK = [
    ("histogram", ["run", "DUMP", "histogram"], [("analyzing", "objects")]),
    ("list_objects", ["run", "DUMP", "list_objects", "java.lang.String"],
     [("rendering", "rows")]),
    ("OQL", ["query", "DUMP", 'SELECT @toString FROM "java.lang.String"'],
     [("analyzing", "objects"), ("rendering", "rows")]),
    ("OQL union", ["run", "DUMP", "list_objects",
                   'SELECT * FROM "java.lang.String"', 'SELECT * FROM "java.util.*"'],
     [("rendering", "rows")]),
    ("analyze", ["analyze", "DUMP", "--threads", "--strings", "--collections",
                 "--classloaders", "--top-instances", "--by-referrer"],
     [("analyzing", "steps")]),
    ("gc-path by class", ["gc-path", "DUMP", "--by-class", "java.lang.Thread"],
     [("analyzing", "objects")]),
    ("class diff", ["diff", "DUMP", "DUMP"], [("analyzing", "steps")]),
    ("object diff", ["diff", "DUMP", "DUMP", "--mode", "object"],
     [("analyzing", "steps")]),
    ("first inbounds", ["query", "DUMP", "SELECT * FROM inbounds(ID)"],
     [("analyzing", "objects"), ("rendering", "rows")]),
] + [
    # The sections of analyze, then the collapse.
    (f"flamegraph {root}",
     ["flamegraph", "DUMP", "--mode", "deep", "--root", root, "-o", "OUT"],
     [("analyzing", "steps"), ("analyzing", "objects")])
    for root in ("dominator", "class-hierarchy", "gc-root-path")
]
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
    events = [e for e in events if e["phase"] in PHASES]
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


def check_walk(name, events, stages):
    """The events with counts, after the parse's: in order, rising, to the total."""
    events = [e for e in events
              if e["phase"] in ("analyzing", "rendering") and e["total"] is not None]
    seen = []
    for event in events:
        if (event["phase"], event["unit"]) not in seen:
            seen.append((event["phase"], event["unit"]))
    assert seen == stages, f"{name}: stages {seen}"
    for phase, unit in stages:
        mine = [e for e in events if (e["phase"], e["unit"]) == (phase, unit)]
        done, total = [e["completed"] for e in mine], mine[0]["total"]
        assert all(e["total"] == total for e in mine), f"{name} {phase}: the total changed"
        assert done == sorted(done), f"{name} {phase}: progress went back: {done}"
        assert done[0] == 0, f"{name} {phase}: starts at {done[0]}"
        assert done[-1] == total, f"{name} {phase}: ends at {done[-1]} of {total}"
        assert len(mine) <= 102, f"{name} {phase}: {len(mine)} events"
    print(f"ok   {name}: " + ", ".join(
        f"{sum((e['phase'], e['unit']) == (p, u) for e in events)} events in {p} ({u})" for p, u in stages))


def check_work(dump, work):
    cache = work / "walks"
    cache.mkdir()
    env = dict(os.environ, MNEMOSYNE_PROGRESS="json", MNEMOSYNE_SNAPSHOT_DIR=str(cache))
    found = subprocess.run(
        [str(BIN), "query", str(dump), 'SELECT @objectId FROM "java.lang.String" LIMIT 1'],
        env=env, capture_output=True, text=True, check=True).stdout
    address = int(re.search(r"0x[0-9A-F]+", found)[0], 16)
    known = {"DUMP": str(dump), "OUT": str(work / "flame.svg")}
    for name, arguments, stages in WORK:
        arguments = [known.get(a, a.replace("(ID)", f"({address})")) for a in arguments]
        run = subprocess.run([str(BIN), *arguments], env=env, capture_output=True, text=True)
        assert run.returncode == 0, f"{name}: {run.stderr[-500:]}"
        events = [e for e in map(event_of, run.stderr.splitlines()) if e]
        check_walk(name, events, stages)


def check_mcp(dump):
    server = subprocess.Popen(
        [str(BIN), "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, text=True)
    try:
        request = {"id": 1, "method": "run_histogram",
                   "params": {"heap_path": str(dump), "_meta": {"progressToken": 1}}}
        server.stdin.write(json.dumps(request) + "\n")
        server.stdin.flush()
        events = []
        for line in server.stdout:
            message = json.loads(line)
            if message.get("method") != "notifications/progress":
                break
            events.append(message["params"])
        assert "result" in message, f"MCP: {str(message)[:300]}"
        check_walk("MCP run_histogram", events, [("analyzing", "objects")])
    finally:
        server.terminate()
        server.wait()


def check_server(dump):
    server = subprocess.Popen(
        [str(WEB), str(dump), "--ui", str(REPO / "ui/dist")],
        stdout=subprocess.PIPE, text=True)
    try:
        url, token = server.stdout.readline().strip().split("?token=")

        def invoke(command, args):
            request = urllib.request.Request(
                f"{url}invoke/{command}", data=json.dumps(args).encode(),
                headers={"x-mnemosyne-token": token})
            with urllib.request.urlopen(request, timeout=900) as response:
                return [json.loads(line) for line in response]

        def context(number):
            return {"workspaceId": "progress", "revision": 1, "operationId": f"op-{number}"}

        source = invoke("pick_heap_file", {})[-1]["ok"]["sourceId"]
        loaded = invoke("load_heap_from_source", {"sourceId": source, "context": context(0)})[-1]
        assert "ok" in loaded, f"load: {loaded}"
        lines = invoke("query_heap", {"input": {
            "heapPath": str(dump), "query": 'SELECT @toString FROM "java.lang.String"',
            "context": context(1)}})
        assert "ok" in lines[-1], f"query_heap: {str(lines[-1])[:300]}"
        events = [line["progress"] for line in lines if "progress" in line]
        check_walk("server query_heap", events,
                   [("analyzing", "objects"), ("rendering", "rows")])
    finally:
        server.terminate()
        server.wait()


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
        check_work(dump, work)
        check_mcp(dump)
        check_server(dump)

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
