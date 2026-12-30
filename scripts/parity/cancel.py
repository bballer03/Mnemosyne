#!/usr/bin/env python3
"""Cancel of a running query in the local server (ledger P1-45). MAT headless
cannot cancel, so there is nothing to compare: this checks Mnemosyne by itself.

    python3 scripts/parity/cancel.py DUMP

DUMP should be large, so that each query below runs for seconds. Each one is
cancelled after a while and must answer "cancelled" within a second; then a
short query must still give its rows. The release server is used
($MNEMOSYNE_WEB overrides it).
"""

import json
import os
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


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    dump = Path(sys.argv[1]).resolve()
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

        answer = query('SELECT @objectId FROM "*" LIMIT 3', 99)
        rows = answer.get("ok", {}).get("data", answer.get("ok", {})).get("rows", [])
        ok = len(rows) == 3
        faults += not ok
        print(f"{'ok  ' if ok else 'FAIL'} a query after the cancels gives {len(rows)} rows")
    finally:
        server.terminate()
        server.wait()
    sys.exit(1 if faults else 0)


if __name__ == "__main__":
    main()
