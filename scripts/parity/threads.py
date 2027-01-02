"""diff.py's comparison of the thread queries with MAT's (P4-01 to P4-03).

It takes diff.py's module as `d`.
"""

import json
import re

import leaks

# Only these have rows in every dump that has threads: MAT takes a class name as
# the instances of exactly that class.
CLASS = "java.lang.Thread"
COLUMNS = ["object", "name", "shallow_size", "retained_size", "max_locals_retained",
           "context_class_loader", "is_daemon", "priority", "state", "state_value"]


def ask(d, dump, name, objects=None, expand=None):
    """The reply of the query's MCP tool."""
    params = {"heap_path": str(dump), "limit": 100000}
    if objects:
        params["objects"] = objects
    if expand:
        params["expand"] = expand
    if d.KEEP_OURS:
        params["keep_unreachable"] = True
    reply = d.subprocess.run(
        [str(d.BIN), "serve"], capture_output=True, text=True, check=True,
        input=json.dumps({"id": 1, "method": "run_" + name, "params": params}) + "\n")
    return json.loads(reply.stdout.rstrip("\n").split("\n")[-1])


def cells(answer):
    return [[None if c == "Null" else next(iter(c.values())) for c in row]
            for row in answer["result"]["rows"]]


def text(value):
    """A cell as MAT writes it: its addresses lower case and without leading
    zeros, and a line break as its escape."""
    if value is None:
        return ""
    return re.sub(r" @ 0x([0-9A-F]+)", lambda m: f" @ 0x{int(m[1], 16):x}",
                  str(value).replace("\n", "\\u000a"))


def overview(d, dump):
    return cells(ask(d, dump, "thread_overview"))


def diff_thread_overview(d, dump):
    rows = [list(map(text, row)) for row in overview(d, dump)]
    page = d.mat_query(dump, "thread_overview")
    # MAT's CSV has an empty last column, and the state value in decimal,
    # which its other formats write in hex.
    theirs = [list(r[:9]) + [f"0x{int(r[9]):x}" if r[9] else ""]
              for r in d.csv_rows(page)] if page else []
    # Checks that `run` and the MCP tool agree, and the totals.
    d.our_rows(dump, ["thread_overview"])
    if theirs == rows:
        return []
    at = next((i for i, (a, b) in enumerate(zip(theirs, rows)) if a != b), min(len(theirs), len(rows)))
    return [(f"thread_overview ({len(theirs)} vs {len(rows)} rows), row {at}",
             theirs[at:at + 1], rows[at:at + 1])]


def mat_frames(d, dump):
    """{thread address: (frame lines, {(frame, local address)})} of the file MAT
    writes on parse, or None if the dump has no stack traces."""
    files = sorted((dump.parent / "mat").glob("*.threads"))
    if not files:
        return None
    found, thread = {}, None
    for line in d.real_names(dump.parent / "mat", files[0].read_text()).splitlines():
        if line.startswith("Thread 0x"):
            thread = found[int(line.split()[1], 16)] = ([], set())
        elif line.startswith("  at "):
            thread[0].append(line.strip())
        elif match := re.match(r"\s+objectId=0x(\w+), line=(\d+)", line):
            thread[1].add((int(match[2]), int(match[1], 16)))
    return found


def address(label):
    return int(label.rsplit(" @ ", 1)[1], 16)


