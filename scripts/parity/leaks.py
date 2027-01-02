"""diff.py's comparison of the leak queries (P3-02, P3-03).

`find_leaks`, `big_drops_in_dominator_tree` and `reference_leak` against MAT's tables of the same names. It takes diff.py's module as
`d`, for its MAT runs and its cache.
"""

import json
import re
import shutil

FIND_THRESHOLDS = (None, 5, 1)

ADDRESS = re.compile(r"@ (0x[0-9a-fA-F]+)")


# One row of the big drops table. The labels can hold `|`, the numbers cannot.
DROP = re.compile(r"^(.*?)\|\s*([\d,]+) \|\s*([\d,]+) \|(.*)\|\s*([\d,]+)$")


def number(text):
    digits = text.replace(",", "").replace(">=", "").strip()
    return int(digits) if digits else None


def address(text):
    found = ADDRESS.search(text)
    return int(found[1], 16) if found else None


def mat_pages(d, dump, command):
    """[(number, name, text)]: every text page of one MAT report, in its order."""
    home = dump.parent / "mat"
    command = d.shown_names(home, command)
    answer = home / "answers" / f"{d.digest(command, 'pages')}.json"
    if not answer.exists():
        resolved = home.resolve()
        for old in resolved.glob("*_Query*"):
            shutil.rmtree(old) if old.is_dir() else old.unlink()
        several = (home / "several-snapshots").exists()
        d.run([str(d.MAT), d.mat_dump(resolved), *d.KEEP_MAT, "-data",
               str(resolved / "workspace"), f"-command={command}", "-format=txt", "-unzip",
               *([f"-snapshot_identifier={d.FIRST_SNAPSHOT}"] if several else []),
               "org.eclipse.mat.api:query"], home / "mat.log", d.mat_env())
        pages = []
        for page in resolved.glob("*_Query/pages/*.txt"):
            name = re.fullmatch(r"(.*?)(\d+)", page.stem)
            pages.append((int(name[2]), name[1].rstrip("_"), page.read_text()))
        if not pages and "Nothing" not in (home / "mat.log").read_text():
            raise d.ToolError(f"MAT gave no pages for {command!r}:\n"
                              + (home / "mat.log").read_text()[-2000:])
        answer.parent.mkdir(exist_ok=True)
        partial = answer.with_suffix(".partial")
        partial.write_text(json.dumps(sorted(pages)))
        partial.replace(answer)
    return [(n, name, d.real_names(home, text)) for n, name, text in json.loads(answer.read_text())]


def table_rows(text):
    """The cells of each data line of a text table, its header and totals left
    out. A tree draws with `|` too, so cells are counted from the right."""
    lines = text.splitlines()
    header = next((at for at, line in enumerate(lines) if "|" in line), None)
    if header is None:
        return []
    columns = lines[header].count("|")
    rows = [line.rsplit("|", columns) for line in lines[header + 1:] if line.count("|") >= columns]
    return [row for row in rows if not row[0].lstrip("|' -").startswith("Total:")]


def class_of_label(label):
    """The class name in `class X @ 0x1`, `X[3] @ 0x1  value` and the like."""
    name = ADDRESS.split(label)[0].strip().removeprefix("class ")
    return re.sub(r"\[\d+\]", "[]", name)


# -- our answer ---------------------------------------------------------------

def ours(d, dump, query, flags=()):
    """The rows of the query's MCP tool, checked against `run`. `flags` are
    (name, value) pairs."""
    arguments = [query] + [f"-{name}={value}" for name, value in flags]
    params = {"heap_path": str(dump), "limit": 100000, **dict(flags)}
    if d.KEEP_OURS:
        params["keep_unreachable"] = True
    out = dump.parent / "leaks.txt"
    d.run([str(d.BIN), "run", str(dump), *d.KEEP_OURS, *arguments], out)
    reply = d.subprocess.run(
        [str(d.BIN), "serve"], capture_output=True, text=True, check=True,
        input=json.dumps({"id": 1, "method": "run_" + query, "params": params}) + "\n")
    answer = json.loads(reply.stdout.rstrip("\n").split("\n")[-1])
    if not answer.get("success"):
        raise d.ToolError(f"run_{query} failed: {answer}")
    result = answer["result"]
    rows = [[None if cell == "Null" else next(iter(cell.values())) for cell in cells]
            for cells in result["rows"]]

    def shown(cell):
        if cell == "Null":
            return "null"
        kind, value = next(iter(cell.items()))
        if kind == "Id":
            return f"0x{value:08X}"
        if kind == "Share":
            return f"{value[0] * 100 / max(value[1], 1):.2f}%"
        return str(value)

    tool = [" | ".join(map(shown, cells)) for cells in result["rows"]]
    listed = out.read_text().partition("Matched:")[2].splitlines()[1:]
    if "\n".join(tool).splitlines() != [l for l in listed if not l.startswith("Total:")]:
        raise d.ToolError(f"run_{query} and `run {query}` differ")
    return rows


# -- find_leaks ---------------------------------------------------------------

def diff_find_leaks(d, dump):
    faults = []
    for threshold in FIND_THRESHOLDS:
        command = "find_leaks" + (f" -threshold_percent {threshold}" if threshold else "")
        pages = mat_pages(d, dump, command)
        mat = []
        for _, _, text in pages:
            for row in table_rows(text):
                suspect, count = row[0].strip(), number(row[1])
                who = class_of_label(suspect) if count > 1 else address(suspect)
                point = address(row[4])
                # MAT writes 0 retained where it found no accumulation point.
                kept = number(row[5]) if point else number(row[5]) or None
                mat.append((who, count, number(row[2]), point, kept))
        flags = [("threshold", threshold)] if threshold else []
        rows = ours(d, dump, "find_leaks", flags)
        have = [(r[0] if r[2] > 1 else r[1], r[2], r[3], r[5], r[7]) for r in rows]
        if sorted(mat, key=str) != sorted(have, key=str):
            faults.append((command, sorted(mat, key=str), sorted(have, key=str)))
    return faults


