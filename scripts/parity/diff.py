#!/usr/bin/env python3
"""Compare Mnemosyne with Eclipse MAT on the same heap dumps.

Usage: scripts/parity/diff.py [options] DUMP.hprof [DUMP.hprof ...]

--keep-unreachable makes both tools keep the unreachable objects.
--jobs N compares N dumps at the same time (default 4).
--fresh-mat asks MAT again instead of using its earlier answers.

scripts/parity/dumps.py builds the reference dump set.

MAT's answers and indexes are kept in target/parity-mat, because they depend only
on the dump, the MAT build and the query, which together name the folder and file.
Mnemosyne always runs again, on a copy of the dump. MAT is taken from $MAT_HOME (default ../mat-app) and
Mnemosyne from $MNEMOSYNE_BIN (default target/release/mnemosyne-cli).

Exit status: 0 everything equal, 1 differences, 2 a tool failed.
"""

import argparse
import csv
import fcntl
import hashlib
import io
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
MAT = Path(os.environ.get("MAT_HOME", REPO.parent / "mat-app")) / "ParseHeapDump.sh"
BIN = Path(os.environ.get("MNEMOSYNE_BIN", REPO / "target/release/mnemosyne-cli"))

MAT_CACHE = REPO / "target/parity-mat"
# In MAT's log when an OQL query has no rows. It writes no table then.
NO_ROWS = "OQLQuery$OQLTextResult"

# MAT cuts query output at a UI preference unless told otherwise.
NO_LIMIT = 100_000_000
# A file can hold several heap dumps and MAT reads one. We compare with its first.
FIRST_SNAPSHOT = "#1"
TOP = 10  # classes and dominator tree entries whose retained size is checked
SHOWN = 15  # differences printed per section

SAMPLE = 3  # instances of each class below whose field values are checked
# Classes with inherited fields, to check that instances are decoded in file order.
# `x.@` is the address of a reference, `toString(x)` the text of a string. Leaf
# declares `name` again: MAT's OQL gives the inherited one, so it is not asked.
FIELD_CHECKS = {
    "DumpSet$Leaf": ["baseLong", "baseByte", "middleShort", "flag", "letter", "value",
                     "baseRef.@", "middleRef.@", "leafRef.@"],
    "DumpSet$Value": ["bytes.@"],
    "DumpSet$Empty": ["baseLong", "baseByte", "baseRef.@", "toString(name)"],
    "java.util.ArrayList": ["size", "modCount", "elementData.@"],
    "java.util.LinkedHashMap": ["size", "modCount", "threshold", "head.@", "tail.@", "table.@"],
}

# Classes whose first instances are checked for their path to a GC root.
PATH_CHECKS = ["DumpSet$Value", "DumpSet$Leaf", "DumpSet$Sharer", "java.util.HashMap$Node",
               "java.lang.String", "char[]"]
PATH_SAMPLE = 2
# The id of the DumpSet$Node also checked. The newest of the 20000 holds the chain,
# so this one is about 100 objects from a root. MAT overflows its stack printing a
# tree thousands of levels deep.
CHAIN_NODE = 19900

PRIMITIVES = dict(zip("ZBCSIJFD", "boolean byte char short int long float double".split()))


class ToolError(RuntimeError):
    pass


# A string of a few megabytes is one field.
csv.field_size_limit(sys.maxsize)

KEEP_MAT = []
KEEP_OURS = []


def java_name(name):
    """`[Ljava/lang/Object;` -> `java.lang.Object[]`."""
    element = name.lstrip("[")
    depth = len(name) - len(element)
    if depth:
        element = element[1:-1] if element.startswith("L") else PRIMITIVES.get(element, element)
    return element.replace("/", ".") + "[]" * depth


def csv_rows(text):
    rows = list(csv.reader(io.StringIO(text)))
    return rows[1:]


