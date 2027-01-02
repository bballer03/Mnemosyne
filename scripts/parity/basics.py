"""diff.py's comparison of `unreachable_objects` and `system_properties` with
MAT's queries of the same names (P3-09, P3-10).

It takes diff.py's module as `d`.
"""

import json
import re

KEPT = "no unreachable objects removed (kept)"


def ask(d, dump, name):
    """The answer of the query's MCP tool, whose cells hold whole texts."""
    params = {"heap_path": str(dump), "limit": 100000}
    if d.KEEP_OURS:
        params["keep_unreachable"] = True
    reply = d.subprocess.run(
        [str(d.BIN), "serve"], capture_output=True, text=True, check=True,
        input=json.dumps({"id": 1, "method": "run_" + name, "params": params}) + "\n")
    return json.loads(reply.stdout.rstrip("\n").split("\n")[-1])


def cells(answer):
    return [[None if c == "Null" else next(iter(c.values())) for c in row]
            for row in answer["result"]["rows"]]


def diff_unreachable_objects(d, dump):
    if d.KEEP_OURS:
        answer = ask(d, dump, "unreachable_objects")
        if answer.get("success") or KEPT not in json.dumps(answer):
            return [("unreachable_objects", KEPT, str(answer)[:300])]
        return []
    theirs = [(r[0], int(r[1]), int(r[2]))
              for r in d.csv_rows(d.mat_query(dump, "unreachable_objects"))]
    # Checks that `run` and the MCP tool agree, and the totals.
    d.our_rows(dump, ["unreachable_objects"])
    ours = [tuple(row) for row in cells(ask(d, dump, "unreachable_objects"))]
    faults = []
    if sorted(theirs) != sorted(ours):
        faults.append((f"unreachable_objects ({len(theirs)} vs {len(ours)} rows)",
                       sorted(set(theirs) - set(ours))[:8], sorted(set(ours) - set(theirs))[:8]))
    sizes = [row[2] for row in ours]
    if sizes != sorted(sizes, reverse=True):
        faults.append(("unreachable_objects order", "largest first", sizes[:8]))
    return faults


def entry(row):
    """A row as MAT writes it: its address without leading zeros, and the
    control characters of a text as `\\uxxxx`."""
    collection, key, value = row[:3]
    name, address = collection.rsplit(" @ ", 1)
    # MAT writes "<null>" for no text.
    plain = lambda t: None if t in (None, "<null>") else re.sub(r"[\x00-\x1f]", lambda m: f"\\u{ord(m[0]):04x}", t)
    return (name, int(address, 16), plain(key), plain(value))


def diff_system_properties(d, dump):
    answer = ask(d, dump, "system_properties")
    try:
        page = d.mat_query(dump, "system_properties")
    except d.ToolError as failure:
        # MAT gives no table for a dump without java.lang.System: then ours
        # must say why it has none.
        if not answer.get("success") and "not available" in json.dumps(answer):
            return []
        return [("system_properties", str(failure)[-200:], str(answer)[:300])]
    theirs = [entry(r) for r in d.csv_rows(page)]
    if not answer.get("success"):
        return [] if not theirs else [("system_properties", len(theirs), str(answer)[:300])]
    ours = [entry(row) for row in cells(answer)]
    # MAT cuts a text after 1,024 characters; ours is whole.
    ours = [row[:3] + (row[3][:1024] + "...",) if row[3] and len(row[3]) > 1024 else row
            for row in ours]
    if theirs == ours:
        # A value with a line break splits a line of `run`, so our_rows is
        # asked only for what it can read: that `run` and the tool agree.
        d.our_rows(dump, ["system_properties"])
        return []
    at = next((i for i, (a, b) in enumerate(zip(theirs, ours)) if a != b), min(len(theirs), len(ours)))
    return [(f"system_properties ({len(theirs)} vs {len(ours)} rows), row {at}",
             theirs[at:at + 1], ours[at:at + 1])]