# -- big_drops_in_dominator_tree ----------------------------------------------

# None is the default pattern; the others make other objects the dominators.
DROP_SKIPS = (None, "x", ".*")


def diff_big_drops(d, dump):
    """The top level of the tree only: MAT's text report prints no rows under it."""
    faults = []
    for skip in DROP_SKIPS:
        command = "big_drops_in_dominator_tree" + (f" -skip {skip}" if skip else "")
        mat = [(address(row[1]), number(row[2]), number(row[3]), address(row[4]), number(row[5]))
               for _, _, text in mat_pages(d, dump, command)
               for row in filter(None, map(DROP.match, text.split("\n")))
               if not row[1].startswith("Total:")]
        flags = [("skip", skip)] if skip else []
        have = [(r[0], r[2], r[3], r[4], r[6])
                for r in ours(d, dump, "big_drops_in_dominator_tree", flags)]
        if mat != have:
            faults.append((command, mat, have))
    return faults


# -- reference_leak -----------------------------------------------------------

# Weak maps hold their values strongly, and they often reach back to the key.
REFERENCE_CLASSES = ("java.util.WeakHashMap$Entry", "java.lang.ref.WeakReference",
                     "java.lang.ref.SoftReference", "java.lang.ThreadLocal$ThreadLocalMap$Entry")

NO_LEAK = re.compile(r"No strong paths to referents found from ([\d,]+) reference objects")

# A line of the merged tree: its indent, then class and the three numbers.
MERGED = re.compile(r"^([ |'-]*)([^ |'-].*?)\s*\|\s*([\d,]+) \|\s*([\d,]+) \|\s*([\d,]+)$")

# A line of the tree MAT gives for one leaking referent: its indent, then the
# object, referents, its own shallow size, that of the referents, and retained.
SINGLE = re.compile(r"^([ |'-]*)([^ |'-].*?)\s*\|\s*([\d,]+) \|\s*([\d,]+) \|\s*([\d,]+) \|[\s\d,]*$")


def merged_of_mat(pages):
    """(column of our rows that names a place, MAT's merged tree as (depth, place,
    objects, referents, shallow)). The places are classes, but objects when only
    one referent leaks."""
    def lines(title, pattern):
        return [m for _, name, page in pages if name.startswith(title)
                for m in filter(None, map(pattern.match, page.splitlines()))
                if not m[2].startswith("Total:")]

    classes = [(len(m[1]) // 3, m[2], number(m[3]), number(m[4]), number(m[5]))
               for m in lines("Common_paths", MERGED)]
    objects = [(len(m[1]) // 3, f"0x{address(m[2]):08X}", 1, number(m[3]), number(m[5]))
               for m in lines("Path_to_referent", SINGLE)]
    return (1, objects) if objects else (0, classes)


def merged_ours(d, dump, command, top, column, of_mat):
    """The merged tree under our row `top`, opened where MAT's report opens it,
    as `merged_of_mat` gives it. Rows are found by their place, in `column`, as
    rows with equal numbers have no order in MAT."""
    out, places, seen = [], [], {}
    for depth, name, *_ in of_mat:
        places = places[:depth]
        path = (top, *places)
        if path not in seen:
            seen[path] = [line.split(" | ") for line in d.our_rows(dump, command, expand=path)]
        found = [at for at, row in enumerate(seen[path], 1) if row[column] == name]
        if len(found) != 1:
            out.append((depth, name, "rows of this place", len(found)))
            break
        places.append(found[0])
        _, _, objects, referents, shallow = seen[path][found[0] - 1]
        out.append((depth, name, int(objects), int(referents), int(shallow)))
    # Rows MAT does not have at the top.
    at_top = sum(1 for line in of_mat if line[0] == 0)
    if seen.get((top,)) is not None and len(seen[(top,)]) != at_top:
        out.append(("rows at the top", len(seen[(top,)])))
    return out


def diff_reference_leak(d, dump):
    faults = []
    for name in REFERENCE_CLASSES:
        command = ["reference_leak", name]
        cells = [line.split(" | ") for line in d.our_rows(dump, command)]
        pages = mat_pages(d, dump, " ".join(command))
        column, mat = merged_of_mat(pages)
        if not mat:
            none = NO_LEAK.search("\n".join(page for _, _, page in pages))
            # MAT gives no message where the dump has no such class.
            mat = (number(none[1]) if none else 0, 1)
            have = (int(cells[0][2]), len(cells))
            if mat != have:
                faults.append((name, mat, have))
            continue
        have = merged_ours(d, dump, command, len(cells), column, mat)
        if mat != have:
            faults.append((name, mat, have))
        examples = [sorted({int(a, 16) for a in ADDRESS.findall(page)})
                    for _, title, page in pages if title.startswith("Two_paths")]
        ours_examples = [sorted({int(line.split(" | ")[1], 16)
                                 for line in d.our_rows(dump, command, expand=(at,))})
                         for at in range(2, len(cells))]
        if examples != ours_examples:
            faults.append((name + " (examples)", examples, ours_examples))
    return faults