def parse_histogram(text):
    """{class name: (objects, shallow)}; same-named classes of two loaders are summed."""
    table = {}
    for row in csv_rows(text):
        objects, shallow = table.get(row[0], (0, 0))
        table[row[0]] = (objects + int(row[1]), shallow + int(row[2]))
    return table


def parse_dominators(text):
    """[(address, retained)] for the top level of MAT's dominator tree."""
    return [
        (int(re.search(r"@ (0x[0-9a-f]+)", row[0]).group(1), 16), int(row[2]))
        for row in csv_rows(text)
    ]


def our_histogram(report):
    table = {}
    for entry in report["histogram"]["entries"]:
        name = java_name(entry["key"])
        objects, shallow, retained = table.get(name, (0, 0, 0))
        table[name] = (
            objects + entry["instance_count"],
            shallow + entry["shallow_size"],
            retained + entry["retained_size"],
        )
    return table


def field_query(name, fields):
    columns = ["s.@objectAddress"]
    for field in fields:
        if field.endswith(".@"):
            columns.append(f"s.{field[:-2]}.@objectAddress")
        elif field.startswith("toString("):
            columns.append(f"toString(s.{field[9:-1]})")
        else:
            columns.append(f"s.{field}")
    return f'oql "SELECT {', '.join(columns)} FROM {name} s"'


def field_value(field, text):
    """One form for a value as MAT prints it and as `inspect` prints it."""
    if field.startswith("toString("):
        return text.removeprefix('"').removesuffix('"')
    if text in ("", "null"):
        return None
    if field.endswith(".@"):
        return int(text, 0)
    if text in ("true", "false") or field == "letter":
        return text
    return float(text) if "." in text or "E" in text else int(text)


def mat_sample(dump, query, size):
    """The first instances MAT lists. Kept garbage was allocated last, so with
    unreachable objects kept the last ones are taken too."""
    if not KEEP_MAT:
        return csv_rows(mat_query(dump, query, limit=size))
    rows = csv_rows(mat_query(dump, query))
    return rows[:size] + rows[size:][-size:]


def diff_fields(dump, classes):
    """[(instance and field, MAT, ours)] for a few instances of FIELD_CHECKS."""
    rows = []
    for name, fields in FIELD_CHECKS.items():
        if name not in classes:
            continue
        for row in mat_sample(dump, field_query(name, fields), SAMPLE):
            address = hex(int(row[0]))
            out = dump.parent / "inspect.json"
            with open(out, "w") as stdout:
                status = subprocess.run(
                    [str(BIN), "inspect", str(dump), "--object-id", address,
                     "--retain-field-data", "--format", "json", *KEEP_OURS],
                    stdout=stdout, stderr=subprocess.PIPE, text=True)
            if status.returncode:
                rows.append((f"{name} {address}", "found", status.stderr.strip()[-200:]))
                continue
            ours = {}
            for entry in json.loads(out.read_text()).get("fields") or []:
                # The first field of a name is the one the class itself declares.
                ours.setdefault(entry["name"], entry["value"])
            for field, text in zip(fields, row[1:]):
                key = field[9:-1] if field.startswith("toString(") else field.removesuffix(".@")
                expected = field_value(field, text)
                try:
                    # MAT gives null for a field this JDK's class does not have.
                    actual = field_value(field, ours.get(key, "null"))
                except ValueError:
                    actual = f"unreadable: {ours.get(key)!r}"
                if expected != actual:
                    rows.append((f"{name} {address} {field}", expected, actual))
    return rows


def java_text(text):
    """One form for a string: MAT writes anything outside ASCII as \\uXXXX."""
    text = re.sub(r"\\u([0-9a-f]{4})", lambda m: chr(int(m[1], 16)), text)
    # Joins surrogate pairs; a lone one becomes U+FFFD, as in Mnemosyne.
    return text.encode("utf-16-le", "surrogatepass").decode("utf-16-le", "replace")


