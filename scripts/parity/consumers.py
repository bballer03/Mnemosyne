"""diff.py's comparison of `top_consumers` with MAT's top_consumers_html (P3-04).

It takes diff.py's module as `d`, and leaks.py's helpers for MAT's pages.
"""

import json
import re

from leaks import address, class_of_label, mat_pages, number, table_rows

# (threshold, set): None is the default of 1 percent and the whole heap.
CASES = ((None, None), (5, None), (None, r"java\.util\..*"), (None, "java.lang.String"))

PARTS = (None, "by_class", "by_class_loader", "by_package")

LOADER = "<system class loader>"

BRANCH = re.compile(r"^((?:\|  |   |\|- |'- )*)(.*?)\s*$")


def package_paths(text):
    """(path, retained, share, top dominators) of MAT's package tree."""
    path, rows = [], []
    for cells in table_rows(text):
        prefix, name = BRANCH.match(cells[0]).groups()
        if name.startswith("Total:"):
            continue
        del path[len(prefix) // 3:]
        path.append(name)
        rows.append((tuple(path), number(cells[1]), cells[2].strip(), number(cells[3])))
    return rows


def mat_parts(d, dump, command):
    return mat_parts_of(mat_pages(d, dump, command))


def mat_parts_of(pages):
    """{part: rows}; a part MAT gives no table for is empty."""
    found = {part: [] for part in PARTS}
    for _, _, text in pages:
        header = next((line for line in text.splitlines() if "|" in line), "")
        names = [name.strip() for name in header.split("|")]
        if names[:2] == ["Class Name", "Shallow Heap"]:
            found[None] = [(address(r[0]), class_of_label(r[0]), number(r[1]), number(r[2]))
                           for r in table_rows(text)]
        elif names[0] == "Label":
            rows = table_rows(text)
            loaders = all(address(r[0]) is not None or r[0].strip() == LOADER for r in rows)
            part = "by_class_loader" if loaders else "by_class"
            found[part] = [((address(r[0]) or 0) if loaders else r[0].strip(),
                            *map(number, r[1:4]), r[4].strip()) for r in rows]
        elif names[0] == "Package":
            found["by_package"] = package_paths(text)
    return found


def shown(cell):
    if cell == "Null":
        return "null"
    kind, value = next(iter(cell.items()))
    if kind == "Id":
        return f"0x{value:08X}"
    if kind == "Share":
        return f"{value[0] * 100 / max(value[1], 1):.2f}%"
    return str(value)


def ask(d, requests):
    """The results of several requests to one `serve`."""
    lines = "".join(json.dumps({"id": at, "method": "run_top_consumers", "params": params}) + "\n"
                    for at, params in enumerate(requests))
    reply = d.subprocess.run([str(d.BIN), "serve"], capture_output=True, text=True,
                             check=True, input=lines)
    answers = {a["id"]: a for a in map(json.loads, filter(None, reply.stdout.split("\n"))) if "id" in a}
    for at in range(len(requests)):
        if not answers.get(at, {}).get("success"):
            raise d.ToolError(f"run_top_consumers {requests[at]}: {answers.get(at)}")
    return [answers[at]["result"] for at in range(len(requests))]


def ours(d, dump, part, threshold, objects):
    """The part's rows, as cells by column, with the top level checked against
    `run`. A package tree is read level by level, its rows led by their path."""
    flags = ([f"-{part}"] if part else []) + ([f"-threshold={threshold}"] if threshold else [])
    params = {"heap_path": str(dump), "limit": 100000}
    params.update({part: True} if part else {})
    params.update({"threshold": threshold} if threshold else {})
    params.update({"objects": [objects]} if objects else {})
    if d.KEEP_OURS:
        params["keep_unreachable"] = True

    out = dump.parent / "consumers.txt"
    command = ["top_consumers", *flags, *([objects] if objects else [])]
    d.run([str(d.BIN), "run", str(dump), *d.KEEP_OURS, *command], out)
    listed = out.read_text().partition("Matched:")[2].splitlines()[1:]

    rows, level = [], [((), [])]  # (path of names, path of row numbers)
    while level:
        below = []
        for (names, expand), result in zip(level, ask(d, [{**params, "expand": e} for _, e in level])):
            if "more" in result:
                raise d.ToolError(f"{command}: more rows than asked for")
            if not expand:
                tool = [" | ".join(map(shown, cells)) for cells in result["rows"]]
                if "\n".join(tool).splitlines() != [l for l in listed if not l.startswith("Total:")]:
                    raise d.ToolError(f"run_top_consumers and `run` differ for {command}")
            for at, cells in enumerate(result["rows"]):
                cells = {c["name"]: None if v == "Null" else next(iter(v.values()))
                         for c, v in zip(result["columns"], cells)}
                if "retained_share" in cells:
                    part_, whole = cells["retained_share"]
                    cells["share"] = shown({"Share": (part_, whole)})
                if part == "by_package":
                    path = (*names, cells["package"])
                    cells["path"] = path
                    if result["has_children"][at]:
                        below.append((path, [*expand, at + 1]))
                rows.append(cells)
        level = below
    return rows


def as_mat(part, row):
    if part is None:
        return (row["address"], class_of_label(row["class"]), row["shallow_size"], row["retained_size"])
    if part == "by_package":
        return (row["path"], row["retained_size"], row["share"], row["top_dominators"])
    name = row["name"]
    if part == "by_class_loader":
        name = address(name) or 0
    return (name, row["objects"], row["shallow_size"], row["retained_size"], row["share"])


def diff_top_consumers(d, dump):
    faults = []
    for threshold, objects in CASES:
        command = " ".join(["top_consumers_html", *([f"-t {threshold}"] if threshold else []),
                            *([objects] if objects else [])])
        mat = mat_parts(d, dump, command)
        for part in PARTS:
            rows = ours(d, dump, part, threshold, objects)
            expected = sorted(mat[part], key=str)
            have = sorted((as_mat(part, row) for row in rows), key=str)
            if expected != have:
                faults.append((f"{command} {part or 'objects'}", expected[:8], have[:8]))
            sizes = [row["retained_size"] for row in rows]
            if part != "by_package" and sizes != sorted(sizes, reverse=True):
                faults.append((f"{command} {part or 'objects'} order", "largest first", sizes[:8]))
    return faults
