#!/usr/bin/env python3
"""Cancel of a running query in the local server (ledger P1-45), and progress and
cancel over MCP, named queries included (P1-46, P1-51), and of a whole analysis
(P1-52). MAT headless
cannot cancel, so there is nothing to compare: this checks Mnemosyne by itself.

    python3 scripts/parity/cancel.py DUMP [--others]

--others runs only the cases of P1-57.

DUMP should be large (1 GB), so that each query below runs for seconds. Each one is
cancelled after a while and must answer "cancelled" within a second; then a
short query must still give its rows. The release server and CLI are used
($MNEMOSYNE_WEB and $MNEMOSYNE override them).
"""

import json
import os
import queue
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
BIN = Path(os.environ.get("MNEMOSYNE_WEB", REPO / "tauri/target/release/mnemosyne-web"))

# The path search of all objects, a walk over all objects, and the projection
# of all objects, each cancelled while it is the thing that runs.
CASES = [
    ('SELECT @objectId FROM "*" WHERE @gcRootPath = 1', 2.0),
    ('SELECT @objectId FROM "*" WHERE @gcRootPath = 1', 30.0),
    ('SELECT @objectId FROM "*"', 3.0),
]
LIMIT_SECONDS = 1.0

CLI = Path(os.environ.get("MNEMOSYNE", REPO / "target/release/mnemosyne-cli"))

# One named query over MCP, cancelled in each stage: seconds after the call, or
# seconds after the dominators are done, when the query itself runs.
RETAINED_SET = ("run_show_retained_set",
                {"objects": ["java.lang.Object"], "include_subclasses": True})
MCP_CASES = [("parsing", 1.0), ("reading done, building the graph", 4.0),
             ("building the graph", 6.0), ("dominators", 9.5),
             ("the query", None)]


# A whole analysis with every section, cancelled this long after the dominators
# are done (P1-52). Over MCP, and as an open from the UI.
ANALYZE = ("analyze_heap", {f"enable_{name}": True for name in (
    "classloaders", "threads", "strings", "collections", "top_instances",
    "by_referrer", "duplicate_arrays")})
ANALYSIS_DELAYS = [0.2, 2.0, 3.5]
MCP_ANALYSIS_DELAYS = [0.2, 2.0, 3.5, 4.5, 6.0, 8.0, 10.0, 12.0, 15.0]


# The other long operations, over MCP, cancelled this many seconds after the call
# (P1-57): while the heap is read and in the work after that. Set for the 1 GB
# dump on the machine the row was proven on.
OBJECT = hex(31138512896)
OTHER_CASES = [
    ("detect_leaks", {}, (5.0, 8.5)),
    ("find_gc_path", {"object_id": OBJECT}, (8.0, 15.0, 25.0)),
    ("find_gc_path", {"object_id": OBJECT, "all_paths": True}, (15.0, 40.0)),
    ("find_gc_path", {"by_class": "java.lang.String", "max_paths": 5}, (8.0, 60.0)),
    ("generate_flamegraph", {}, (10.5, 13.0)),
    ("generate_flamegraph", {"root": "class-hierarchy"}, (9.6,)),
    ("generate_flamegraph", {"root": "gc-root-path"}, (10.5, 13.0)),
    ("diff_heaps", {"mode": "class"}, (8.0, 20.0, 24.0)),
    ("diff_heaps", {"mode": "object"}, (8.0, 16.0, 22.0, 30.0, 34.0)),
    # The first question about inbounds turns all references around.
    ("inspect_object", {"object_id": OBJECT}, (9.6,)),
]