def diff_strings(dump, classes):
    """[(address, MAT, ours)] for every String whose text differs."""
    if "java.lang.String" not in classes:
        return []
    text = mat_query(dump, 'oql "SELECT s.@objectAddress, toString(s) FROM java.lang.String s"')
    mat = {int(row[0]): java_text(row[1]) for row in csv_rows(text)}
    # A CSV cell is empty for "" and for null, so MAT is asked which have no array.
    text = mat_query(dump, 'oql "SELECT s.@objectAddress FROM java.lang.String s WHERE (s.value = null)"')
    mat.update((int(row[0]), "null") for row in csv_rows(text))
    out = subprocess.run(
        [str(BIN), "query", str(dump),
         'SELECT @objectAddress, @toString FROM "java.lang.String"', *KEEP_OURS],
        capture_output=True, check=True)
    # A string can hold line breaks, so rows are split where the next one starts.
    parts = re.split(r"^0x([0-9A-F]{8,16}) \| ", out.stdout.decode(), flags=re.M)
    ours = {int(a, 16): java_text(v.removesuffix("\n")) for a, v in zip(parts[1::2], parts[2::2])}
    # MAT sign-extends a Latin-1 byte, so it shows e-acute (e9) as U+FFE9. Undone
    # only where our whole string is Latin-1, so other text is compared as it is.
    for address, value in ours.items():
        if address in mat and all(c < "\u0100" for c in value):
            mat[address] = re.sub("[\uff80-\uffff]", lambda m: chr(ord(m[0]) & 0xff), mat[address])
    short = lambda v: v if v is None else f"{len(v)} chars {v[:40]!r}"
    return [(hex(a), short(mat.get(a)), short(ours.get(a)))
            for a in sorted(mat.keys() | ours.keys()) if mat.get(a) != ours.get(a)]