def diff_thread_frames(d, dump):
    """The frames and locals under each thread against MAT's `.threads` file."""
    top = ask(d, dump, "thread_overview")
    theirs = mat_frames(d, dump) or {}
    ours = {}
    for at, thread in enumerate(cells(top)):
        if not top["result"]["has_children"][at]:
            continue
        below = ask(d, dump, "thread_overview", expand=[at + 1])
        frames, held = ours[address(thread[0])] = ([], set())
        for number, frame in enumerate(cells(below)):
            frames.append(frame[0])
            if below["result"]["has_children"][number]:
                local = cells(ask(d, dump, "thread_overview", expand=[at + 1, number + 1]))
                held.update((number, address(row[0])) for row in local)
                retained = max(row[3] for row in local)
            else:
                retained = None
            if frame[4] != retained:
                return [("thread locals' retained", frame[4], retained)]
    theirs = {k: ([first_dump_line(f) for f in v[0]], v[1]) for k, v in theirs.items()}
    # MAT's file also names threads with no frames, and may hold locals of
    # objects that are gone.
    theirs = {k: v for k, v in theirs.items() if v[0]}
    faults = []
    if set(theirs) != set(ours):
        faults.append(("threads with stacks", sorted(map(hex, set(theirs) - set(ours)))[:8],
                       sorted(map(hex, set(ours) - set(theirs)))[:8]))
    for thread in set(theirs) & set(ours):
        for what, a, b in zip(("frames", "locals"), theirs[thread], ours[thread]):
            if a != b:
                only = (sorted(set(a) - set(b))[:4], sorted(set(b) - set(a))[:4])
                faults.append((f"{what} of {thread:#x}", *only))
    return faults[:5]


def first_dump_line(line):
    """MAT's frame line, set right for the two-heap dump. A file's stack records
    are shared by its heaps and MAT keeps the last, so with the first heap read
    it shows where the second dump was taken (TwoHeaps.java line 26). The first
    was taken at line 19, which is what we show."""
    return line.replace("(TwoHeaps.java:26)", "(TwoHeaps.java:19)")


def mat_details(pages):
    """[(properties, stack lines)] of MAT's `thread_details` pages."""
    found = []
    for _, name, page in pages:
        if name == "Thread_Properties":
            rows = [line.split("|", 1) for line in page.splitlines() if "|" in line]
            found.append(([value.strip() for _, value in rows[1:-1]], []))
        elif name == "Thread_Stack":
            found[-1][1].extend(line.strip() for line in page.splitlines()
                                if line.startswith("  at "))
    return found


def our_details(rows):
    found = []
    for name, value in rows:
        if name == "object":
            found.append(([], []))
        if name == "stack":
            found[-1][1].append(text(value))
        else:
            shown = f"{value:,}" if name.endswith("_size") else text(value)
            found[-1][0].append(shown.strip())
    return found


def diff_thread_details(d, dump):
    answer = ask(d, dump, "thread_details", [CLASS])
    stacks = ask(d, dump, "thread_stack", [CLASS])
    if not overview(d, dump):
        return []
    theirs = mat_details(leaks.mat_pages(d, dump, f"thread_details {CLASS}"))
    theirs = [(facts, [first_dump_line(f) for f in stack]) for facts, stack in theirs]
    ours = our_details(cells(answer))
    d.our_rows(dump, ["thread_details", CLASS])
    faults = []
    if theirs != ours:
        at = next((i for i, (a, b) in enumerate(zip(theirs, ours)) if a != b), min(len(theirs), len(ours)))
        faults.append((f"thread_details ({len(theirs)} vs {len(ours)}), thread {at}",
                       theirs[at:at + 1], ours[at:at + 1]))
    page = "\n".join(p for _, _, p in leaks.mat_pages(d, dump, f"thread_stack {CLASS}"))
    mine = [text(row[0]).strip() for row in cells(stacks)] if stacks.get("success") else []
    if missing := re.search(r"Thread stack unavailable for thread 0x(\w+)", page):
        # MAT gives up at a thread without a stack; ours must say it has none,
        # for all the threads or for that one.
        if "not available" in json.dumps(stacks) and not mine:
            return faults
        at = next((i for i, line in enumerate(mine)
                   if f"@ 0x{int(missing[1], 16):x} :" in line), None)
        if at is None or mine[at + 1] != "not available":
            faults.append(("thread_stack", missing[0], mine[:4]))
        return faults
    d.our_rows(dump, ["thread_stack", CLASS])
    mat = [first_dump_line(line.strip()) for line in page.splitlines() if line.strip()]
    if mine != mat:
        at = next((i for i, (a, b) in enumerate(zip(mat, mine)) if a != b), min(len(mat), len(mine)))
        faults.append((f"thread_stack ({len(mat)} vs {len(mine)} lines), line {at}",
                       mat[at:at + 2], mine[at:at + 2]))
    return faults