class Mcp:
    def __init__(self, dump):
        self.dump = str(dump)
        self.server = subprocess.Popen(
            [str(CLI), "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True)
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.server.stdout:
            self.lines.put(json.loads(line))
        self.lines.put(None)

    def send(self, message):
        self.server.stdin.write(json.dumps(message) + "\n")
        self.server.stdin.flush()

    def call(self, number, tool, args):
        self.send({"id": number, "method": tool, "params": {
            "heap_path": self.dump, "_meta": {"progressToken": number}, **args}})

    def cancel(self, number):
        self.send({"method": "notifications/cancelled", "params": {"requestId": number}})

    def next(self, timeout=900):
        message = self.lines.get(timeout=timeout)
        if message is None:
            sys.exit(f"FAIL MCP the server ended with {self.server.wait()}")
        return message


def answer_of(mcp):
    """The next answer and the progress sent before it."""
    events = []
    while True:
        message = mcp.next()
        if message.get("method") != "notifications/progress":
            return message, events
        events.append(message["params"])


def check_others(dump):
    faults = 0
    mcp = Mcp(dump)
    number = 0
    try:
        for tool, args, delays in OTHER_CASES:
            if tool == "diff_heaps":
                args = {"before": str(dump), "after": str(dump), **args}
            for delay in delays:
                number += 1
                mcp.call(number, tool, args)
                sent = time.monotonic()
                early = None
                while early is None:
                    try:
                        message = mcp.next(max(sent + delay - time.monotonic(), 0))
                    except queue.Empty:
                        break
                    if message.get("method") != "notifications/progress":
                        early = message
                name = f"MCP cancel of {tool} {json.dumps(args if tool != 'diff_heaps' else args['mode'])} after {delay} s"
                if early is not None:
                    faults += 1
                    print(f"FAIL {name}: the call ended first: {str(early)[:200]}")
                    continue
                asked = time.monotonic()
                mcp.cancel(number)
                answer, _ = answer_of(mcp)
                took = time.monotonic() - asked
                ok = is_cancelled(answer) and took <= LIMIT_SECONDS
                faults += not ok
                print(f"{'ok  ' if ok else 'FAIL'} {name}: answered {took:.2f} s later: "
                      f"{'cancelled' if is_cancelled(answer) else str(answer)[:200]}", flush=True)
    finally:
        mcp.server.stdin.close()
        mcp.server.wait()
    return faults


# The same work through the local server, which the desktop app shares.
def check_host(dump):
    faults = 0
    server = subprocess.Popen(
        [str(BIN), str(dump), "--ui", str(REPO / "ui/dist")],
        stdout=subprocess.PIPE, text=True)
    try:
        url, token = server.stdout.readline().strip().split("?token=")
        source = invoke(url, token, "pick_heap_file", {})["ok"]["sourceId"]
        loaded = invoke(url, token, "load_heap_from_source",
                        {"sourceId": source, "context": context(0)})
        if "ok" not in loaded:
            sys.exit(f"load failed: {loaded}")
        cases = [
            ("find_gc_path", {"objectId": OBJECT, "heapPath": str(dump)}, (8.0, 25.0)),
            ("find_all_gc_paths", {"objectId": OBJECT}, (3.0, 30.0)),
            ("generate_desktop_flamegraph", {"input": {"sourceId": source}}, (9.6,)),
            ("diff_objects", {"input": {"beforeKey": str(dump), "afterKey": str(dump)}}, (8.0, 30.0)),
        ]
        number = 0
        for command, args, delays in cases:
            for delay in delays:
                number += 1
                sent_with = json.loads(json.dumps(args))
                sent_with.get("input", sent_with)["context"] = context(number)
                answer = {}
                thread = threading.Thread(
                    target=lambda: answer.update(invoke(url, token, command, sent_with)))
                thread.start()
                thread.join(delay)
                if not thread.is_alive():
                    faults += 1
                    print(f"FAIL {command} ended before {delay} s: {str(answer)[:200]}")
                    continue
                asked = time.monotonic()
                invoke(url, token, "cancel_operation", {"operationId": f"op-{number}"})
                thread.join()
                took = time.monotonic() - asked
                cancelled = "operation_cancelled" in str(answer.get("error", ""))
                ok = cancelled and took <= LIMIT_SECONDS
                faults += not ok
                print(f"{'ok  ' if ok else 'FAIL'} {command}: cancelled after {delay} s, "
                      f"answered {took:.2f} s later: "
                      f"{'cancelled' if cancelled else str(answer)[:200]}", flush=True)
    finally:
        server.terminate()
        server.wait()
    return faults


def is_cancelled(answer):
    return (answer.get("error_details") or {}).get("code") == "operation_cancelled"


def progress_fault(events, number):
    if not events:
        return "no progress"
    if any(e["progressToken"] != number for e in events):
        return "another request's token"
    steps = [e["progress"] for e in events]
    if any(b <= a for a, b in zip(steps, steps[1:])):
        return "progress does not rise"
    for phase in {e["phase"] for e in events}:
        done = [e["completed"] for e in events if e["phase"] == phase]
        total = [e["total"] for e in events if e["phase"] == phase][-1]
        if done != sorted(done) or done[-1] != total:
            return f"{phase} does not rise to its total"
    return None


def check_mcp(dump):
    faults = 0

    def say(ok, text):
        nonlocal faults
        faults += not ok
        print(f"{'ok  ' if ok else 'FAIL'} MCP {text}")

    mcp = Mcp(dump)
    try:
        tool, args = RETAINED_SET
        mcp.call(1, tool, {**args, "limit": 1})
        answer, events = answer_of(mcp)
        fault = None if answer["success"] else answer["error"]
        fault = fault or progress_fault(events, 1)
        say(not fault, f"progress of a whole run: {len(events)} events" +
            (f", {fault}" if fault else ""))

        for number, (stage, after) in enumerate(MCP_CASES, 2):
            mcp.call(number, tool, args)
            sent = time.monotonic()
            early = None
            while early is None:
                wait = 900 if after is None else sent + after - time.monotonic()
                try:
                    message = mcp.next(max(wait, 0))
                except queue.Empty:
                    break
                if message.get("method") != "notifications/progress":
                    early = message
                    continue
                params = message["params"]
                if after is None and params["phase"] == "computing-dominators" \
                        and params["completed"] == params["total"]:
                    time.sleep(0.2)
                    break
            if early is not None:
                say(False, f"cancel during {stage}: the call ended first")
                continue
            asked = time.monotonic()
            mcp.cancel(number)
            answer, _ = answer_of(mcp)
            took = time.monotonic() - asked
            say(is_cancelled(answer) and took <= LIMIT_SECONDS,
                f"cancel during {stage}: answered {took:.2f} s later: "
                f"{'cancelled' if is_cancelled(answer) else str(answer)[:200]}")

        number = 30
        for delay in MCP_ANALYSIS_DELAYS:
            number += 1
            mcp.call(number, ANALYZE[0], ANALYZE[1])
            early = None
            while early is None:
                message = mcp.next()
                if message.get("method") != "notifications/progress":
                    early = message
                    continue
                params = message["params"]
                if params["phase"] == "computing-dominators" \
                        and params["completed"] == params["total"]:
                    break
            stage = f"analyze_heap {delay} s after the dominators"
            if early is None:
                try:
                    early = mcp.next(delay)
                    while early.get("method") == "notifications/progress":
                        early = mcp.next(delay)
                except queue.Empty:
                    early = None
            if early is not None:
                say(False, f"cancel of {stage}: the call ended first")
                continue
            asked = time.monotonic()
            mcp.cancel(number)
            answer, _ = answer_of(mcp)
            took = time.monotonic() - asked
            say(is_cancelled(answer) and took <= LIMIT_SECONDS,
                f"cancel of {stage}: answered {took:.2f} s later: "
                f"{'cancelled' if is_cancelled(answer) else str(answer)[:200]}")

        # A request still waiting for its turn is cancelled too.
        mcp.call(20, "run_histogram", {"limit": 3})
        mcp.call(21, "run_histogram", {"limit": 3})
        mcp.cancel(21)
        first, _ = answer_of(mcp)
        asked = time.monotonic()
        second, events = answer_of(mcp)
        say(first["success"] and len(first["result"]["rows"]) == 3,
            "a query after the cancels gives its rows")
        say(second["id"] == 21 and is_cancelled(second) and not events
            and time.monotonic() - asked <= LIMIT_SECONDS,
            "a waiting request is cancelled without running")
    finally:
        mcp.server.stdin.close()
        mcp.server.wait()
    return faults


def invoke(url, token, command, args):
    """The command's answer: its last JSON line."""
    request = urllib.request.Request(
        f"{url}invoke/{command}",
        data=json.dumps(args).encode(),
        headers={"x-mnemosyne-token": token},
    )
    with urllib.request.urlopen(request, timeout=900) as response:
        last = None
        for line in response:
            last = line
    return json.loads(last)


def context(number):
    return {"workspaceId": "cancel", "revision": 1, "operationId": f"op-{number}"}


def check_open(url, token, source):
    """A cancel while an open from the UI is analyzing."""
    faults = 0
    for number, delay in enumerate(ANALYSIS_DELAYS):
        operation = 200 + number
        request = urllib.request.Request(
            f"{url}invoke/run_desktop_analysis",
            data=json.dumps({"input": {"sourceId": source,
                                       "context": context(operation)}}).encode(),
            headers={"x-mnemosyne-token": token})
        sent = []

        def cancel():
            sent.append(time.monotonic())
            invoke(url, token, "cancel_operation", {"operationId": f"op-{operation}"})

        timer = None
        with urllib.request.urlopen(request, timeout=900) as response:
            for line in response:
                message = json.loads(line)
                progress = message.get("progress")
                if progress and progress["phase"] == "analyzing" and not timer:
                    timer = threading.Timer(delay, cancel)
                    timer.start()
        took = time.monotonic() - sent[0] if sent else None
        if timer:
            timer.cancel()
        cancelled = "operation_cancelled" in str(message.get("error", ""))
        ok = cancelled and took is not None and took <= LIMIT_SECONDS
        faults += not ok
        said = "ended first" if took is None else f"answered {took:.2f} s later"
        print(f"{'ok  ' if ok else 'FAIL'} open: cancel {delay} s into the analyses, {said}"
              f"{': cancelled' if cancelled else ''}")
    return faults


def main():
    others = "--others" in sys.argv
    paths = [arg for arg in sys.argv[1:] if arg != "--others"]
    if len(paths) != 1:
        sys.exit(__doc__)
    dump = Path(paths[0]).resolve()
    if others:
        sys.exit(1 if check_others(dump) + check_host(dump) else 0)
    server = subprocess.Popen(
        [str(BIN), str(dump), "--ui", str(REPO / "ui/dist")],
        stdout=subprocess.PIPE, text=True,
    )
    faults = 0
    try:
        url, token = server.stdout.readline().strip().split("?token=")
        source = invoke(url, token, "pick_heap_file", {})["ok"]["sourceId"]
        loaded = invoke(url, token, "load_heap_from_source",
                        {"sourceId": source, "context": context(0)})
        if "ok" not in loaded:
            sys.exit(f"load failed: {loaded}")

        def query(text, number):
            return invoke(url, token, "query_heap", {"input": {
                "heapPath": str(dump), "query": text, "context": context(number)}})

        for number, (text, after) in enumerate(CASES, 1):
            answer = {}
            thread = threading.Thread(
                target=lambda: answer.update(query(text, number)))
            thread.start()
            thread.join(after)
            if not thread.is_alive():
                print(f"FAIL {text}: ended before {after} s, nothing to cancel")
                faults += 1
                continue
            sent = time.monotonic()
            invoke(url, token, "cancel_operation", {"operationId": f"op-{number}"})
            thread.join()
            took = time.monotonic() - sent
            cancelled = "operation_cancelled" in str(answer.get("error", ""))
            ok = cancelled and took <= LIMIT_SECONDS
            faults += not ok
            result = "cancelled" if cancelled else str(answer)[:200]
            print(f"{'ok  ' if ok else 'FAIL'} {text}: cancelled after {after} s, "
                  f"answered {took:.2f} s later: {result}")

        faults += check_open(url, token, source)
        # A cancelled open leaves no heap loaded.
        invoke(url, token, "load_heap_from_source",
               {"sourceId": source, "context": context(100)})

        answer = query('SELECT @objectId FROM "*" LIMIT 3', 99)
        rows = answer.get("ok", {}).get("data", answer.get("ok", {})).get("rows", [])
        ok = len(rows) == 3
        faults += not ok
        print(f"{'ok  ' if ok else 'FAIL'} a query after the cancels gives {len(rows)} rows")
    finally:
        server.terminate()
        server.wait()
    faults += check_mcp(dump)
    faults += check_others(dump) + check_host(dump)
    sys.exit(1 if faults else 0)


if __name__ == "__main__":
    main()