def parse_tree(text):
    """[(depth, label, address)] of a MAT tree printed as text."""
    rows = []
    for line in text.splitlines():
        found = re.match(r"((?:[| ]  )*)(?:[|']- )?(.*?)\s*\|", line)
        if not found or not (address := re.search(r"@ (0x[0-9a-f]+)", found[2])):
            continue
        nested = line[len(found[1]):].startswith(("|- ", "'- "))
        rows.append((len(found[1]) // 3 + nested, found[2].split()[0], int(address[1], 16)))
    return rows


def first_branch(rows):
    """Addresses from the top of a tree down its first expanded branch."""
    chain = []
    for depth, _, address in rows:
        if depth != len(chain):
            break
        chain.append(address)
    return chain


def parse_gc_path(text):
    """[(address, field)] root first, from the output of `gc-path`."""
    return [
        (int(found[1], 16), found[2])
        for found in re.finditer(r"^(?:ROOT|#\d+) -> .*\[(0x[0-9A-F]+)\] via (.*)$", text, re.M)
    ]


def mat_page(dump, command):
    """MAT's CSV export holds only the top row of a tree; its text page has all of it."""
    page, log = ask_mat(dump, command, ["-format=txt"], "*_Query/pages/*")
    if page is None:
        raise ToolError(f"MAT gave no tree for {command!r}:\n{log[-2000:]}")
    return page


# MAT's names for the types of GC root, as ours with the underscores removed.
MAT_ROOT_KINDS = {
    "System Class": "stickyclass", "JNI Global": "jniglobal", "JNI Local": "jnilocal",
    "Java Local": "javaframe", "Thread": "threadobject", "Busy Monitor": "monitorused",
    "Thread Block": "threadblock", "Native Stack": "nativestack", "Unknown": "unknown",
    "Unreachable": "unreachable",
}


def mat_root_kinds(dump):
    """The types of root MAT lists, which leave out what a thread's stack holds."""
    page = mat_page(dump, "gc_roots")
    names = [n.strip() for n in re.findall(r"^([A-Za-z][^|]*?)\s*\|\s*[\d,]+ \|", page, re.M)]
    return {MAT_ROOT_KINDS.get(n, n) for n in names if not n.startswith("Total")}


def diff_flame_roots(dump, kinds):
    """Every flame graph stack starts at a type of root that MAT has."""
    folded = dump.parent / "flame.folded"
    run([str(BIN), "flamegraph", str(dump), "--root", "gc-root-path", "--format",
         "folded-stack", "--mode", "deep", "-o", str(folded)], dump.parent / "flame.log")
    found = re.findall(r"^<gc-root:(\w+)>", folded.read_text(), re.M)
    extra = sorted({k for k in found if k.replace("_", "") not in kinds})
    return [(f"<gc-root:{k}>", "no such root", f"{found.count(k)} stacks") for k in extra]


def our_oql_path(dump, name, address):
    """(root kind, objects on the path) from OQL's @gcRootPath, for one object:
    every path in a result costs a pass over the whole graph."""
    query = f'SELECT @gcRootPath FROM "{name}" WHERE @objectAddress = "0x{address:08X}"'
    out = subprocess.run([str(BIN), "query", str(dump), query, *KEEP_OURS], capture_output=True, text=True)
    found = re.search(r"^GcRoot/(.*)$", out.stdout, re.M)
    if not found:
        return "no path", 0
    frames = found[1].split(" -> ")
    return frames[0].lower(), len(frames) - 1


def deep_target(dump, classes):
    """(name, address) of one object with a long path. The made-up dumps chain
    so many nodes that listing every path takes too long, so one of those is
    taken; elsewhere, the object OQL puts furthest from a root."""
    if "DumpSet$Node" in classes:
        query = f'oql "SELECT s.@objectAddress FROM DumpSet$Node s WHERE (s.id = {CHAIN_NODE})"'
        return "DumpSet$Node", int(csv_rows(mat_query(dump, query))[0][0])
    query = 'SELECT @objectAddress, @gcRootPath FROM "*"'
    out = subprocess.run([str(BIN), "query", str(dump), query, *KEEP_OURS],
                         capture_output=True, text=True, check=True)
    paths = [line for line in out.stdout.splitlines() if " | GcRoot/" in line]
    return "deepest", int(max(paths, key=lambda line: line.count(" -> ")).split()[0], 16)


def diff_paths(dump, classes):
    """[(instance, MAT, ours)]: the shortest path has MAT's length, and MAT knows
    every reference on ours under the same field name."""
    rows = []
    references = {}
    kinds = mat_root_kinds(dump)
    targets = [(name, int(row[0]))
               for name in PATH_CHECKS if name in classes
               for row in mat_sample(dump, f'oql "SELECT s.@objectAddress FROM {name} s"',
                                     PATH_SAMPLE)]
    deep = deep_target(dump, classes)
    for name, target in targets + [deep]:
        # OQL picks one object by its class, which the deepest one is not named by.
        oql_class = "*" if name == "deepest" else name
        # gc-path follows every reference. MAT skips soft and weak ones
        # unless its list of fields to exclude is replaced.
        expected = first_branch(
            parse_tree(mat_page(dump, f"path2gc {target:#x} -excludes none.None:none")))
        out = subprocess.run(
            [str(BIN), "gc-path", str(dump), "--object-id", f"{target:#x}", *KEEP_OURS],
            capture_output=True, text=True)
        path = parse_gc_path(out.stdout)
        what = f"{name} {target:#x}"
        kind, length = our_oql_path(dump, oql_class, target)
        if length != len(expected) or (kind not in kinds):
            rows.append((f"{what} OQL", f"{len(expected)} objects from {sorted(kinds)}",
                         f"{length} objects from {kind}"))
        if not expected or len(path) != len(expected):
            rows.append((what, f"{len(expected)} objects", f"{len(path)} objects"))
            continue
        if name == deep[0]:
            continue  # each reference costs two MAT runs, so only the length is compared
        for (parent, _), (child, field) in zip(path, path[1:]):
            if parent not in references:
                query = f'oql "SELECT OBJECTS outbounds(s) FROM OBJECTS {parent:#x} s"'
                references[parent] = {
                    int(address, 16)
                    for address in re.findall(r"@ (0x[0-9a-f]+)", mat_query(dump, query))
                }
            if child not in references[parent]:
                rows.append((f"{what} {parent:#x} -> {child:#x}", "no reference", field))
            elif not field.startswith(("(", "<")):
                query = f'oql "SELECT s.{field}.@objectAddress FROM OBJECTS {parent:#x} s"'
                value = [row[0] for row in csv_rows(mat_query(dump, query))]
                if value != [str(child)]:
                    rows.append((f"{what} {parent:#x}.{field}", value, child))
    return rows + diff_flame_roots(dump, kinds)


def without_graph(report):
    """(report, missing): without a histogram Mnemosyne built no object graph,
    and what it lists as dominators are file records, not objects."""
    if "histogram" in report:
        return report, False
    return {**report, "histogram": {"entries": []}, "graph": {"dominators": []}}, True


def non_java_names(report):
    return sum(e["key"] != java_name(e["key"]) for e in report["histogram"]["entries"])


def our_counts(report):
    """{class name: (objects, shallow)}"""
    return {name: v[:2] for name, v in our_histogram(report).items()}


def diff_policy(dump, classes, top_level, leaks):
    """[(rule, MAT, what ci-check sees)] for dominator_root_count, against the
    size of MAT's top level, and a retained_size scope=class rule per class.
    A scope=leak_suspect rule reads the listed suspect of the class, and is not
    available, never 0, for a class that has none."""
    suspects = [(name, max((l["retained_size_bytes"] for l in leaks if l["class_name"] == name),
                           default=None))
                for name in sorted({name for name, _ in classes} | {l["class_name"] for l in leaks})
                + ["no.such.Class"]]
    policy = dump.parent / "policy.toml"
    policy.write_text("".join(
        f'[[rule]]\nid = "{number}"\npredicate = "retained_size"\nop = "=="\nvalue = {size}\n'
        f'severity = "error"\nmode_requirement = "deep_only"\nscope = "class"\nclass = \'{name}\'\n'
        for number, (name, size) in enumerate(classes))
        + "".join(
        f'[[rule]]\nid = "s{number}"\npredicate = "retained_size"\nop = "=="\nvalue = 0\n'
        f'severity = "error"\nmode_requirement = "deep_only"\nscope = "leak_suspect"\n'
        f'class = \'{name}\'\n'
        for number, (name, _) in enumerate(suspects))
        + f'[[rule]]\nid = "top"\npredicate = "dominator_root_count"\nop = "=="\n'
          f'value = {top_level}\nseverity = "error"\nmode_requirement = "deep_only"\n')
    out = dump.parent / "ci-check.json"
    status = subprocess.run(
        [str(BIN), "ci-check", str(dump), "--policy", str(policy), "--mode", "deep",
         "--format", "json", "--output", str(out)],
        capture_output=True, text=True)
    if not out.exists():
        raise ToolError(f"ci-check exited {status.returncode}:\n{status.stderr[-2000:]}")
    result = json.loads(out.read_text())["result"]
    actual = {e["rule_id"]: e["actual"] for e in result["evaluations"]}
    unavailable = {v["rule_id"] for v in result["violations"] if "not available" in v["message"]}
    rules = [("top", "dominator_root_count", top_level)]
    rules += [(str(number), name, size) for number, (name, size) in enumerate(classes)]
    rows = [(name, size, actual.get(rule)) for rule, name, size in rules if actual.get(rule) != size]
    for number, (name, size) in enumerate(suspects):
        rule = f"s{number}"
        seen = "not available" if rule in unavailable else actual.get(rule)
        expected = "not available" if size is None else size
        if seen != expected:
            rows.append((f"leak_suspect {name}", expected, seen))
    return rows


def tiny_dump(path):
    """An HPROF with one rooted byte[0]: the smallest dump with an object graph."""
    record = lambda tag, body: struct.pack(">BII", tag, 0, len(body)) + body
    heap = (struct.pack(">BI", 0xFF, 1)  # ROOT_UNKNOWN
            + struct.pack(">BIIIB", 0x23, 1, 0, 0, 8))  # byte[0]
    path.write_bytes(b"JAVA PROFILE 1.0.2\0" + struct.pack(">IQ", 4, 0) + record(0x0C, heap))


def diff_object_diff(dump, classes):
    """[(class, MAT, ours)]: an object diff with one fingerprint per class gives
    that class the retained size MAT gives all its instances."""
    before = dump.parent / "tiny.hprof"
    tiny_dump(before)
    log = dump.parent / "object-diff.log"
    run([str(BIN), "diff", str(before), str(dump), "--mode", "object", "--format", "json",
               "--identity-strategy", "class+retained", "--retained-bucket-bits", "64",
               "--object-diff-min-retained", "0", "--retained-change-threshold", "1",
               "--top", str(NO_LIMIT)], log)
    out = log.read_text()
    report = json.loads(out[out.index("{"):])["object_diff"]
    actual = {d["class_name"]: d["after_retained_bytes"]
              for d in report["added"] + report["retained_changed"]}
    return [(name, size, actual.get(name)) for name, size in classes if actual.get(name) != size]


def diff_threads(dump, report):
    """[(what, MAT, ours)]: all threads together retain MAT's retained set of them."""
    table = parse_histogram(
        mat_query(dump, "show_retained_set SELECT * FROM INSTANCEOF java.lang.Thread;"))
    expected = sum(shallow for _, shallow in table.values())
    actual = report.get("thread_report", {}).get("total_thread_retained")
    return [] if expected == actual else [("total_thread_retained", expected, actual)]


def diff_reachable(mat, report):
    """[(class, MAT objects, our reachable objects)]."""
    ours = our_counts(report)
    rows = []
    for name in mat.keys() | ours.keys():
        expected, actual = mat.get(name, (0, 0))[0], ours.get(name, (0, 0))[0]
        if expected != actual:
            rows.append((name, expected, actual))
    return sorted(rows, key=lambda r: (-abs(r[1] - r[2]), r[0]))


def diff_totals(mat, report):
    """[(what, MAT, Mnemosyne)] for the object count and the used heap."""
    ours = our_counts(report)
    pairs = [
        ("objects", sum(n for n, _ in mat.values()), report["summary"]["total_objects"]),
        ("graph nodes", sum(n for n, _ in mat.values()), report["graph"].get("node_count")),
        ("shallow bytes", sum(s for _, s in mat.values()), sum(v[1] for v in ours.values())),
        ("used heap", sum(s for _, s in mat.values()), report["summary"].get("total_size_bytes")),
    ]
    return [p for p in pairs if p[1] != p[2]]


def diff_histogram(mat, report):
    """[(class, MAT (objects, shallow), ours)], biggest shallow difference first."""
    ours = our_counts(report)
    rows = [
        (name, mat.get(name), ours.get(name))
        for name in mat.keys() | ours.keys()
        if mat.get(name) != ours.get(name)
    ]
    return sorted(rows, key=lambda r: (-abs((r[1] or (0, 0))[1] - (r[2] or (0, 0))[1]), r[0]))


def diff_dominators(mat, report):
    """[(address, MAT retained, ours or None)] for MAT's top entries."""
    ours = {
        int(d["object_id"], 16): d.get("retained_size", 0)
        for d in report["graph"]["dominators"]
        if d["immediate_dominator"] is None
    }
    return [(a, r, ours.get(a)) for a, r in mat if ours.get(a) != r]


def run(command, log):
    with open(log, "w") as out:
        status = subprocess.run(command, stdout=out, stderr=subprocess.STDOUT).returncode
    if status:
        raise ToolError(f"{command[0]} exited {status}:\n{Path(log).read_text()[-2000:]}")


def mat_query(dump, command, limit=NO_LIMIT):
    """Run one MAT query and return its CSV."""
    page, log = ask_mat(dump, command, ["-format=csv", f"-limit={limit}"], "*_Query/**/*.csv")
    if page is not None:
        return page
    if NO_ROWS in log:
        return ""
    raise ToolError(f"MAT gave no table for {command!r}:\n{log[-2000:]}")


def digest(*parts):
    return hashlib.sha256("\0".join(parts).encode()).hexdigest()[:24]


def mat_build():
    """Names this MAT: the file names of its plugins hold their versions."""
    return "\n".join(sorted(p.name for p in (MAT.parent / "plugins").glob("org.eclipse.mat.*")))


def ask_mat(dump, command, options, pattern):
    """(page, log) for one MAT query. The page is None if MAT did not write exactly
    one file that matches `pattern`."""
    home = dump.parent / "mat"
    answer = home / "answers" / f"{digest(command, *options, pattern)}.json"
    if answer.exists():
        return json.loads(answer.read_text())
    marker = home / "several-snapshots"
    result = run_mat(home, command, options, pattern, marker.exists())
    if result[0] is None and "Multiple heap dump snapshots" in result[1]:
        marker.touch()
        result = run_mat(home, command, options, pattern, True)
    if result[0] is None and NO_ROWS not in result[1]:
        return result  # Something went wrong, so ask again next time.
    answer.parent.mkdir(exist_ok=True)
    partial = answer.with_suffix(".partial")
    partial.write_text(json.dumps(result))
    partial.replace(answer)
    return result


def run_mat(home, command, options, pattern, several_snapshots):
    home = home.resolve()
    for old in home.glob("*_Query*"):
        shutil.rmtree(old) if old.is_dir() else old.unlink()
    run([str(MAT), str(home / "dump.hprof"), *KEEP_MAT, "-data", str(home / "workspace"),
         f"-command={command}", *options, "-unzip",
         *([f"-snapshot_identifier={FIRST_SNAPSHOT}"] if several_snapshots else []),
         "org.eclipse.mat.api:query"], home / "mat.log")
    pages = [p for p in home.glob(pattern) if p.is_file()]
    log = (home / "mat.log").read_text()
    return pages[0].read_text() if len(pages) == 1 else None, log


def open_mat_home(source, fresh):
    """The folder with MAT's indexes and answers for this dump, locked."""
    with open(source, "rb") as file:
        content = hashlib.file_digest(file, "sha256").hexdigest()
    home = MAT_CACHE / digest(content, mat_build(), *KEEP_MAT)
    home.mkdir(parents=True, exist_ok=True)
    lock = open(MAT_CACHE / f"{home.name}.lock", "w")
    fcntl.flock(lock, fcntl.LOCK_EX)
    # Without the marker an earlier run was cut off while MAT wrote its indexes.
    indexed = home / "indexed"
    if fresh or not indexed.exists():
        shutil.rmtree(home)
        home.mkdir()
        shutil.copyfile(source, home / "dump.hprof")
    return home, lock


def compare(source, work, fresh_mat, show):
    dump = work / "dump.hprof"
    shutil.copyfile(source, dump)
    home, lock = open_mat_home(source, fresh_mat)
    (work / "mat").symlink_to(home)
    with lock:
        return compare_dump(source, dump, show)


def compare_dump(source, dump, show):
    work = dump.parent
    # The dumps are too small for a suspect at the default severity, and the
    # leak_suspect policy rules need some.
    os.environ["MNEMOSYNE_MIN_SEVERITY"] = "low"

    out = work / "mnemosyne.json"
    run([str(BIN), "analyze", str(dump), "--format", "json", "--refresh", "--threads",
         *KEEP_OURS, "--output-file", str(out)], work / "mnemosyne.log")
    report, no_graph = without_graph(json.loads(out.read_text()))

    mat = parse_histogram(mat_query(dump, "histogram"))
    (work / "mat/indexed").touch()
    ours = our_histogram(report)

    # A class's retained size is the retained set of all its instances.
    largest = sorted(mat, key=lambda n: -mat[n][1])[:TOP]
    claimed = sorted(ours, key=lambda n: -ours[n][2])[:TOP]
    retained = []
    class_sets = []
    for name in sorted(set(largest) | (set(claimed) & set(mat))):
        table = parse_histogram(mat_query(dump, f"show_retained_set {name}"))
        expected = sum(s for _, s in table.values())
        class_sets.append((name, expected))
        actual = ours[name][2] if name in ours else None
        if expected != actual:
            retained.append((name, expected, actual))

    top_level = parse_dominators(mat_query(dump, "dominator_tree"))
    dominators = top_level[:TOP]

    show(f"== {source}: {len(mat)} classes in MAT, {len(ours)} in Mnemosyne")
    sections = [
        ("totals (MAT, Mnemosyne)", diff_totals(mat, report)),
        ("reachable objects per class", diff_reachable(mat, report)),
        ("histogram (objects, shallow)", diff_histogram(mat, report)),
        ("class retained size", retained),
        ("thread retained total", [] if no_graph else diff_threads(dump, report)),
        (f"top {TOP} dominators", [(hex(a), m, o) for a, m, o in diff_dominators(dominators, report)]),
    ]
    sections += [
        ("instance field values", diff_fields(dump, mat)),
        ("string values", [] if no_graph else diff_strings(dump, mat)),
        ("paths to GC roots", [] if no_graph else diff_paths(dump, mat)),
    ]
    if KEEP_OURS:
        show("  policy rules: not compared (ci-check cannot keep unreachable objects)")
    else:
        sections.append(("policy rules",
                         [] if no_graph else diff_policy(dump, class_sets, len(top_level), report.get("leaks", []))))
        sections.append(("object diff class retained",
                         [] if no_graph else diff_object_diff(dump, class_sets)))
    if no_graph:
        show("  Mnemosyne built no object graph for this dump")
    different = int(no_graph)
    for title, rows in sections:
        show(f"  {title}: {f'{len(rows)} differ' if rows else 'equal'}")
        for name, expected, actual in rows[:SHOWN]:
            show(f"    {name}: MAT {expected} / Mnemosyne {actual}")
        different += len(rows)
    bad_names = non_java_names(report)
    show(f"  class names not in Java form: {bad_names}")
    return different + bad_names


def compare_one(source, fresh_mat):
    """(differences or None if a tool failed, report text)"""
    lines = []
    with tempfile.TemporaryDirectory(prefix="parity-") as work:
        try:
            return compare(source, Path(work), fresh_mat, lines.append), "\n".join(lines)
        except (ToolError, OSError) as error:
            return None, "\n".join([*lines, f"== {source}: {error}"])


def main(args):
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("--keep-unreachable", action="store_true")
    parser.add_argument("--fresh-mat", action="store_true")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("dumps", nargs="+", type=Path)
    args = parser.parse_args(args)
    if args.keep_unreachable:
        # MAT indexes the dump on its first run, so every run gets the option.
        KEEP_MAT.append("-keep_unreachable_objects")
        KEEP_OURS.append("--keep-unreachable")
    different = 0
    failed = []
    with ThreadPoolExecutor(max(1, args.jobs)) as pool:
        results = pool.map(lambda dump: compare_one(dump, args.fresh_mat), args.dumps)
        for source, (count, text) in zip(args.dumps, results):
            print(text, flush=True)
            if count is None:
                failed.append(source)
            else:
                different += count
    if failed:
        print(f"a tool failed on: {', '.join(map(str, failed))}", file=sys.stderr)
        return 2
    return 1 if different else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
