#!/usr/bin/env python3
"""Compare Mnemosyne with Eclipse MAT on the same heap dumps.

Usage: scripts/parity/diff.py [options] DUMP.hprof [DUMP.hprof ...]

--keep-unreachable makes both tools keep the unreachable objects.
--heap N compares heap N of a file that holds several.
--jobs N compares N dumps at the same time (default 4).
--fresh-mat asks MAT again instead of using its earlier answers.

scripts/parity/dumps.py builds the reference dump set.

MAT's answers and indexes are kept in target/parity-mat, because they depend only
on the dump, the MAT build and the query, which together name the folder and file.
Mnemosyne always runs again, on a copy of the dump. MAT is taken from $MAT_HOME (default ../mat-app) and
Mnemosyne from $MNEMOSYNE_BIN. Without it, target/release/mnemosyne-cli is built
first, so that an old binary is never compared.

Exit status: 0 everything equal, 1 differences, 2 a tool failed.
"""

import argparse
import csv
from collections import Counter
import fcntl
import functools
import gzip
import hashlib
import io
import itertools
import json
import math
import os
import re
import shlex
import shutil
import struct
import subprocess
import sys
import unicodedata
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from xml.sax.saxutils import escape

import basics
import collection_queries
import constant_arrays
import string_queries
import reference_statistics
import finalizers
import selection
import char_waste
import components
import consumers
import html_report
import leaks
import loaders
import threads

REPO = Path(__file__).resolve().parents[2]
MAT = Path(os.environ.get("MAT_HOME", REPO.parent / "mat-app")) / "ParseHeapDump.sh"
BIN = Path(os.environ.get("MNEMOSYNE_BIN", REPO / "target/release/mnemosyne-cli"))

# MAT refuses to start with an older Java than this.
MAT_JAVA = 21
JVMS = Path("/usr/lib/jvm")

MAT_CACHE = REPO / "target/parity-mat"
# In MAT's log when an OQL query has no rows. It writes no table then.
NO_ROWS = "OQLQuery$OQLTextResult"

# MAT cuts query output at a UI preference unless told otherwise.
NO_LIMIT = 100_000_000
# A file can hold several heap dumps and MAT reads one. We compare with its first.
FIRST_SNAPSHOT = "#1"
# How many of MAT's largest top-level objects the report has to list, and of its
# largest classes get policy rules: ci-check walks the heap once for each rule.
TOP = 10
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
    "DumpSet$Texts": ["byteValue.@", "charValue.@"],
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
# The chain of a gate's dump has no ids. Each node retains the ones after it, so
# this many larger retained sizes put a node about as far down.
CHAIN_CLASS, CHAIN_DEPTH = "Gate4$Ünïcode_Ωmega", 100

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
    """[(instance and field, MAT, ours)] for a few instances of FIELD_CHECKS,
    or None if the dump has no instance of those classes."""
    rows = []
    compared = 0
    for name, fields in FIELD_CHECKS.items():
        if name not in classes:
            continue
        for row in mat_sample(dump, field_query(name, fields), SAMPLE):
            address = hex(int(row[0]))
            compared += 1
            out = dump.parent / "inspect.json"
            with open(out, "w") as stdout:
                status = subprocess.run(
                    [str(BIN), "inspect", str(dump), "--object-id", address,
                     "--format", "json", *KEEP_OURS],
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
    return rows if compared else None


# Classes with static fields of every kind, checked against `object_info`.
STATIC_CLASSES = ["java.lang.Long", "java.lang.Float", "java.lang.Double", "java.lang.Character",
                  "java.lang.Boolean", "java.lang.String"]


def info_rows(dump, address, section=None):
    """The rows of `run object_info`, or those under its row called `section`."""
    def ask(*expand):
        out = subprocess.run(
            [str(BIN), "run", str(dump), *KEEP_OURS, *expand, "object_info", address],
            capture_output=True, text=True)
        if out.returncode:
            raise ToolError(out.stderr.strip()[-500:])
        # name | type | value | address; a value can hold the separator.
        return [(cells[0], cells[1], " | ".join(cells[2:-1]), cells[-1])
                for cells in (line.split(" | ") for line in without_names(out.stdout).splitlines())
                if len(cells) >= 4]
    rows = ask()
    if section is None:
        return rows
    return ask("--expand", str(next(i for i, row in enumerate(rows, 1) if row[0] == section)))


def diff_statics(dump, classes):
    """[(class and field, MAT, ours)] for the static fields of STATIC_CLASSES."""
    rows = []
    compared = 0
    for name in STATIC_CLASSES:
        if name not in classes:
            continue
        found = csv_rows(mat_query(dump, f'oql "SELECT s.@objectAddress, s.getStaticFields().size() '
                                         f'FROM OBJECTS {name} s"'))
        for address, size in (row[:2] for row in found[:1]):
            address = hex(int(address))
            ours = info_rows(dump, address, "statics")
            compared += 1
            if int(size) != len(ours):
                rows.append((f"{name} statics", size, len(ours)))
            # OQL cannot name `<resolved_references>`, and reads TRUE as a literal.
            asked = [row for row in ours
                     if row[0].isidentifier() and row[0].upper() not in ("TRUE", "FALSE", "NULL")]
            if not asked:
                continue
            columns = ", ".join(f"s.{field}" + (".@objectAddress" if kind == "ref" else "")
                                for field, kind, _, _ in asked)
            theirs = csv_rows(mat_query(dump, f'oql "SELECT {columns} FROM OBJECTS {address} s"'))[0]
            for (field, kind, value, target), text in zip(asked, theirs):
                if kind == "ref":
                    expected = int(text, 0) if text not in ("", "null") else None
                    actual = None if value == "null" else int(target, 16)
                elif kind in ("float", "double"):
                    # MAT prints at most three decimals, and a float as a double.
                    theirs_number, number = float(text.replace("∞", "Infinity")), float(value)
                    same = (math.isnan(theirs_number) and math.isnan(number)
                            or math.isclose(theirs_number, number, rel_tol=1e-7, abs_tol=5e-4))
                    expected, actual = text, text if same else value
                elif kind == "char" and value.startswith("\\u"):
                    # MAT's CSV holds a control character as it is, and "?" for
                    # half of a surrogate pair.
                    code = int(value[2:], 16)
                    char = "?" if 0xD800 <= code <= 0xDFFF else chr(code)
                    expected, actual = text, text if text == char else value
                else:
                    expected, actual = text, value
                if expected != actual:
                    rows.append((f"{name} {field}", expected, actual))
    return rows if compared else None


def java_text(text):
    """One form for a string: MAT writes anything outside ASCII as \\uXXXX."""
    text = re.sub(r"\\u([0-9a-f]{4})", lambda m: chr(int(m[1], 16)), text)
    # Joins surrogate pairs; a lone one becomes U+FFFD, as in Mnemosyne.
    return text.encode("utf-16-le", "surrogatepass").decode("utf-16-le", "replace")


def shown_name(text):
    """A name as `run` writes it: control characters escaped."""
    short = {"\n": "\\n", "\r": "\\r", "\t": "\\t"}
    return "".join(short.get(c) or (f"\\u{ord(c):04x}" if unicodedata.category(c) == "Cc" else c)
                   for c in text)


def mat_name_form(name):
    """A text name as MAT's label has it: anything outside printable ASCII as
    \\uXXXX, and cut after 256 characters of that. Ours is cut after 256 of the
    text itself."""
    cut = name.endswith("...") and len(name.encode("utf-16-le", "surrogatepass")) == 259 * 2
    units = (name[:-3] if cut else name).encode("utf-16-le", "surrogatepass")
    units = struct.unpack(f"<{len(units) // 2}H", units)
    text = "".join(chr(u) if 32 <= u < 127 else f"\\u{u:04x}" for u in units)
    return text[:256] + "..." if cut or len(text) > 256 else text


def diff_object_names(dump):
    """[(address, MAT, ours)] for every object whose label names it differently."""
    text = mat_query(dump, 'oql "SELECT s.@objectAddress, s.@displayName FROM INSTANCEOF java.lang.Object s"')
    # A name can hold a line break, so a record ends where the next one starts.
    parts = re.split(r"(?m)^(\d+),", text.partition("\n")[2])
    mat = {}
    for address, record in zip(parts[1::2], parts[2::2]):
        label = record.removesuffix("\n").removesuffix(",")
        if label.startswith('"'):
            label = label[1:-1].replace('""', '"')
        found = re.match(r"(?s).*? @ 0x[0-9a-f]+(?:  (.*))?$", label)
        if not found:
            raise ToolError(f"no object read from MAT's label {label[:100]!r}")
        mat[int(address)] = found[1] or ""
    if mat.get(0) == "<system class loader>":
        mat[0] = "<bootstrap>"  # our words for it
    lines = our_rows(dump, ["list_objects", "java.lang.Object", "-include_subclasses",
                            "-include_class_instance"])
    ours = {int(line.split(" | ")[0], 16): name or ""
            for line, name in zip(lines, LAST.names)}

    def same(theirs, name):
        if theirs is None or name is None:
            return False
        # MAT's text is read with every line break as a line feed. MAT
        # sign-extends a Latin-1 byte, and escapes only the names that are text.
        if all(c < "\u0100" for c in name):
            theirs = re.sub(r"\\uff([89a-f][0-9a-f])", r"\\u00\1", theirs)
        # A lone surrogate is U+FFFD in our text, as in `diff_strings`.
        theirs = re.sub(
            r"(\\ud[89ab][0-9a-f]{2}\\ud[c-f][0-9a-f]{2})|\\ud[89a-f][0-9a-f]{2}",
            lambda m: m[1] or "\\ufffd", theirs)
        read = name.replace("\r\n", "\n").replace("\r", "\n")
        return theirs in (name, read, mat_name_form(name))

    return [(hex(a), mat.get(a), ours.get(a))
            for a in sorted(mat.keys() | ours.keys()) if not same(mat.get(a), ours.get(a))]


def diff_strings(dump, classes, name="java.lang.String"):
    """[(address, MAT, ours)] for every object of `name` whose text differs, or
    None if the dump has none."""
    if name not in classes:
        return None
    text = mat_query(dump, f'oql "SELECT s.@objectAddress, toString(s) FROM {name} s"')
    mat = {int(row[0]): java_text(row[1]) for row in csv_rows(text)}
    # A CSV cell is empty for "" and for null, so MAT is asked which have no array.
    if name != "char[]":
        text = mat_query(dump, f'oql "SELECT s.@objectAddress FROM {name} s WHERE (s.value = null)"')
        mat.update((int(row[0]), "null") for row in csv_rows(text))
    out = subprocess.run(
        [str(BIN), "query", str(dump),
         f'SELECT @objectAddress, @toString FROM "{name}"', *KEEP_OURS],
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


def flame_stacks(dump, root, *options):
    """[(frames, bytes)] of a flame graph, and its "<not shown>" bytes."""
    folded = dump.parent / "total.folded"
    run([str(BIN), "flamegraph", str(dump), "--root", root, "--format", "folded-stack",
         "--mode", "deep", *options, "-o", str(folded)], dump.parent / "flame.log")
    rows = [line.rsplit(" ", 1) for line in folded.read_text().splitlines()]
    return ([(frames.split(";"), int(size)) for frames, size in rows if frames != "<not shown>"],
            sum(int(size) for frames, size in rows if frames == "<not shown>"))


def diff_flame_totals(dump, mat):
    """Every flame graph adds up to MAT's used heap, and the widths of the top
    frames of the dominator graph are the retained sizes MAT has per class."""
    heap = sum(size for _, size in mat.values())
    rows = []
    for root in ("dominator", "class-hierarchy", "gc-root-path"):
        stacks, hidden = flame_stacks(dump, root)
        total = sum(size for _, size in stacks) + hidden
        if total != heap:
            rows.append((f"--root {root}", heap, total))

    expected = {}
    for row in csv_rows(mat_query(dump, "dominator_tree -groupBy BY_CLASS")):
        expected[row[0]] = expected.get(row[0], 0) + int(row[3])
    # Long lists have too many stacks to write all of them, so what is hidden
    # has to account exactly for what the top frames lack.
    stacks, hidden = flame_stacks(dump, "dominator", "--min-fraction", "0",
                                  "--max-frames", "200000")
    shown = {}
    for frames, size in stacks:
        name = java_name(frames[1])
        shown[name] = shown.get(name, 0) + size
    rows += [(f"top frame {name}", expected.get(name), size) for name, size in shown.items()
             if size > expected.get(name, 0)]
    lacking = sum(expected.values()) - sum(shown.values())
    if lacking != hidden:
        rows.append(("bytes the top frames lack", lacking, hidden))
    return rows


# The values of GCRootInfo.getType() in MAT's API, as the names in MAT_ROOT_KINDS.
MAT_ROOT_TYPES = {
    1: "unknown", 2: "stickyclass", 4: "jnilocal", 8: "jniglobal", 16: "threadblock",
    32: "monitorused", 64: "javaframe", 128: "nativestack", 256: "threadobject",
    2048: "unreachable", 4096: "javaframe",
}


def mat_roots(dump):
    """{address: types} of every object MAT has as a GC root, one type for each
    root record."""
    columns = ", ".join(f"s.@GCRootInfo[{i}].getType()" for i in range(8))
    text = mat_query(dump, f'oql "SELECT s.@objectAddress, {columns} FROM INSTANCEOF '
                           'java.lang.Object s WHERE (s.@GCRootInfo != null)"')
    return {int(row[0]): [MAT_ROOT_TYPES.get(int(v), v) for v in row[1:] if v]
            for row in csv_rows(text)}


# Our names of the types of root, as the names in MAT_ROOT_KINDS.
OUR_ROOT_KINDS = {
    "system class": "stickyclass", "JNI global": "jniglobal", "JNI local": "jnilocal",
    "Java frame": "javaframe", "thread": "threadobject", "busy monitor": "monitorused",
    "thread block": "threadblock", "native stack": "nativestack", "unknown root": "unknown",
    "unreachable": "unreachable",
}


def our_root_level(dump, *expand):
    """The rows of one level of `run gc_roots`, as {column: text}."""
    out = dump.parent / "query.txt"
    opened = ["--expand", ",".join(map(str, expand))] if expand else []
    run([str(BIN), "run", str(dump), *KEEP_OURS, *opened, "gc_roots"], out)
    text = out.read_text()
    columns = re.search(r"^Columns: (.*)$", text, re.M)[1].split(", ")
    rows = []
    for line in text.partition("Matched:")[2].splitlines()[1:]:
        cells = [cell.strip() for cell in line.split("|")]
        if len(cells) >= len(columns):
            row = dict(zip(columns, cells))
            if "gc_roots" in row:  # an object row ends with its root kinds
                row["roots"] = {OUR_ROOT_KINDS.get(n, n) for n in row["gc_roots"].split(", ")}
            if row["class"].startswith("class "):  # a class object names itself
                row["class"] = "java.lang.Class"
            rows.append(row)
    return rows


def diff_gc_roots(dump):
    """[(what, MAT, ours)]: `run gc_roots` has the types of MAT's gc_roots page,
    and under each the classes and objects that follow from the roots MAT's OQL
    lists, with MAT's class and sizes of each object. MAT's page counts root
    records, so an object with two of one type twice; ours counts objects."""
    page = mat_page(dump, "gc_roots")
    types = {MAT_ROOT_KINDS.get(n.strip(), n.strip()): int(count.replace(",", ""))
             for n, count in re.findall(r"^([A-Za-z][^|]*?)\s*\|\s*([\d,]+) \|", page, re.M)
             if not n.startswith("Total")}
    text = mat_query(dump, 'oql "SELECT s.@objectAddress, classof(s).getName(), s.@usedHeapSize, '
                           's.@retainedHeapSize FROM INSTANCEOF java.lang.Object s '
                           'WHERE (s.@GCRootInfo != null)"')
    objects = {int(row[0]): (java_name(row[1]), int(row[2]), int(row[3])) for row in csv_rows(text)}
    roots = mat_roots(dump)

    records = Counter(itertools.chain.from_iterable(roots.values()))
    # The page's counts are MAT's records, which is what explains the totals.
    rows = [(f"MAT's page against its records of type {name}", types.get(name), records.get(name))
            for name in sorted(types.keys() | records.keys())
            if types.get(name) != records.get(name)]
    distinct = Counter(itertools.chain.from_iterable(map(set, roots.values())))

    top = our_root_level(dump)
    names = [OUR_ROOT_KINDS.get(row["class"], row["class"]) for row in top]
    ours = {name: int(row["objects"]) for name, row in zip(names, top)}
    rows += [(f"objects of type {name}", distinct.get(name), ours.get(name))
             for name in sorted(distinct.keys() | ours.keys()) if distinct.get(name) != ours.get(name)]
    for place, name in enumerate(names, 1):
        members = {a for a, kinds in roots.items() if name in kinds}
        expected = {}
        for address in members:
            cls, shallow, _ = objects[address]
            total = expected.setdefault(cls, [0, 0])
            total[0] += 1
            total[1] += shallow
        classes = our_root_level(dump, place)
        found = {}
        for row in classes:  # two loaders can give one name two rows
            total = found.setdefault(java_name(row["class"]), [0, 0])
            total[0] += int(row["objects"])
            total[1] += int(row["shallow_size"])
        rows += [(f"{name} class {cls}", expected.get(cls), found.get(cls))
                 for cls in sorted(expected.keys() | found.keys())
                 if expected.get(cls) != found.get(cls)]
        seen = {}
        for at, row in enumerate(classes, 1):
            for child in our_root_level(dump, place, at):
                seen[int(child["address"], 16)] = (java_name(child["class"]),
                                                   int(child["shallow_size"]),
                                                   int(child["retained_size"]),
                                                   child.get("roots"))
        expect = {a: (*objects[a], set(roots[a])) for a in members}
        rows += [(f"{name} object {a:#x}", expect.get(a), seen.get(a))
                 for a in sorted(expect.keys() | seen.keys()) if expect.get(a) != seen.get(a)]
    return rows


def diff_root_kinds(dump):
    """[(address, MAT types, ours)] for every object MAT has as a root: ours has
    no path to it but itself, from a type of root MAT gives it."""
    mat = mat_roots(dump)
    ours = {}
    addresses = sorted(mat)

    def ask(first):  # 500 at a time: one argument holds 128 KiB
        out = dump.parent / f"roots-{first}.txt"
        where = " OR ".join(f'@objectAddress = "0x{a:08X}"' for a in addresses[first:first + 500])
        run([str(BIN), "query", str(dump),
             f'SELECT @objectAddress, @gcRootPath FROM "*" WHERE {where}', "--full-paths", *KEEP_OURS], out)
        return re.findall(r"^(0x[0-9A-F]+) \| GcRoot/(.*)$", out.read_text(), re.M)

    with ThreadPoolExecutor(8) as pool:
        for address, path in itertools.chain(*pool.map(ask, range(0, len(addresses), 500))):
            ours[int(address, 16)] = "a longer path" if " -> " in path.partition(" -> ")[2] \
                else path.split(" -> ")[0].lower()
    return [(hex(a), sorted(mat[a]), ours.get(a)) for a in addresses if ours.get(a) not in mat[a]]


def mat_field_names(dump, parent, child):
    """The names MAT gives the references from `parent` to `child`. Unlike OQL's
    `s.name`, this tells apart two fields of one name in a class and its parent."""
    query = f'oql "SELECT s.getOutboundReferences() FROM OBJECTS {parent:#x} s"'
    found = re.findall(r"0x[0-9a-f]+", csv_rows(mat_query(dump, query))[0][0])
    indexes = [i for i, address in enumerate(found) if int(address, 16) == child]
    if not indexes:
        return []
    columns = ", ".join(f"s.getOutboundReferences().get({i}).getName()" for i in indexes)
    query = f'oql "SELECT {columns} FROM OBJECTS {parent:#x} s"'
    return [name for name in csv_rows(mat_query(dump, query))[0] if name]


def our_oql_path_length(dump, name, address):
    """Objects on the path of OQL's @gcRootPath, for one object:
    every path in a result costs a pass over the whole graph."""
    query = f'SELECT @gcRootPath FROM "{name}" WHERE @objectAddress = "0x{address:08X}"'
    out = subprocess.run([str(BIN), "query", str(dump), query, *KEEP_OURS], capture_output=True, text=True)
    found = re.search(r"^GcRoot/(.*)$", out.stdout, re.M)
    if not found:
        return 0
    cut = re.search(r"\[\d+ of (\d+) objects omitted\]", found[1])  # a long path says its length
    return int(cut[1]) if cut else found[1].count(" -> ")


def deep_target(dump, classes):
    """(name, address) of one object with a long path. Some made-up dumps chain
    so many nodes that listing every path is far too much output, so a node deep
    in the chain is taken; elsewhere, the object OQL puts furthest from a root."""
    if "DumpSet$Node" in classes:
        query = f'oql "SELECT s.@objectAddress FROM DumpSet$Node s WHERE (s.id = {CHAIN_NODE})"'
        return "DumpSet$Node", int(csv_rows(mat_query(dump, query))[0][0])
    if CHAIN_CLASS in classes:
        query = f'oql "SELECT s.@objectAddress, s.@retainedHeapSize FROM {CHAIN_CLASS} s"'
        nodes = sorted(csv_rows(mat_query(dump, query)), key=lambda row: int(row[1]), reverse=True)
        return CHAIN_CLASS, int(nodes[CHAIN_DEPTH][0])
    query = 'SELECT @objectAddress, @gcRootPath FROM "*"'
    out = subprocess.run([str(BIN), "query", str(dump), query, "--full-paths", *KEEP_OURS],
                         capture_output=True, text=True, check=True)
    paths = [line for line in out.stdout.splitlines() if " | GcRoot/" in line]
    return "deepest", int(max(paths, key=lambda line: line.count(" -> ")).split()[0], 16)


def diff_paths(dump, classes):
    """[(instance, MAT, ours)]: the shortest path has MAT's length, and MAT knows
    every reference on it under the same field name."""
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
        length = our_oql_path_length(dump, oql_class, target)
        if length != len(expected):
            rows.append((f"{what} OQL", f"{len(expected)} objects", f"{length} objects"))
        if not expected or len(path) != len(expected):
            rows.append((what, f"{len(expected)} objects", f"{len(path)} objects"))
            continue
        if name == deep[0]:
            continue  # each reference costs two MAT runs, so only the length is compared
        for (parent, _), (child, field) in zip(path, path[1:]):
            if (parent, child) not in references:
                references[parent, child] = mat_field_names(dump, parent, child)
            names = references[parent, child]
            # Ours names some references in its own way, in () or <>.
            if not names or (field not in names and not field.startswith(("(", "<"))):
                rows.append((f"{what} {parent:#x} -> {child:#x}", names, field))
    return rows + diff_flame_roots(dump, kinds)


# The targets of `path2gc`: samples of these selects.
PATH_TARGETS = ["java.lang.Thread", "java.lang.String", "byte[]", "char[]", "java.lang.Object",
                "java.util.HashMap$Node", "INSTANCEOF java.lang.ClassLoader"]
# MAT replaces its default exclusions with these; ours takes the same words.
PATH_EXCLUDES = ["none.None:none",
                 "java.util.HashMap$Node:value java.util.ArrayList:elementData",
                 "java.util.HashMap java.lang.Thread:contextClassLoader,threadLocals"]
# Our names for the kinds of GC root, as MAT shows them after an object.
ROOT_SUFFIXES = {"system class": "System Class", "thread": "Thread", "JNI global": "JNI Global",
                 "JNI local": "JNI Local", "Java frame": "Java Local", "unknown root": "Unknown",
                 "busy monitor": "Busy Monitor", "thread block": "Thread Block",
                 "native stack": "Native Stack", "unreachable": "Unreachable"}
# Longer first paths are not opened level by level: each level is a run.
PATH_LEVELS = 60


def mat_path_rows(text):
    """[(depth, address, field, root kinds)] of MAT's tree of paths."""
    rows = []
    for line in text.splitlines():
        found = re.match(r"((?:[| ]  )*)([|']- )?(.*?)\s*\|\s*[\d,]+\s*\|", line)
        if not found or not (at := re.search(r"^(.*?) @ (0x[0-9a-f]+)(.*)$", found[3])):
            continue
        words = at[1].split(" ")[:-1]
        if words and words[-1] == "class":
            words.pop()
        kinds = {name for name in ROOT_SUFFIXES.values()
                 if re.search(rf"(?:^|\s){name}(?:,|$)", at[3])}
        rows.append((len(found[1]) // 3 + bool(found[2]), int(at[2], 16), " ".join(words), kinds))
    return rows


def our_path_rows(dump, target, options):
    """The same of `run path2gc`: the object, and the rows under every row of
    the first path. `None` if that path is too long to open."""
    def level(path):
        out = dump.parent / "query.txt"
        opened = ["--expand", ",".join(["1"] * path)] if path else []
        run([str(BIN), "run", str(dump), *KEEP_OURS, *opened, "path2gc", f"{target:#x}", *options],
            out)
        rows = []
        for line in out.read_text().partition("Matched:")[2].splitlines()[1:]:
            if line.startswith("0x"):
                cells = [cell.strip() for cell in line.split("|")]
                kinds = {ROOT_SUFFIXES[k] for k in cells[-1].split(", ") if k}
                rows.append((path, int(cells[0], 16), cells[-2].removesuffix(" of"), kinds))
        return rows

    def under(path):
        rows = level(path)
        if not rows:
            return []
        if path == PATH_LEVELS:
            raise OverflowError
        return rows[:1] + under(path + 1) + rows[1:]

    try:
        return under(0)
    except OverflowError:
        return None


def diff_path2gc(dump, classes):
    """[(command, MAT, ours)]: `run path2gc` has the tree MAT shows: every object,
    field name and kind of root along the first path, and what branches off it."""
    targets = []
    for name in PATH_TARGETS:
        if name.split()[-1] in classes:
            targets += [int(row[0]) for row in mat_sample(
                dump, f'oql "SELECT s.@objectAddress FROM {name} s"', PATH_SAMPLE)]
    cases = [(target, paths, None) for target in targets for paths in (1, 30)]
    # With the exclusions the menu offers by name; one without any is the None above.
    offered = [arguments[1] for _, arguments in our_presets()["path2gc"] if arguments]
    cases += [(target, 30, excludes) for target in targets[1::3]
              for excludes in [*PATH_EXCLUDES, *offered]]
    rows = []
    for target, paths, excludes in cases:
        # MAT reads `$` in a pattern as the end of the name; ours takes it as it is.
        # MAT takes no empty value: a class there is none of leaves out nothing.
        theirs = "" if excludes is None else \
            " -excludes " + (excludes or "none.None:none").replace("$", "\\$")
        command = f"path2gc {target:#x} -numberOfPaths {paths}{theirs}"
        options = ["-numberOfPaths", str(paths)]
        if excludes is not None:
            options += ["-excludes", excludes]
        actual = our_path_rows(dump, target, options)
        if actual is None:
            continue
        expected = mat_path_rows(mat_page(dump, command))
        # MAT names no kind of root for the object asked about, and ours does.
        # What looks like one there can be the object's text, as in a thread
        # named "Notification Thread".
        expected, actual = ([(*row[:3], row[3] if row[0] else set()) for row in rows_of]
                            for rows_of in (expected, actual))
        if expected != actual:
            differ = next((i for i, (a, b) in enumerate(zip(expected, actual)) if a != b),
                          min(len(expected), len(actual)))
            rows.append((f"{command} (row {differ} of {len(expected)}/{len(actual)})",
                         expected[differ:differ + 2], actual[differ:differ + 2]))
    return rows


@functools.cache
def our_presets():
    """{query: [(label, arguments)]}: the menu entries the MCP tools declare."""
    reply = subprocess.run([str(BIN), "serve"], capture_output=True, text=True, check=True,
                           input=json.dumps({"id": 1, "method": "list_tools"}) + "\n")
    tools = json.loads(reply.stdout.split("\n")[0])["result"]["tools"]
    return {tool["name"].removeprefix("run_"): [(p["label"], p["arguments"]) for p in tool["presets"]]
            for tool in tools if tool.get("presets")}


def diff_presets(dump, top_level):
    """[(command, MAT, ours)]: each entry of `list_objects` opens to what MAT's
    OQL says is on that side. Those of `path2gc` and `class_references` are
    compared with their queries."""
    rows = [("a preset with nothing to compare it", None, query)
            for query in our_presets()
            if query not in ("list_objects", "path2gc", "class_references")]
    for _, arguments in our_presets()["list_objects"]:
        way = "inbounds" if "-inbound" in arguments else "outbounds"
        for address, _ in top_level[:3]:
            command = ["list_objects", hex(address), *arguments]
            ours = {int(line.split(" | ")[0], 16)
                    for line in our_rows(dump, command, expand=(1,))}
            page = mat_query(dump, f'oql "SELECT s.@objectAddress FROM OBJECTS '
                                   f'( SELECT OBJECTS {way}(o) FROM OBJECTS {address:#x} o ) s"')
            theirs = {int(cell.replace(",", "")) for cell in
                      (row[0] for row in list(csv.reader(io.StringIO(page)))[1:] if row)}
            if theirs != ours:
                rows.append((" ".join(command), sorted(theirs - ours)[:5], sorted(ours - theirs)[:5]))
    return rows


# The sets of `merge_shortest_paths`: the instances of the first of these a dump
# has, and the exclusions and groupings each is asked with.
MERGE_SETS = ["DumpSet$Node", "DumpSet$Value", "java.lang.String", "java.util.HashMap$Node",
              "java.lang.Thread", "java.lang.Object", "java.util.HashMap"]
MERGE_SET_COUNT = 4
MERGE_CASES = [(None, None), ("none.None:none", "FROM_GC_ROOTS"),
               (None, "FROM_GC_ROOTS_BY_CLASS"), (None, "FROM_OBJECTS_BY_CLASS"),
               (PATH_EXCLUDES[1], "FROM_GC_ROOTS_BY_CLASS"),
               (PATH_EXCLUDES[2], "FROM_GC_ROOTS")]
# Sets of one object whose whole path is compared for length.
MERGE_CHAINS = 3


def merged_rows(rows):
    """The rows in an order both programs have: rows that reach as many of the
    set have none in MAT."""
    return sorted(rows, key=lambda row: (-row[1], row))


def mat_merged_rows(dump, command):
    """[(address or class, numbers...)] of MAT's merged paths, by referenced objects."""
    page, log = ask_mat(dump, command, ["-format=txt", f"-limit={NO_LIMIT}"], "*_Query/pages/*")
    if page is None:
        if NO_ROWS in log:
            return []
        raise ToolError(f"MAT gave no tree for {command!r}:\n{log[-2000:]}")
    header = next(line for line in page.splitlines() if line.startswith("Class Name"))
    columns = [cell.strip() for cell in header.split("|")][1:]
    rows = []
    for line in page.splitlines():
        cells = [cell.strip() for cell in line.rsplit("|", len(columns))]
        if len(cells) <= len(columns) or line == header or cells[0].startswith("Total:"):
            continue
        numbers = [int(cell.replace(",", "")) for cell in cells[1:]]
        address = re.search(r" @ (0x[0-9a-f]+)", cells[0])
        # The referenced objects first, as the rows are ordered by them.
        at = columns.index("Referenced Objects")
        numbers = [numbers[at], *numbers[:at], *numbers[at + 1:]]
        rows.append((int(address[1], 16) if address else cells[0], *numbers))
    return merged_rows(rows)


def our_merged_rows(dump, values, options, expand=()):
    """The same of `run merge_shortest_paths`, and what it says of the set."""
    out = dump.parent / "query.txt"
    opened = ["--expand", ",".join(map(str, expand))] if expand else []
    run([str(BIN), "run", str(dump), *KEEP_OURS, *opened, "merge_shortest_paths", values,
         *options], out)
    text = out.read_text()
    columns = re.search(r"^Columns: (.*)$", text, re.M)[1].split(", ")
    rows = []
    for line in text.partition("Matched:")[2].splitlines()[1:]:
        cells = [cell.strip() for cell in line.split("|")]
        if len(cells) != len(columns):
            continue
        row = dict(zip(columns, cells))
        numbers = [int(row["referenced_objects"])]
        if "address" in row:
            numbers += [int(row[name]) for name in
                        ("shallow_size", "referenced_shallow_size", "retained_size")]
            rows.append((int(row["address"], 16), *numbers))
        else:
            numbers += [int(row["objects"]), int(row["referenced_shallow_size"])]
            rows.append((row["class"], *numbers))
    return merged_rows(rows), re.search(r"^Paths: (.*)$", text, re.M)[1]


def diff_merged_paths(dump, classes):
    """[(command, MAT, ours)]: `run merge_shortest_paths` has MAT's top rows under
    every grouping, and for a set of one object a path of the length of MAT's
    shortest. MAT's batch pages open no row below the top."""
    rows = []
    names = [name for name in MERGE_SETS if name in classes][:MERGE_SET_COUNT]
    for name in names:
        for excludes, grouping in MERGE_CASES:
            # MAT reads `$` in a pattern as the end of the name; ours takes it as it is.
            theirs, options = "", []
            if excludes is not None:
                theirs = " -excludes " + excludes.replace("$", "\\$")
                options = ["-excludes", excludes]
            if grouping is not None:
                theirs += f" -groupby {grouping}"
                options += ["-groupBy", grouping]
            command = f"merge_shortest_paths {name}{theirs}"
            expected = mat_merged_rows(dump, command)
            actual, said = our_merged_rows(dump, name, options)
            if expected != actual:
                differ = next((i for i, (a, b) in enumerate(zip(expected, actual)) if a != b),
                              min(len(expected), len(actual)))
                rows.append((f"{command} (row {differ} of {len(expected)}/{len(actual)})",
                             expected[differ:differ + 2], actual[differ:differ + 2]))
    # DumpSet's nodes are a chain so long that MAT's text page of a path overflows.
    for name in [name for name in names if name != "DumpSet$Node"][-1:]:
        targets = mat_sample(dump, f'oql "SELECT s.@objectAddress FROM {name} s"', MERGE_CHAINS)
        for target in (int(row[0]) for row in targets):
            command = f"path2gc {target:#x} -excludes none.None:none"
            expected = len(first_branch(parse_tree(mat_page(dump, command))))
            length = 0
            while length <= PATH_LEVELS:
                level = our_merged_rows(dump, f"{target:#x}", ["-excludes", "none.None:none"],
                                        [1] * length)[0]
                if not level:
                    break
                length += 1
            if length <= PATH_LEVELS and length != expected:
                rows.append((f"{command} against the merged path", f"{expected} objects",
                             f"{length} objects"))
    return rows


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


# (MAT's pattern, the same as a class_pattern): each matches several classes.
PATTERNS = [(p, "^" + p.replace("$", "\\$") + "$")
            for p in (r"DumpSet$Node", r"DumpSet.*", r"java\.util\..*", r"java\.lang\..*")]


def diff_policy(dump, classes, top_level, leaks):
    """[(rule, MAT, what ci-check sees)] for dominator_root_count, against the
    size of MAT's top level, and a retained_size scope=class rule per class.
    A scope=class rule with a class_pattern reads MAT's retained set of the
    pattern. A scope=leak_suspect rule reads the listed suspect of the class, and is not
    available, never 0, for a class that has none."""
    suspects = [(name, max((l["retained_size_bytes"] for l in leaks if l["class_name"] == name),
                           default=None))
                for name in sorted({name for name, _ in classes} | {l["class_name"] for l in leaks})
                + ["no.such.Class"]]
    sets = mat_retained_sets(dump, [mat for mat, _ in PATTERNS])
    patterns = [(f"p{number}", ours, sum(shallow for _, shallow in table.values()))
                for number, ((_, ours), table) in enumerate(zip(PATTERNS, sets))]
    policy = dump.parent / "policy.toml"
    policy.write_text("".join(
        f'[[rule]]\nid = "{number}"\npredicate = "retained_size"\nop = "=="\nvalue = {size}\n'
        f'severity = "error"\nmode_requirement = "deep_only"\nscope = "class"\nclass = \'{name}\'\n'
        for number, (name, size) in enumerate(classes))
        + "".join(
        f'[[rule]]\nid = "{rule}"\npredicate = "retained_size"\nop = "=="\nvalue = {size}\n'
        f'severity = "error"\nmode_requirement = "deep_only"\nscope = "class"\n'
        f'class_pattern = \'{pattern}\'\n'
        for rule, pattern, size in patterns)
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
    rules += patterns
    rows = [(name, size, actual.get(rule)) for rule, name, size in rules if actual.get(rule) != size]
    for number, (name, size) in enumerate(suspects):
        rule = f"s{number}"
        seen = "not available" if rule in unavailable else actual.get(rule)
        expected = "not available" if size is None else size
        if seen != expected:
            rows.append((f"leak_suspect {name}", expected, seen))
    return rows


def tiny_dump(path):
    """An HPROF with one rooted byte[0]: the smallest dump with an object graph.
    It holds as many heaps as --heap asks for, so that one can be chosen."""
    record = lambda tag, body: struct.pack(">BII", tag, 0, len(body)) + body
    heap = (struct.pack(">BI", 0xFF, 1)  # ROOT_UNKNOWN
            + struct.pack(">BIIIB", 0x23, 1, 0, 0, 8))  # byte[0]
    path.write_bytes(b"JAVA PROFILE 1.0.2\0" + struct.pack(">IQ", 4, 0) + record(0x0C, heap) * int(os.environ.get("MNEMOSYNE_HEAP_NUMBER", 1)))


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


# `FROM` patterns: a star stands for any text, in any place.
STARS = ["java.lang.*", "*.String", "*String*", "java.*Map*", "*a*util*Entry*", "*[]", "*[]*[]", "*"]


def diff_star_patterns(dump, mat):
    """[(pattern, MAT, ours)] where a query does not find as many objects as MAT's
    histogram has in the classes the pattern fits."""
    rows = []
    for pattern in STARS:
        fits = re.compile(".*".join(map(re.escape, pattern.split("*"))), re.S)
        expected = sum(count for name, (count, _) in mat.items() if fits.fullmatch(name))
        out = subprocess.run(
            [str(BIN), "query", str(dump), f'SELECT @objectId FROM "{pattern}"', *KEEP_OURS],
            capture_output=True, text=True, check=True).stdout
        found = int(re.search(r"^Matched: (\d+)", out, re.M)[1])
        if found != expected:
            rows.append((pattern, expected, found))
    return rows


def diff_changed_classes(dump, mat):
    """[(place, MAT, ours)]: `diff` from the tiny dump lists as changed classes
    the ten whose shallow size differs most in MAT's histogram, in both modes."""
    before = dump.parent / "tiny.hprof"
    tiny_dump(before)
    # The tiny dump names no class, so every class of this one starts at 0.
    changed = [(name, 0, shallow) for name, (_, shallow) in mat.items() if shallow]
    expected = sorted(changed, key=lambda c: (-abs(c[2] - c[1]), c[0]))[:10]
    log = dump.parent / "class-diff.log"
    rows = []
    for mode in ("class", "object"):
        run([str(BIN), "diff", str(before), str(dump), "--mode", mode, "--format", "json"], log)
        out = log.read_text()
        answer = json.loads(out[out.index("{"):])
        listed = [(d["name"], d["before_bytes"], d["after_bytes"])
                  for d in answer["changed_classes"] or []]
        # The tiny dump's one array is a changed row too: `<unknown>`, to 0.
        if answer.get("changed_class_total") != len(changed) + 1:
            rows.append((f"{mode} total", len(changed) + 1, answer.get("changed_class_total")))
        rows += [(f"{mode} #{n}", want, got)
                 for n, (want, got) in enumerate(itertools.zip_longest(expected, listed))
                 if want != got]
    return rows


def diff_cut_lists(dump, mat, report, top_level):
    """[(list, the line MAT's totals call for, None)]: a list cut short in the
    text of `analyze` says how many rows there are. The dominator list also in
    Markdown and TOON."""
    log = dump.parent / "cut-lists.log"
    run([str(BIN), "analyze", str(dump), *KEEP_OURS], log)
    text = log.read_text()
    objects = sum(n for n, _ in mat.values())
    unreachable = len((report.get("unreachable") or {}).get("by_class", []))
    expected = [
        ("histogram", len(mat), f"Showing 10 of {len(mat)} groups."),
        ("leak suspects", objects,
         f"Showing 10 of {objects} objects that match the leak filters."),
        ("unreachable", unreachable, f"Showing 10 of {unreachable} classes."),
    ]
    rows = [(what, line, None) for what, total, line in expected
            if total > 10 and line not in text]
    listed = len(report["graph"]["dominators"])
    if top_level > listed:
        note = f"Showing {listed} of {top_level} top-level objects."
        for form, line in (("text", note), ("markdown", note),
                           ("toon", f"total_top_level_objects={top_level}\n")):
            if form != "text":
                run([str(BIN), "analyze", str(dump), "--format", form, *KEEP_OURS], log)
                text = log.read_text()
            if line not in text:
                rows.append((f"dominators, {form}", line.strip(), None))
    return rows


def diff_text(source, dump, report):
    """[(what, expected, got)]: the text of `analyze` says each section once and
    holds no control character but the line break. On text-values.hprof, also:
    one row for each value, and the worker thread retains what MAT says."""
    log = dump.parent / "analyze-text.log"
    command = [str(BIN), "analyze", str(dump), "--threads", "--strings", "--classloaders",
               "--by-referrer", *KEEP_OURS]
    rows, texts = [], {}
    for name, extra in (("terminal", []), ("text file", ["--format", "text"]),
                        ("markdown file", ["--format", "markdown"])):
        out = dump.parent / "analyze.out"
        # stdout only: the log on stderr is not the report.
        done = subprocess.run(command + extra + (["--output-file", str(out)] if extra else []),
                              capture_output=True, check=True)
        data = out.read_bytes() if extra else done.stdout
        bad = sum(byte < 32 and byte != 10 for byte in data)
        if bad:
            rows.append((f"{name}: control bytes", 0, bad))
        texts[name] = data.decode(errors="replace")
    terminal = texts["terminal"]
    for heading, least in (("Histogram", 1), ("ClassLoader Report", 1),
                           ("Duplicate [Cc]lasses", 0), ("Top referenced", 1),
                           ("Thread Report", 1)):
        found = len(re.findall(f"(?m)^{heading}", terminal))
        if not least <= found <= 1:
            rows.append((f"terminal: {heading} headings", 1, found))
    if "Thread Locals" in terminal or "Dominated Objects" not in terminal:
        rows.append(("thread column", "Dominated Objects", "Thread Locals"))
    if source.name == "text-values.hprof":
        for value in (r"worker\nsecond line", r"line one\nline two |pipe|"):
            found = sum(line.startswith("|") and value in line for line in terminal.splitlines())
            if found != 1:
                rows.append((f"terminal: table rows of {value}", 1, found))
        mat = [int(size) for name, size in (row[:2] for row in mat_table(
            dump, "SELECT toString(t.name), t.@retainedHeapSize FROM java.lang.Thread t"))
            if name.startswith("worker")]
        ours = [t["retained_bytes"] for t in report.get("thread_report", {}).get("top_retainers", [])
                if t["name"] == "worker\nsecond line"]
        if mat != ours or not mat:
            rows.append(("worker thread retained", mat, ours))
    return rows


def diff_threads(dump, report):
    """[(what, MAT, ours)]: all threads together retain MAT's retained set of them.
    None if the dump has no java.lang.Thread."""
    table = parse_histogram(
        mat_query(dump, "show_retained_set SELECT * FROM INSTANCEOF java.lang.Thread;"))
    expected = sum(shallow for _, shallow in table.values())
    actual = report.get("thread_report", {}).get("total_thread_retained")
    return [] if expected == actual else [("total_thread_retained", expected, actual)]


CHM = "java.util.concurrent.ConcurrentHashMap"


def mat_table(dump, select):
    return csv_rows(mat_query(dump, f'oql "{select}"'))


def mat_elements(dump, array, select):
    """`select` over what the array at this address refers to. MAT also gives a
    row of empty values for the array's class."""
    return mat_table(dump, f"SELECT {select} FROM OBJECTS ( SELECT OBJECTS outbounds(a) "
                           f"FROM OBJECTS {hex(int(array))} a ) e")


def diff_collections(dump, report, classes):
    """[(what, MAT, ours)] for the collection report: how many there are, the
    unused slots of each type times the reference size, and the size and capacity
    of each one listed. The values come from the fields MAT reads. A
    ConcurrentHashMap's size is what its size() returns, baseCount plus the
    counterCells: MAT's own collection queries read baseCount alone.
    None if the dump has none of these classes."""
    found = report.get("collection_report")
    if found is None:
        return None
    number = lambda text: 0 if text in ("", "null") else int(text, 0)
    maps = {}  # type name -> {address: (size, capacity)}
    backing = set()
    if "java.util.HashSet" in classes:
        rows = mat_table(dump, "SELECT s.@objectAddress, s.map.size, s.map.table.@length, "
                               "s.map.@objectAddress FROM java.util.HashSet s")
        maps["java.util.HashSet"] = {number(r[0]): (number(r[1]), number(r[2])) for r in rows}
        backing = {number(r[3]) for r in rows}
    for name, array in (("java.util.HashMap", "table"), ("java.util.ArrayList", "elementData")):
        if name in classes:
            rows = mat_table(dump, f"SELECT s.@objectAddress, s.size, s.{array}.@length FROM {name} s")
            maps[name] = {number(r[0]): (number(r[1]), number(r[2]))
                          for r in rows if number(r[0]) not in backing}
    if CHM in classes:
        # Java 8 and later load the Segment class but make none.
        segmented = bool(classes.get(f"{CHM}$Segment", (0,))[0])
        fields = "s.segments.@objectAddress" if segmented else \
            "s.baseCount, s.table.@length, s.counterCells.@objectAddress"
        maps[CHM] = {}
        for address, *values in mat_table(dump, f"SELECT s.@objectAddress, {fields} FROM {CHM} s"):
            if segmented:
                parts = [(number(n), number(c)) for n, c, *_ in
                         mat_elements(dump, values[0], "e.count, e.table.@length")]
                size, capacity = map(sum, zip(*parts))
            else:
                base, capacity, cells = values[:3]
                size, capacity = number(base), number(capacity)
                if number(cells):
                    size += sum(number(v[0]) for v in mat_elements(dump, cells, "e.value"))
            maps[CHM][number(address)] = (max(size, 0), capacity)
    if not maps:
        return None
    # The reference size, from the size MAT gives a large Object[].
    length, used = next((number(n), number(u)) for n, u, *_ in mat_table(
        dump, "SELECT a.@length, a.@usedHeapSize FROM java.lang.Object[] a WHERE a.@length > 64"))
    reference = 4 if used < 24 + 6 * length else 8
    rows = []
    summary = found["summary_by_type"]
    expected = {name: (len(all_), sum(max(c - n, 0) for n, c in all_.values()) * reference)
                for name, all_ in maps.items() if all_}
    for name, (count, waste) in expected.items():
        ours = summary.get(name, {})
        for what, mat, actual in (("count", count, ours.get("count")),
                                  ("waste", waste, ours.get("total_waste"))):
            if mat != actual:
                rows.append((f"{name} {what}", mat, actual))
    listed = {(c["collection_type"], c["object_id"]): (c["size"], c["capacity"])
              for c in found["oversized_collections"]}
    for name, all_ in maps.items():
        for address, (size, capacity) in all_.items():
            mat = (size, capacity) if capacity and size <= capacity / 4 else None
            if mat != listed.get((name, address)):
                rows.append((f"{name} {hex(address)} (size, capacity)", mat, listed.get((name, address))))
    return rows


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
    """[(address, MAT retained or None, ours or None)]: the report lists MAT's
    largest top-level objects, and lists no other kind, with MAT's sizes."""
    mat_sizes = dict(mat)
    ours = {
        int(d["object_id"], 16): d.get("retained_size", 0)
        for d in report["graph"]["dominators"]
        if d["immediate_dominator"] is None
    }
    addresses = dict.fromkeys([a for a, _ in mat[:TOP]] + list(ours))
    return [(hex(a), mat_sizes.get(a), ours.get(a)) for a in addresses
            if mat_sizes.get(a) != ours.get(a)]


def diff_dominated(dump, report):
    """[(address, MAT, ours)] for how many objects each listed dominator
    immediately dominates, which they are, and whether `inspect` lists them
    largest retained first."""
    rows = []
    for d in report["graph"]["dominators"]:
        address = d["object_id"]
        mat = {int(row[0]): int(row[1]) for row in csv_rows(mat_query(
            dump, "oql \"SELECT x.@objectAddress, x.@retainedHeapSize FROM OBJECTS "
            f"( SELECT OBJECTS dominators(s) FROM OBJECTS {address} s ) x\""))}
        if len(mat) != d["dominates"]:
            rows.append((address, len(mat), d["dominates"]))
        out = dump.parent / "inspect.json"
        run([str(BIN), "inspect", str(dump), "--object-id", address, "--format", "json",
             "--all-references", *KEEP_OURS], out)
        text = out.read_text()
        ours = [int(child["object_id"], 16) for child in
                json.loads(text[text.index("{"):])["dominator_children"]]
        sizes = [mat.get(child) for child in ours]
        if sorted(ours) != sorted(mat):
            rows.append((f"{address} children", len(mat), len(ours)))
        elif sizes != sorted(mat.values(), reverse=True):
            first = next(i for i, (a, b) in enumerate(
                zip(sorted(mat.values(), reverse=True), sizes)) if a != b)
            rows.append((f"{address} child {first}", max(list(mat.values())[first:]),
                         sizes[first]))
    return rows


def diff_retained(dump):
    """[(address, MAT, ours)] for the retained size of every object."""
    text = mat_query(
        dump, 'oql "SELECT s.@objectAddress, s.@retainedHeapSize FROM INSTANCEOF java.lang.Object s"')
    mat = {int(row[0]): int(row[1]) for row in csv_rows(text)}
    out = dump.parent / "retained.txt"
    run([str(BIN), "query", str(dump), 'SELECT @objectAddress, @retainedSize FROM "*"',
         *KEEP_OURS], out)
    ours = {int(a, 16): int(size) for a, size in
            re.findall(r"^(0x[0-9A-F]+) \| (\d+)$", out.read_text(), re.M)}
    differ = sorted((a for a in mat.keys() | ours.keys() if mat.get(a) != ours.get(a)),
                    key=lambda a: (-abs(mat.get(a, 0) - ours.get(a, 0)), a))
    return [(hex(a), mat.get(a), ours.get(a)) for a in differ]


def diff_leak_records(dump, leaks):
    """[(leak id, MAT, ours)]: every leak record has its own id, names one object,
    and counts and sizes that object's retained set as MAT does."""
    ids = [leak["id"] for leak in leaks]
    rows = [(name, "one record with this id", ids.count(name))
            for name in sorted(set(ids)) if ids.count(name) > 1]
    rows += [(leak["id"], "an object", "no object_id")
             for leak in leaks if "object_id" not in leak]
    named = [leak for leak in leaks if "object_id" in leak]
    if not named:
        return rows
    sets = mat_retained_sets(dump, [hex(leak["object_id"]) for leak in named])
    for leak, table in zip(named, sets):
        expected = (sum(count for count, _ in table.values()),
                    sum(shallow for _, shallow in table.values()))
        seen = (leak.get("retained_objects"), leak["retained_size_bytes"])
        if expected != seen:
            rows.append((f"{leak['id']} (objects, bytes)", expected, seen))
    return rows


def diff_loaders(dump, report):
    """[(class loader or class, MAT, ours)]: the classes each loader defined and
    their instances, then how many classes have the same name."""
    # A loader is labelled "class @ address". The bootstrap loader has no address.
    mat = {}
    for label, classes, instances in (
            row[:3] for row in csv_rows(mat_query(dump, "ClassLoaderExplorerQuery"))):
        address = re.search(r" @ (0x[0-9a-f]+)", label)
        mat[int(address[1], 16) if address else 0] = (int(classes), int(instances))
    loaders = report["classloader_report"]
    ours = {l["object_id"]: (l["loaded_class_count"], l["instance_count"])
            for l in loaders["loaders"]}
    twice = {java_name(row[0]): int(row[1])
             for row in csv_rows(mat_query(dump, "duplicate_classes"))}
    # MAT does not tell a name that several loaders share from one that a single
    # loader repeats, as the JVM does for its anonymous classes. We list them apart.
    our_twice = {g["class_name"]: g["class_count"]
                 for g in loaders["duplicate_classes"] + loaders["same_loader_duplicates"]}
    return ([(hex(k), mat.get(k), ours.get(k))
             for k in sorted(mat.keys() | ours) if mat.get(k) != ours.get(k)]
            + [(k, twice.get(k), our_twice.get(k))
               for k in sorted(twice.keys() | our_twice) if twice.get(k) != our_twice.get(k)])


def mat_reports(dump, commands, params=""):
    """[CSV]: the table each command gives. One report asks for all of them, so
    MAT runs once."""
    report = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<section name="sets" xmlns="http://www.eclipse.org/mat/report.xsd">\n'
        f'<param key="format" value="csv"/><param key="limit" value="{NO_LIMIT}"/>{params}\n'
        + "".join(
            f'<query name="c{i}_"><command>{escape(command)}'
            "</command></query>\n" for i, command in enumerate(commands))
        + "</section>\n")
    pages = ask_mat_report(dump, report, len(commands))
    return [pages[i] for i in range(len(commands))]


def mat_tables(dump, commands):
    """[{class: (objects, shallow)}]: the class table each command gives."""
    return [parse_histogram(page) for page in mat_reports(dump, commands)]


# What the last row asked of `our_rows` stands for; each job has its own.
LAST = threading.local()


# The flags of `run` whose value is the next argument.
VALUED = {"-skip", "-f", "-x", "-collection", "-size_attribute", "-array_attribute",
          "-key_attribute", "-value_attribute", "-pattern", "-field",
          "-minimumWaste", "-referent_attribute", "-sample", "-number"}


def our_rows(dump, arguments, row=None, expand=(), offset=0, limit=None, sort=None, filters=()):
    """The rows of `run`, after checking that the query's MCP tool gives the same
    and that the totals are the sums of all rows. A cut list ends with its "Not
    shown" line. With `row`, `LAST.selection` is what that row stands for,
    the same from both."""
    out = dump.parent / "query.txt"
    options = ["--row", str(row)] if row else []
    if expand:
        options += ["--expand", ",".join(map(str, expand))]
    if offset:
        options += ["--offset", str(offset)]
    if limit is not None:
        options += ["--limit", str(limit)]
    if sort:
        options += ["--sort", sort]
    for criteria in filters:
        options += ["--filter", criteria]
    run([str(BIN), "run", str(dump), *KEEP_OURS, *options, *arguments], out, keep_names=True)
    told = dict(line.split(": ", 1) for line in out.read_text().partition("Matched:")[0].splitlines()
                if line.startswith(("Selection:", "OQL:")))
    lines = out.read_text().partition("Matched:")[2].splitlines()[1:]
    name, *values = arguments
    wanted = 10 ** 9 if limit is None else limit
    params = {"heap_path": str(dump), "limit": wanted}
    if expand:
        params["expand"] = list(expand)
    if offset:
        params["offset"] = offset
    if sort:
        params["sort"] = sort
    if filters:
        params["filter"] = list(filters)
    objects, words = [], iter(values)
    for v in words:
        if v in VALUED:  # the value is the next word
            params[v[1:]] = next(words)
        elif v.startswith("-") and "=" in v:
            name_, number = v[1:].split("=")
            params[name_] = int(number)
        elif v.startswith("-"):
            params[v[1:]] = True
        else:
            objects.append(v)
    if objects:
        params["objects"] = objects
    if KEEP_OURS:
        params["keep_unreachable"] = True
    if row:
        params["row"] = row
    def ask():
        reply = subprocess.run(
            [str(BIN), "serve"], capture_output=True, text=True, check=True,
            input=json.dumps({"id": 1, "method": "run_" + name, "params": params}) + "\n")
        # A string of the reply may hold U+2028, which ends no line of it.
        answer = json.loads(reply.stdout.rstrip("\n").split("\n")[-1])
        if not answer.get("success"):
            raise ToolError(f"run_{name} failed: {answer}")
        return answer["result"]

    result = ask()
    # A reply holds at most 100000 rows, so read the rest page by page.
    while "more" in result and len(result["rows"]) < wanted:
        params["offset"] = offset + len(result["rows"])
        params["limit"] = wanted - len(result["rows"])
        page = ask()
        if not page["rows"] or page["total_rows"] != result["total_rows"]:
            raise ToolError(f"run_{name}: no page at {params['offset']} of {result['total_rows']} rows")
        result["rows"] += page["rows"]
        if "has_children" in result:
            result["has_children"] += page["has_children"]
        if "object_names" in result:
            result["object_names"] += page["object_names"]
        if "more" in page:
            result["more"] = page["more"]
        else:
            del result["more"]
    LAST.rows = result["rows"]
    LAST.names = result.get("object_names", [])
    LAST.selection = selection = result.get("selection")
    if row and told != {
            "Selection": f"{selection['objects']} objects, {selection['description']} "
                         f"(row {selection['row']} of {selection['query']})",
            "OQL": selection["oql"] or "not available"}:
        raise ToolError(f"run and run_{name} differ on the selection: {told} and {selection}")
    def shown(kind, v):
        if kind == "Id":
            return f"0x{v:08X}"
        if kind == "Share":
            return f"{v[0] * 100 / max(v[1], 1):.2f}%"
        return str(v)

    # A cell with no value is the bare word "Null".
    tool = [" | ".join("null" if cell == "Null" else shown(*next(iter(cell.items()))) for cell in cells)
            for cells in result["rows"]]
    # The name is the last cell of a line of `run`; `diff_object_names` compares
    # the names with MAT's, so the other checks get the rows without them.
    names = [f" | {shown_name(name or '')}" for name in result.get("object_names", [])]
    names = names or [""] * len(tool)
    more = result.get("more")
    if more:
        totals = "".join(f", {c['name']} {more[c['name']]}" for c in result["columns"] if c["total"])
        tool.append(f"Not shown: {more['rows']} more rows{totals}")
    totals = result["totals"]
    tool.append(f"Total: {totals['rows']} rows" + "".join(
        f", {c['name']} {totals[c['name']]}" for c in result["columns"] if c["total"]))
    if complete := not offset and limit is None:
        for at, column in enumerate(result["columns"]):
            if column["total"] and totals[column["name"]] != sum(r[at]["Int"] for r in result["rows"] if r[at] != "Null"):
                raise ToolError(f"run_{name}: the total of {column['name']} is not the sum of its rows")
    # A line of `run` can hold line breaks from a name, so compare the text.
    shown_rows = len(tool) - 1
    told_rows = [line + name for line, name in zip(tool, names)] + tool[len(names):]
    if (complete and result["total_rows"] != shown_rows) or "\n".join(told_rows).splitlines() != lines:
        raise ToolError(f"run_{name} and `run {name}` differ for {values} row {row} {expand}")
    return "\n".join(tool[:-1]).splitlines()


def diff_dominator_tree(dump):
    """[(address, MAT, ours)]: `run dominator_tree` lists the top level of MAT's
    tree, with the same classes, sizes and shares of the heap, largest retained
    first. The levels under its rows hold what MAT says the object dominates,
    and pages of a level add up to the whole level."""
    expected, shares = {}, {}
    for row in csv_rows(mat_query(dump, "dominator_tree")):
        name, address = re.match(r"([\s\S]+?) @ (0x[0-9a-f]+)", row[0]).groups()
        # MAT labels an array with its length.
        expected[int(address, 16)] = (re.sub(r"\[\d+\]", "[]", name), int(row[1]), int(row[2]))
        shares[int(address, 16)] = float(row[3])
    lines = our_rows(dump, ["dominator_tree"])
    ours = [line.split(" | ") for line in lines]
    actual = {int(a, 16): (name, int(shallow), int(retained))
              for a, name, shallow, retained, _ in ours}
    rows = [(hex(a), expected.get(a), actual.get(a))
            for a in sorted(expected.keys() | actual.keys())
            if expected.get(a) != actual.get(a)]
    sizes = [int(line[3]) for line in ours]
    if len(ours) != len(actual) or sizes != sorted(sizes, reverse=True):
        rows.append(("rows", "each object once, largest retained first", len(ours)))
    # MAT gives the share to five places; we print a percentage to two.
    heap = sum(sizes)
    for a, _, _, retained, share in ours:
        mat = shares.get(int(a, 16))
        if mat is None:
            continue
        exact = int(retained) / max(heap, 1)
        if abs(exact - mat) > 0.0000051 or share != f"{int(retained) * 100 / max(heap, 1):.2f}%":
            rows.append((f"{a} share", mat, share))

    def under(address):
        return {int(r[0]): (int(r[1]), int(r[2])) for r in csv_rows(mat_query(
            dump, "oql \"SELECT x.@objectAddress, x.@usedHeapSize, x.@retainedHeapSize "
            f"FROM OBJECTS ( SELECT OBJECTS dominators(s) FROM OBJECTS {hex(address)} s ) x\""))}

    # The three largest rows that have rows under them, each followed one level
    # further down its own largest child that has any.
    paths = []
    for number, line in enumerate(ours[:50], 1):
        address = int(line[0], 16)
        if int(line[3]) == int(line[2]):
            continue
        children = [c.split(" | ") for c in our_rows(dump, ["dominator_tree"], expand=(number,))]
        paths.append(((number,), address, children))
        for below, child in enumerate(children[:20], 1):
            if int(child[3]) > int(child[2]):
                paths.append(((number, below), int(child[0], 16), [c.split(" | ") for c in our_rows(
                    dump, ["dominator_tree"], expand=(number, below))]))
                break
        if len(paths) >= 5:
            break
    for path, address, children in paths:
        mat = under(address)
        got = {int(a, 16): (int(shallow), int(retained)) for a, _, shallow, retained, _ in children}
        order = [int(line[3]) for line in children]
        if mat != got or len(got) != len(children) or order != sorted(order, reverse=True):
            rows.append((f"children of {hex(address)} at {path}", len(mat), len(got)))

    third = len(lines) // 3 + 1
    paged = []
    for offset in range(0, len(lines), third):
        page = our_rows(dump, ["dominator_tree"], offset=offset, limit=third)
        rest = ours[offset + third:]
        if rest:
            want = (f"Not shown: {len(rest)} more rows, shallow_size {sum(int(r[2]) for r in rest)}"
                    f", retained_size {sum(int(r[3]) for r in rest)}")
            if page.pop() != want:
                rows.append((f"page at {offset}", want, "another summary"))
        paged += page
    if paged != lines:
        rows.append(("pages", len(lines), len(paged)))
    return rows


# (filters as (column number, criteria), sort column number), the numbers being
# MAT's. MAT sorts text ascending and numbers descending.
HISTOGRAM_OPS = [
    ([(1, ">1000")], 0),
    ([(1, ">=100")], 1),
    ([(0, r"java\.util\..*")], 2),
    ([(0, "util")], None),
    ([(1, "<=3"), (2, "!=16")], 2),
    ([(1, "<>1"), (2, "<64")], 1),
    ([(2, "100..1000")], 0),
    ([(2, "!100..1000")], 1),
    ([(1, "U\\10..")], None),
    ([(1, "..1"), (2, "1000..")], 2),
    ([(1, "7")], None),
    ([(0, "no.such.Class")], None),
]
DOMINATOR_GROUPINGS = {"by_class": "BY_CLASS", "by_class_loader": "BY_CLASSLOADER",
                       "by_package": "BY_PACKAGE"}
TREE_OPS = [
    ([(1, ">100")], 2),
    ([(2, "100..10000")], 1),
    ([(3, ">0.05")], None),
    ([(3, ">1%")], 1),
    ([(3, "!..0.01")], 2),
]


def diff_grouped_top(dump, query, values, grouping):
    """[(command, MAT, ours)]: the top level of a grouped dominator tree, whole
    and filtered and sorted. `values` give the objects, to both."""
    def key(name):
        if grouping != "by_class_loader":
            return java_name(name)
        address = re.search(r"@ (0x[0-9a-fA-F]+)", name)
        return int(address[1], 16) if address else 0

    def ours(**arranged):
        arguments = [query, "-" + grouping, *values]
        return [line.split(" | ") for line in our_rows(dump, arguments, **arranged)]

    rows = []
    command = " ".join([query, *values, grouping])
    asked = " ".join([query, *values, "-groupBy", DOMINATOR_GROUPINGS[grouping]])
    # MAT's rows of a class loader are each one byte short of their objects'
    # sizes: its rows add up to less than its own heap size.
    short = 1 if grouping == "by_class_loader" else 0
    first = ours()
    actual = sorted((key(n), int(o), int(s), int(r)) for _, n, o, s, r, _ in first)
    # Where a loader's objects have no shallow size at all (class objects
    # without statics), MAT writes the loader's own size instead.
    empty = {k for k, _, shallow, _ in actual if shallow == 0} if short else set()

    def shallow_of(loader, written):
        if loader not in empty:
            return written + short
        own = csv_rows(mat_query(
            dump, f'oql "SELECT x.@usedHeapSize FROM OBJECTS {hex(loader)} x"'))
        return 0 if int(own[0][0]) == written else written + short

    expected = sorted((key(n), int(o), shallow_of(key(n), int(s)), int(r) + short)
                      for n, o, s, r, *_ in csv_rows(mat_query(dump, asked)))
    if expected != actual:
        rows.append((f"{command} rows", sorted(set(expected) - set(actual))[:5],
                     sorted(set(actual) - set(expected))[:5]))
    sizes = [int(line[4]) for line in first]
    if sizes != sorted(sizes, reverse=True):
        rows.append((f"{command} order", "largest retained first", sizes[:5]))
    mat = csv_rows(mat_query(dump, asked, options=["-filter=#1=>1", "-sort_column=#1"]))
    kept = ours(filters=["objects=>1"], sort="objects")
    if [int(r[1]) for r in mat] != [int(r[2]) for r in kept]:
        rows.append((f"{command} filtered and sorted", mat[:5], kept[:5]))
    return rows


def diff_shown_dominators(dump, top_level):
    """[(command, MAT, ours)]: `run show_dominator_tree` of a set has MAT's top
    rows: the set without the members that another member dominates."""
    threads = "SELECT * FROM java.lang.Thread;"
    # The largest objects and the strings: arrays that a string of the set
    # dominates drop out.
    sets = [
        ["java.lang.String"],
        ["java.lang.String", "byte[]", "char[]"],
        [hex(a) for a, _ in top_level[:3]] + ["java.lang.Integer"],
        ["java.util.*Map"],
        ["no.such.Class"],
    ]
    rows = []
    for values in sets + [[threads]]:
        oql = values == [threads]
        command = " ".join(["show_dominator_tree", *values])
        # MAT takes the OQL bare; our language wants the class name quoted.
        our_values = ['SELECT * FROM "java.lang.Thread";'] if oql else values
        ours = [line.split(" | ") for line in
                our_rows(dump, ["show_dominator_tree", *our_values])]
        text = mat_query(dump, command)
        expected = {}
        # A label holds the object's text, which can hold line breaks, so a
        # record is taken to end at its sizes and share.
        for name, address, shallow, retained in re.findall(
                r'^"?([^\n@]+?) @ (0x[0-9a-f]+)[\s\S]*?,(\d+),(\d+),[\d.E-]+,$', text, re.M):
            expected[int(address, 16)] = (re.sub(r"\[\d+\]", "[]", name), int(shallow), int(retained))
        if len(expected) == 0 and csv_rows(text):
            raise ToolError(f"no object read from MAT's answer for {command!r}")
        actual = {int(a, 16): (name, int(shallow), int(retained))
                  for a, name, shallow, retained, _ in ours}
        if expected != actual:
            differ = sorted(k for k in expected.keys() | actual.keys()
                            if expected.get(k) != actual.get(k))
            rows += [(f"{command}: {k}", expected.get(k), actual.get(k)) for k in differ[:5]]
        sizes = [int(line[3]) for line in ours]
        if sizes != sorted(sizes, reverse=True):
            rows.append((f"{command} order", "largest retained first", sizes[:5]))
        if not oql and expected:
            for grouping in DOMINATOR_GROUPINGS:
                rows += diff_grouped_top(dump, "show_dominator_tree", values, grouping)
    return rows


def diff_immediate_dominators(dump):
    """[(command, MAT, ours)]: `run immediate_dominators` has MAT's rows, largest
    dominated shallow size first, and a row's two sets are what MAT's OQL says."""
    default = None  # the query's own skip pattern
    cases = [("java.lang.String", default), ("byte[]", default), ("byte[]", ""),
             ("java.util.*Map", default), ("java.lang.Integer", r"java\.util\..*"),
             (".*", default), (".*", "")]
    rows = []
    for values, skip in cases:
        # MAT's headless mode takes no empty argument; this matches no class.
        theirs = "" if skip is None else f' -skip "{skip or "no.such.Class"}"'
        command = f"immediate_dominators {values}{theirs}"
        # Rows of classes with one name stay apart, so the rows are a list.
        expected = sorted(
            (java_name(r[0]) if r[0] != "<ROOT>" else r[0], *(int(v) for v in r[1:5]))
            for r in csv_rows(mat_query(dump, command)))
        ours = [line.split(" | ") for line in our_rows(
            dump, ["immediate_dominators", values, *([] if skip is None else ["-skip", skip])])]
        actual = sorted((r[0], *(int(v) for v in r[1:5])) for r in ours)
        if expected != actual:
            only_mat = list((Counter(expected) - Counter(actual)).elements())
            only_ours = list((Counter(actual) - Counter(expected)).elements())
            rows.append((command, only_mat[:5], only_ours[:5]))
        sizes = [int(r[4]) for r in ours]
        if sizes != sorted(sizes, reverse=True):
            rows.append((f"{command} order", "largest dominated shallow first", sizes[:5]))
    rows += diff_keeper_sets(dump)
    return rows


def diff_keeper_sets(dump):
    """The two sets of one row of `immediate_dominators java.lang.String`, with
    nothing skipped: its dominators and what they dominate."""
    asked = ["immediate_dominators", "java.lang.String", "-skip", ""]
    ours = [line.split(" | ")[0] for line in our_rows(dump, asked)]
    # A row whose class no other row shares, so that its name says which it is.
    at = next((i for i, name in enumerate(ours)
               if name != "<ROOT>" and ours.count(name) == 1), None)
    if at is None:
        return []
    name = ours[at]
    # Each string, its immediate dominator and that one's class, as MAT has them.
    table = mat_table(dump, "SELECT s.@objectAddress, dominatorof(s).@objectAddress, "
                            "classof(dominatorof(s)).getName() FROM java.lang.String s "
                            "WHERE dominatorof(s) != null")
    kept = [(int(r[0]), int(r[1])) for r in table if r[1] and java_name(r[2]) == name]
    rows = []
    for which, options, expected in (
        ("dominators", [], {keeper for _, keeper in kept}),
        ("dominated", ["--dominated"], {member for member, _ in kept}),
    ):
        out = dump.parent / "query.txt"
        run([str(BIN), "run", str(dump), *KEEP_OURS, "--row", str(at + 1), *options, *asked], out)
        actual = {int(line.split(" | ")[0], 16) for line in
                  out.read_text().partition("Matched:")[2].splitlines() if " | " in line}
        if expected != actual or not expected:
            rows.append((f"{name} row, {which}", len(expected), len(actual)))
    return rows


def diff_dominator_groups(dump):
    """[(command, MAT, ours)]: `run dominator_tree` grouped by class, class
    loader and package has MAT's top level. MAT's headless mode writes only that
    level. Under a class are, by class, what MAT says its objects dominate;
    under loaders and packages every top dominator is found once, and every
    group counts what is under it."""
    rows = []
    top = {}
    for row in csv_rows(mat_query(dump, "dominator_tree")):
        name, address = re.match(r"([\s\S]+?) @ (0x[0-9a-f]+)", row[0]).groups()
        top[int(address, 16)] = (re.sub(r"\[\d+\]", "[]", name), int(row[1]), int(row[2]))
    by_name = {}
    for address, (name, _, _) in top.items():
        kind = "java.lang.Class" if name.startswith("class ") else name
        by_name.setdefault(kind, []).append(address)

    def ours(grouping, path=()):
        lines = our_rows(dump, ["dominator_tree", "-" + grouping], expand=path)
        return [line.split(" | ") for line in lines]

    def sums(lines):
        return tuple(sum(int(line[i]) for line in lines) for i in (2, 3, 4))

    for grouping in DOMINATOR_GROUPINGS:
        rows += diff_grouped_top(dump, "dominator_tree", [], grouping)

    # Loaders and packages: walk the whole tree of groups while it is small,
    # and else the largest groups.
    for grouping in ("by_class_loader", "by_package"):
        waiting = [((), "", ours(grouping))]
        opened, found, whole = 0, {}, True
        while waiting and opened < GROUPS_OPENED:
            path, above, lines = waiting.pop(0)
            for number, line in enumerate(lines[:GROUPS_OPENED], 1):
                address, name = line[0], line[1]
                if address != "null":
                    at = int(address, 16)
                    found[at] = found.get(at, 0) + 1
                    described = top.get(at, ("",))[0].removeprefix("class ")
                    got = (int(line[3]), int(line[4]))
                    if top.get(at, (None, None, None))[1:] != got or (
                            grouping == "by_package" and java_name(described) != java_name(name)) or (
                            grouping == "by_class_loader" and java_name(name) != above):
                        rows.append((f"{grouping} object under {path}", top.get(at), line))
                    continue
                if len(path) > 12 or opened >= GROUPS_OPENED:
                    whole = False
                    continue
                opened += 1
                below = ours(grouping, path + (number,))
                if sums(below) != tuple(int(v) for v in line[2:5]):
                    rows.append((f"{grouping} sums of {name}", line[2:5], sums(below)))
                sizes = [int(r[4]) for r in below]
                if sizes != sorted(sizes, reverse=True):
                    rows.append((f"{grouping} order under {name}", "largest retained first", sizes[:5]))
                waiting.append((path + (number,), java_name(name), below))
            whole &= len(lines) <= GROUPS_OPENED
        whole &= not waiting
        if whole and (sorted(found) != sorted(top) or set(found.values()) - {1}):
            rows.append((f"{grouping} objects", len(top), (len(found), sum(found.values()))))

    # By class: the levels under the largest classes that MAT can be asked of.
    level = ours("by_class")
    asked = 0
    for number, line in enumerate(level[:40], 1):
        members = by_name.get(line[1]) or by_name.get(java_name(line[1]))
        if not members or len(members) > 2000 or int(line[4]) == int(line[3]):
            continue
        asked += 1
        if asked > 4:
            break
        addresses = ", ".join(hex(a) for a in members)
        select = f"SELECT OBJECTS dominators(s) FROM OBJECTS {addresses} s"
        found = {int(r[0]): (int(r[1]), int(r[2])) for r in csv_rows(mat_query(
            dump, "oql \"SELECT x.@objectAddress, x.@usedHeapSize, x.@retainedHeapSize "
            f"FROM OBJECTS ( {select} ) x\""))}
        below = ours("by_class", (number,))
        want = (len(found), sum(v[0] for v in found.values()), sum(v[1] for v in found.values()))
        if sums(below) != want:
            rows.append((f"by_class under {line[1]}", want, sums(below)))
        theirs = parse_histogram(mat_query(dump, f"histogram {select}"))
        # MAT's histogram counts a class object under java.lang.Class too.
        expected = sorted((java_name(n), v[0], v[1]) for n, v in theirs.items() if v[0])
        actual = {}
        for _, name, objects, shallow, _, _ in below:
            before = actual.get(java_name(name), (0, 0))
            actual[java_name(name)] = (before[0] + int(objects), before[1] + int(shallow))
        if expected != sorted((n, *v) for n, v in actual.items()):
            rows.append((f"by_class classes under {line[1]}", expected[:5], sorted(actual.items())[:5]))
    return rows


def diff_overview(dump):
    """[(fact, MAT, ours)]: `run heap_dump_overview` says what MAT's does, and
    `run biggest_objects` takes the top of the dominator tree, which is compared
    with MAT's above, as far as docs/parity/specs/P2-07-overview.md says."""
    page = mat_reports(dump, ["heap_dump_overview"])[0]
    mat = {row[0]: row[1] for row in csv.reader(io.StringIO(page)) if len(row) > 1}
    ours = dict(zip(
        "used objects classes loaders roots unreachable unreachable_size fate jvm "
        "taken identifier compressed heap".split(),
        our_rows(dump, ["heap_dump_overview"])[0].split(" | ")))
    used = int(ours["used"])
    version = re.search(r'version "([^"]+)"', mat.get("JVM version", ""))
    rows = [(name, mat[name].replace(",", ""), ours[key]) for name, key in (
        ("Number of objects", "objects"), ("Number of classes", "classes"),
        ("Number of class loaders", "loaders"), ("Number of GC roots", "roots"),
        ("Identifier size", "identifier"))]
    # MAT rounds the heap to one decimal of its unit.
    number, unit = mat["Used heap dump"].split()
    scale = 1024 ** ["B", "KB", "MB", "GB"].index(unit)
    # MAT writes "1 MB" for 1.0.
    rows.append(("Used heap dump", f"{float(number):.1f}", f"{used / scale:.1f}"))
    rows.append(("JVM version", version[1] if version else "not available", ours["jvm"]))
    told = mat.get("Compressed object pointers")
    rows.append(("Compressed object pointers",
                 {"true": "yes", "false": "no", None: "not available"}[told], ours["compressed"]))

    tree = [line.split(" | ") for line in our_rows(dump, ["dominator_tree"], limit=10)
            if not line.startswith("Not shown")]
    taken, total = [], 0
    for row in tree:
        if len(taken) >= 3 and (total >= used // 4 or len(taken) >= 10):
            break
        taken.append(row)
        total += int(row[3])
        if int(row[3]) < used // 100:
            break
    wanted = [" | ".join(row) for row in taken]
    if used > total:
        wanted.append(f"null | Remainder | null | {used - total} | {(used - total) * 100 / used:.2f}%")
    rows.append(("biggest objects", "\n".join(wanted), "\n".join(our_rows(dump, ["biggest_objects"]))))
    return [row for row in rows if row[1] != row[2]]


def diff_column_ops(dump):
    """[(options, MAT, ours)]: sorted and filtered results hold MAT's rows in
    MAT's order of the sort column."""
    rows = []
    for query, cases, names in (
            ("histogram", HISTOGRAM_OPS, ["class", "objects", "shallow_size"]),
            ("dominator_tree", TREE_OPS, ["class", "shallow_size", "retained_size", "retained_share"])):
        for filters, sort in cases:
            # MAT keeps only the last of several -filter options.
            options = ["-filter=" + ",".join(f"#{at}={criteria}" for at, criteria in filters)]
            if sort is not None:
                options.append(f"-sort_column=#{sort}")
            mat = csv_rows(mat_query(dump, query, options=options))
            ours = [line.split(" | ") for line in our_rows(
                dump, [query], filters=[f"{names[at]}={c}" for at, c in filters],
                sort=None if sort is None else names[sort])]
            if query == "histogram":
                expected = [(r[0], int(r[1]), int(r[2])) for r in mat]
                actual = [(r[0], int(r[1]), int(r[2])) for r in ours]
                keys = [0, 1, 2]
            else:
                expected = [(int(re.search(r" @ (0x[0-9a-f]+)", r[0])[1], 16), int(r[1]), int(r[2]))
                            for r in mat]
                actual = [(int(r[0], 16), int(r[2]), int(r[3])) for r in ours]
                keys = [None, 1, 2]
            if sorted(expected) != sorted(actual):
                rows.append((f"{query} {options} rows", sorted(set(expected) - set(actual))[:5],
                             sorted(set(actual) - set(expected))[:5]))
            elif sort is not None:
                at = keys[sort]
                key = (lambda r: r[at].lower()) if at == 0 else (lambda r: r[at])
                if [key(r) for r in expected] != [key(r) for r in actual]:
                    rows.append((f"{query} {options} order", expected[:5], actual[:5]))
    return rows


def mat_retained_sets(dump, arguments):
    """[{class: (objects, shallow)}]: MAT's retained set of each argument."""
    return mat_tables(dump, ["show_retained_set " + argument for argument in arguments])


def diff_custom_retained_sets(dump, top_level):
    """[(command, MAT, ours)]: `show_retained_set -f` and
    `customized_retained_set -x` have MAT's classes, objects and sizes."""
    addresses = " ".join(hex(a) for a, _ in top_level[:3])
    first = hex(top_level[0][0]) if top_level else "0x0"
    maps = "java.util.AbstractMap -include_subclasses"
    # (query, set, argument, its values)
    cases = [
        ("show_retained_set", addresses, "-f", "elementData table"),
        ("show_retained_set", addresses, "-f", "<class>"),
        ("show_retained_set", maps, "-f", "table"),
        ("show_retained_set", "java.lang.Thread -include_subclasses", "-f", "name"),
        ("show_retained_set", "DumpSet$Node", "-f", "next"),
        ("customized_retained_set", addresses, "-x", "java.util.ArrayList:elementData"),
        ("customized_retained_set", addresses, "-x", "java.lang.Object[]"),
        ("customized_retained_set", addresses, "-x", f"{first}"),
        ("customized_retained_set", maps, "-x", "java.util.HashMap$Node:key,value"),
        ("customized_retained_set", maps, "-x",
         "java.lang.ref.Reference:referent java.lang.Thread"),
        ("customized_retained_set", "java.lang.String", "-x", "java.lang.String:value"),
        ("customized_retained_set", "java.lang.ClassLoader -include_subclasses",
         "-x", "java.lang.Class"),
    ]
    asked, ours = [], []
    for query, wanted, argument, values in cases:
        command = [query, *wanted.split(), argument, values]
        try:
            lines = our_rows(dump, command)
        except ToolError as error:
            # A dump without the class: we say so, MAT ignores the exclusion.
            if "no class matches" in str(error):
                continue
            raise
        table = {}
        for line in lines:
            name, objects, shallow = line.split(" | ")
            before = table.get(java_name(name), (0, 0))
            table[java_name(name)] = (before[0] + int(objects), before[1] + int(shallow))
        asked.append(" ".join(command))
        ours.append(table)
    rows = []
    for command, actual, expected in zip(asked, ours, mat_tables(dump, asked)):
        if expected != actual:
            rows.append((command,
                         sorted(set(expected.items()) - set(actual.items()))[:5],
                         sorted(set(actual.items()) - set(expected.items()))[:5]))
    return rows


def parse_objects(text):
    """{address: (class, shallow, retained)} of the objects MAT lists."""
    objects = {}
    # A label holds the object's text, which can hold line breaks, so a
    # record is taken to end at its two sizes.
    for name, address, shallow, retained in re.findall(
            r'^"?([^\n@]+?) @ (0x[0-9a-f]+)[\s\S]*?,(\d+),(\d+),$', text, re.M):
        # MAT labels an array with its length.
        name = re.sub(r"\[\d+\]", "[]", name)
        objects[int(address, 16)] = (name, int(shallow), int(retained))
    return objects


def count_once(table, name, objects):
    """MAT's class table of a set given by the addresses of `objects` and by the
    class `name`: MAT counts the objects of that class among them twice, and a
    set holds them once (P1-06)."""
    again = [shallow for cls, shallow, _ in objects.values() if cls == name]
    if not again:
        return table
    count, shallow = table[name]
    return {**table, name: (count - len(again), shallow - sum(again))}


def diff_object_sets(dump, top_level):
    """[(command, MAT, ours)]: `histogram` and `list_objects` of the same set of
    objects, given by class names, addresses, an OQL select and the set flags."""
    addresses = " ".join(hex(a) for a, _ in top_level[:3])
    threads = '"select * from java.lang.Thread;"'
    strings_too = f"histogram {addresses} java.lang.String"
    commands = [
        "histogram",
        "histogram java.util.AbstractMap",
        "histogram java.util.AbstractMap -include_subclasses",
        "histogram java.util.*Map",
        "histogram java.lang.Object[]",
        strings_too,
        f"histogram {threads}",
        "histogram java.lang.Thread -include_subclasses -include_class_instance",
        "histogram no.such.Class",
        f"list_objects {addresses}",
        f"list_objects {threads}",
        "list_objects java.lang.Thread -include_subclasses -include_class_instance",
        "list_objects java.lang.ClassLoader -include_class_instance -include_subclasses",
        "list_objects java.lang.ClassLoader -include_subclasses -include_loaded_instances",
        "list_objects no.such.Class",
        f"show_retained_set {addresses}",
        f"show_retained_set {threads}",
        "show_retained_set java.util.AbstractMap -include_subclasses",
        "show_retained_set java.lang.String",
        "show_retained_set java.lang.ClassLoader -include_subclasses -include_loaded_instances",
        "histogram java.lang.Thread -include_subclasses -retained",
        f"list_objects {addresses} -retained",
    ]
    # Each row of a result stands for its objects: MAT lists the same ones for
    # the class that the row names.
    picked = []
    for command, wanted in (("histogram java.lang.Thread -include_subclasses", None),
                            ("histogram", "java.lang.Thread")):
        names = [line.split(" | ")[0] for line in our_rows(dump, shlex.split(command))]
        picked += [(command, row, f"list_objects {name}")
                   for row, name in enumerate(names, 1)
                   if (name == wanted if wanted else row <= 3)]
    rows = []
    for command, row, same in [(c, None, c) for c in commands] + picked:
        # MAT takes the OQL bare; our language wants the class name quoted.
        arguments = shlex.split(command.replace(threads, shlex.quote(
            'SELECT * FROM "java.lang.Thread";')))
        ours = [line.split(" | ") for line in our_rows(dump, arguments, row)]
        if row:
            rows += selection_faults(dump, f"{command} (row {row})", ours)
        # MAT counts an object twice if two values give it; its list, read by
        # address, holds the set once.
        text = mat_query(dump, same.replace(threads, threads[1:-1]))
        if not same.startswith("list_objects"):
            expected, actual = parse_histogram(text), {}
            if same == strings_too:
                expected = count_once(expected, "java.lang.String", parse_objects(
                    mat_query(dump, f"list_objects {addresses}")))
            for name, objects, shallow in ours:
                name = java_name(name)
                before = actual.get(name, (0, 0))
                actual[name] = (before[0] + int(objects), before[1] + int(shallow))
        else:
            expected = parse_objects(text)
            if len(expected) == 0 and csv_rows(text):
                raise ToolError(f"no object read from MAT's answer to {same!r}")
            actual = {int(a, 16): (name, int(shallow), int(retained))
                      for a, name, shallow, retained in ours}
        if expected != actual:
            differ = sorted((k for k in expected.keys() | actual.keys()
                             if expected.get(k) != actual.get(k)), key=str)
            rows += [(f"{command} (row {row}): {k}", expected.get(k), actual.get(k)) for k in differ[:5]]
    # The row of one object, in a list and in the tree.
    for command in (f"list_objects {addresses}", "dominator_tree"):
        for row in (1, 2):
            ours = [line.split(" | ") for line in our_rows(dump, shlex.split(command), row)]
            rows += selection_faults(dump, f"{command} (row {row})", ours)
    return rows


def diff_class_references(dump):
    """[(command, MAT, ours)]: `class_references` groups a set by class, and a
    row opens to the classes of what all its objects reference, or of all that
    reference them, each object once: MAT's DISTINCT OBJECTS of the same."""
    rows = []

    def compare(command, arguments, select, expand=()):
        table = {}
        sizes = []
        for line in our_rows(dump, command, expand=expand):
            name, objects, shallow, _seen = line.split(" | ")
            name = java_name(name)
            before = table.get(name, (0, 0))
            table[name] = (before[0] + int(objects), before[1] + int(shallow))
            sizes.append(int(shallow))
        expected = parse_histogram(mat_query(dump, f"histogram {select}"))
        label = f"{' '.join(arguments)} {list(expand)}"
        if sizes != sorted(sizes, reverse=True):
            rows.append((f"{label}: order", "largest first", sizes[:5]))
        for name in sorted(expected.keys() | table.keys()):
            if expected.get(name) != table.get(name):
                rows.append((f"{label}: {name}", expected.get(name), table.get(name)))

    for name, subclasses in (("java.lang.String", False), ("java.lang.Class", False),
                             ("java.lang.Object[]", False), ("java.lang.Thread", True),
                             ("java.lang.ClassLoader", True)):
        values = [name, "-include_subclasses"] if subclasses else [name]
        top = ["class_references", *values]
        instances = "INSTANCEOF " if subclasses else ""
        compare(top, top, f"SELECT * FROM {instances}{name};")
        names = [line.split(" | ")[0] for line in our_rows(dump, top)]
        for way, flag in (("outbounds", []), ("inbounds", ["-inbound"])):
            command = top + flag
            # MAT's FROM takes every class of a name, so our row is the only
            # one of its name; and its OQL reads no name but an ASCII one.
            named = [(row, of) for row, of in enumerate(names, 1)
                     if names.count(of) == 1 and re.fullmatch(r"[\w.$\[\];/]+", of, re.A)]
            for row, of in named[:3]:
                compare(command, command,
                        f"SELECT DISTINCT OBJECTS {way}(s) FROM {java_name(of)} s", (row,))
            # A level further down, where the row's objects can be named to MAT.
            below = our_rows(dump, command, expand=(1,))
            for row, line in enumerate(below, 1):
                if int(line.split(" | ")[1]) <= 100:
                    addresses = ",".join(
                        member.split(" | ")[0]
                        for member in our_rows(dump, command, row, expand=(1,)))
                    compare(command, command,
                            f"SELECT DISTINCT OBJECTS {way}(s) FROM OBJECTS {addresses} s", (1, row))
                    break
    return rows


GROUPINGS = {"by_superclass": "BY_SUPERCLASS", "by_class_loader": "BY_CLASSLOADER",
             "by_package": "BY_PACKAGE"}
GROUPED_SETS = ["", "java.util.HashMap.*", "java.util.AbstractMap -include_subclasses",
                "no.such.Class"]
GROUPS_OPENED = 8


def mat_classes(dump):
    """[{name, loader, address, objects, shallow, super}]: each class MAT knows.
    MAT's query language gives no size for a class, so it is taken from the
    histogram, shared by the objects of classes with the same name."""
    sizes, named = {}, {}
    for name, objects, shallow, *_ in csv_rows(mat_query(dump, "histogram")):
        before = sizes.get(name, (0, 0))
        sizes[name] = (before[0] + int(objects), before[1] + int(shallow))
    query = ("SELECT c.@objectAddress, c.getName(), c.getClassLoaderAddress(), "
             "c.getNumberOfObjects(), c.getSuperClass() FROM java.lang.Class c "
             "WHERE (c implements org.eclipse.mat.snapshot.model.IClass)")
    classes = []
    for address, name, loader, objects, above, *_ in csv_rows(mat_query(dump, f'oql "{query}"')):
        above = re.search(r"\[id=(0x[0-9a-f]+)", above)
        classes.append({"name": name, "loader": int(loader), "address": int(address),
                        "objects": int(objects), "super": int(above[1], 16) if above else None})
        named[name] = named.get(name, 0) + int(objects)
    for c in classes:
        objects, shallow = sizes.get(c["name"], (0, 0))
        c["shallow"] = shallow * c["objects"] // max(named[c["name"]], 1) if objects else 0
    return classes


def mat_group_tree(classes, grouping, loader_names):
    """[(name, objects, shallow, rows under it)] as `grouping` arranges `classes`."""
    def node(name, own, under):
        return (name, sum(c["objects"] for c in own) + sum(n[1] for n in under),
                sum(c["shallow"] for c in own) + sum(n[2] for n in under), under)

    def leaf(c):
        return node(java_name(c["name"]), [c], [])

    if grouping == "by_class_loader":
        by_loader = {}
        for c in classes:
            by_loader.setdefault(c["loader"], []).append(leaf(c))
        return [node(loader_names.get(a, hex(a)), [], under) for a, under in by_loader.items()]
    if grouping == "by_package":
        def packages(names, depth):
            rows, under = [], {}
            for c in names:
                parts = java_name(c["name"]).split(".")
                if len(parts) > depth + 1:
                    under.setdefault(".".join(parts[:depth + 1]), []).append(c)
                else:
                    rows.append(leaf(c))
            return rows + [node(name, [], packages(inside, depth + 1))
                           for name, inside in under.items()]
        return packages(classes, 0)
    known = {c["address"] for c in classes}
    below = {}
    for c in classes:
        below.setdefault(c["super"] if c["super"] in known else None, []).append(c)

    def inherited(c):
        return node(java_name(c["name"]), [c], [inherited(s) for s in below.get(c["address"], [])])
    return [inherited(c) for c in below.get(None, [])]


def diff_grouped(dump):
    """[(command, MAT, ours)]: a grouped histogram has MAT's top level, for the
    whole heap and for sets, sorted and filtered too. MAT's headless mode writes
    only that level, so the rows under the largest groups are compared with the
    tree made from the classes MAT knows."""
    rows = []
    mat_loaders, loader_names = {}, {0: "<bootstrap>"}
    for name, *_ in csv_rows(mat_query(dump, "histogram -groupBy BY_CLASSLOADER")):
        if " @ " in name:
            label, address = name.split(" @ ")
            loader_names[int(address, 16)] = mat_loaders[name] = f"{label} @ 0x{int(address, 16):08X}"
        else:
            mat_loaders[name] = "<bootstrap>"

    def table(lines):
        return sorted((java_name(n), int(o), int(s)) for n, o, s, *_ in lines)

    for flag, mat_flag in GROUPINGS.items():
        for wanted in GROUPED_SETS:
            command = f"histogram {wanted} -groupBy {mat_flag}"
            expected = table((mat_loaders.get(r[0], r[0]), *r[1:])
                             for r in csv_rows(mat_query(dump, command)))
            actual = table(line.split(" | ") for line in
                           our_rows(dump, ["histogram", *wanted.split(), "-" + flag]))
            if expected != actual:
                rows.append((command, sorted(set(expected) - set(actual))[:5],
                             sorted(set(actual) - set(expected))[:5]))
        mat = csv_rows(mat_query(dump, f"histogram -groupBy {mat_flag}",
                                 options=["-filter=#1=>100", "-sort_column=#1"]))
        ours = [line.split(" | ") for line in our_rows(
            dump, ["histogram", "-" + flag], filters=["objects=>100"], sort="objects")]
        if [(int(r[1]), int(r[2])) for r in mat] != [(int(r[1]), int(r[2])) for r in ours]:
            rows.append((f"{flag} filtered and sorted", mat[:5], ours[:5]))

    classes = mat_classes(dump)
    for flag in GROUPINGS:
        arguments = ["histogram", "-" + flag]
        # Breadth first, the largest groups first, so that every level is seen.
        waiting = [((), mat_group_tree(classes, flag, loader_names))]
        opened = 0
        while waiting and opened <= GROUPS_OPENED:
            path, expected = waiting.pop(0)
            lines = [line.split(" | ") for line in our_rows(dump, arguments, expand=path)]
            actual = [(java_name(n), int(o), int(s)) for n, o, s in lines]
            wanted = sorted(node[:3] for node in expected)
            if sorted(actual) != wanted:
                rows.append((f"{flag} rows under {path}",
                             sorted(set(wanted) - set(actual))[:5],
                             sorted(set(actual) - set(wanted))[:5]))
                continue
            sizes = [a[2] for a in actual]
            if sizes != sorted(sizes, reverse=True):
                rows.append((f"{flag} order under {path}", "largest first", sizes[:5]))
            opened += 1
            under = [(number, node) for number, row in enumerate(actual, 1)
                     for node in expected if node[:3] == row and node[3]]
            waiting += [(path + (number,), node[3]) for number, node in under[:3]]
        # A group stands for the objects it counts.
        first = our_rows(dump, arguments, row=1)
        selection = LAST.selection
        counted = int(our_rows(dump, arguments)[0].split(" | ")[1])
        if selection["objects"] != counted or len(first) != counted:
            rows.append((f"{flag} row 1 objects", counted, (selection, len(first))))
    return rows


def selection_faults(dump, label, ours):
    """What is wrong with the selection of the row just opened into `ours`: its
    count, and its OQL text, which must give the same objects. No text is right
    only when the class's name also stands for other objects."""
    selection = LAST.selection
    if selection["objects"] != len(ours):
        return [(f"{label}: selection count", len(ours), selection["objects"])]
    if selection["oql"]:
        again = [line.split(" | ")
                 for line in our_rows(dump, ["list_objects", selection["oql"]])]
        if again != ours:
            return [(f"{label}: {selection['oql']}", len(ours), len(again))]
    elif ours:
        named = our_rows(dump, ["list_objects", ours[0][1]])
        if len(named) == len(ours):
            return [(f"{label}: no OQL text", "one", None)]
    return []


def diff_min_retained(dump):
    """[(command, MAT, ours)]: the size at least retained by the objects of each
    class of a histogram, MAT's approximate retained size."""
    commands = [
        "histogram",
        "histogram java.util.AbstractMap -include_subclasses",
        "histogram java.lang.Thread -include_subclasses",
    ]
    pages = mat_reports(
        dump, commands, '<param key="derived_data_column" value="_default_=APPROXIMATE"/>')
    rows = []
    for command, page in zip(commands, pages):
        expected, actual = {}, {}
        for row in csv_rows(page):
            size = int(row[3] or 0)  # empty for a class with no instances
            expected[row[0]] = expected.get(row[0], 0) + size
        if command == "histogram":
            # MAT counts the class object of java.lang.Class twice in that row:
            # as the row's class and as one of its instances. We count it once.
            twice = [line.split(" | ") for line in our_rows(
                dump, ["list_objects", "java.lang.Class", "-include_class_instance"])]
            expected["java.lang.Class"] -= next(
                int(retained) for _, name, _, retained in twice if name == "class java.lang.Class")
        for line in our_rows(dump, shlex.split(command) + ["-min_retained_size"]):
            name, _, _, size = line.split(" | ")
            actual[java_name(name)] = actual.get(java_name(name), 0) + int(size)
        differ = sorted(k for k in expected.keys() | actual.keys()
                        if expected.get(k) != actual.get(k))
        rows += [(f"{command}: {k}", expected.get(k), actual.get(k)) for k in differ[:5]]
    return rows


def diff_references(dump, report, classes):
    """[(object, MAT, ours)] for what `inspect` lists as pointing from and to some
    objects and their classes, and for OQL's inbounds and outbounds of one."""
    asked = [d["object_id"] for d in report["graph"]["dominators"][:3]]
    asked += [e["object_id"] for e in report["referrer_report"]["entries"][:2]]
    for name in ("java.lang.Object[]", "java.lang.Thread"):
        if classes.get(name, (0, 0))[0]:
            asked += [row[0] for row in mat_table(
                dump, f"SELECT s.@objectAddress FROM {name} s")[:2]]
    asked = {int(a, 0) for a in asked}
    # The class object of each: its inbounds hold every instance.
    asked |= {int(row[0]) for address in sorted(asked) for row in mat_table(
        dump, f"SELECT classof(s).@objectAddress FROM OBJECTS {address:#x} s")}
    asked = sorted(asked)
    commands = [f'oql "SELECT x.@objectAddress FROM OBJECTS '
                f'( SELECT OBJECTS {way}(s) FROM OBJECTS {address:#x} s ) x"'
                for address in asked for way in ("outbounds", "inbounds")]
    commands += [f'oql "SELECT outbounds(s).@length, inbounds(s).@length FROM OBJECTS {address:#x} s"'
                 for address in asked]
    pages = [mat_query(dump, command) for command in commands]
    rows = []
    out = dump.parent / "inspect.json"
    for at, address in enumerate(asked):
        found, cut = [], []
        for flags, into in ((["--all-references"], found), ([], cut)):
            run([str(BIN), "inspect", str(dump), "--object-id", hex(address), "--format",
                 "json", *flags, *KEEP_OURS], out)
            text = out.read_text()
            into.append(json.loads(text[text.index("{"):]))
        found, cut = found[0], cut[0]
        # Without the flag: the first 100 of each list, and the length of all of it.
        for key in ("references_out", "referrers_in", "dominator_children"):
            if (cut[key], cut[f"{key}_total"]) != (found[key][:100], len(found[key])):
                rows.append((f"{address:#x} first {key}", len(found[key]),
                             (len(cut[key]), cut[f"{key}_total"])))
        lengths = [int(v) for v in csv_rows(pages[2 * len(asked) + at])[0][:2]]
        for way, key, page, length in (("outbounds", "references_out", pages[2 * at], lengths[0]),
                                       ("inbounds", "referrers_in", pages[2 * at + 1], lengths[1])):
            mat = sorted(int(row[0]) for row in csv_rows(page))
            ours = sorted(int(ref["object_id"], 16) for ref in found[key])
            if mat != ours or length != len(ours):
                rows.append((f"{address:#x} {way}", (len(mat), length), len(ours)))
    # OQL lists the same ones; the object with the most inbounds is enough.
    address = int(report["referrer_report"]["entries"][0]["object_id"], 16)
    for at, way in enumerate(("outbounds", "inbounds")):
        run([str(BIN), "query", str(dump), f"SELECT @objectAddress FROM {way}({address})",
             *KEEP_OURS], out)
        ours = sorted(int(a, 16) for a in re.findall(r"^(0x[0-9A-F]+)\s*$", out.read_text(), re.M))
        mat = sorted(int(row[0]) for row in mat_table(
            dump, f"SELECT x.@objectAddress FROM OBJECTS ( SELECT OBJECTS {way}(s) "
                  f"FROM OBJECTS {address:#x} s ) x"))
        if mat != ours:
            rows.append((f"oql {way}({address:#x})", len(mat), len(ours)))
    return rows


def diff_referrers(dump, report):
    """[(object, MAT, ours)]: the most referenced objects, how many objects
    reference each and the classes that do so most, as MAT's inbounds give them."""
    text = mat_query(
        dump, 'oql "SELECT s.@objectAddress, inbounds(s).@length FROM INSTANCEOF java.lang.Object s"')
    mat = {int(row[0]): int(row[1]) for row in csv_rows(text)}
    ranking = report["referrer_report"]
    entries = ranking["entries"]
    rows = []
    if ranking["total_objects_considered"] != len(mat):
        rows.append(("objects", len(mat), ranking["total_objects_considered"]))
    # Objects with equal counts may take each other's place, so compare counts.
    expected = sorted(mat.values(), reverse=True)[:TOP]
    seen = [entry["referrer_count"] for entry in entries]
    if expected != seen:
        rows.append(("largest counts", expected, seen))
    addresses = [int(entry["object_id"], 16) for entry in entries]
    tables = mat_tables(dump, [f"histogram SELECT OBJECTS inbounds(s) FROM OBJECTS {a:#x} s"
                               for a in addresses])
    for address, entry, table in zip(addresses, entries, tables):
        classes = sorted(((name, count) for name, (count, _) in table.items()),
                         key=lambda item: (-item[1], item[0]))[:5]
        ours = [(name, count) for name, count in entry["top_referrer_classes"]]
        if (mat.get(address), classes) != (entry["referrer_count"], ours):
            rows.append((hex(address), (mat.get(address), classes),
                         (entry["referrer_count"], ours)))
    return rows


def mat_class_sets(dump, classes):
    """{class name: bytes} of MAT's retained set of all instances of each class.
    One report asks for all of them, so MAT runs once."""
    names = sorted(classes)
    # The class name is a regular expression to MAT, which escapes `$` and `[` but
    # not the `+` of a lambda class.
    sizes = {}
    for name, table in zip(names, mat_retained_sets(dump, [n.replace("+", ".") for n in names])):
        # A set holds at least the instances it starts from.
        if table.get(name, (0, 0))[0] < classes[name][0]:
            raise ToolError(f"MAT's retained set of {name} does not hold its instances")
        sizes[name] = sum(shallow for _, shallow in table.values())
    return sizes


def java_version(java):
    """The major version of a `java` program, 0 if there is none."""
    try:
        text = subprocess.run([str(java), "-version"], capture_output=True, text=True).stderr
    except OSError:
        return 0
    version = re.search(r'version "(\d+)', text)
    return int(version[1]) if version else 0


@functools.cache
def mat_env():
    """The environment to start MAT in: its launcher takes the first java on PATH, so
    an installed one that is new enough goes first when that one is too old."""
    if java_version("java") >= MAT_JAVA:
        return None
    for java in sorted(JVMS.glob("*/bin/java")):
        if java_version(java) >= MAT_JAVA:
            return {**os.environ, "PATH": f"{java.parent}{os.pathsep}{os.environ.get('PATH', '')}"}
    return None  # MAT then says itself which version it needs.


def without_names(text):
    """The output of `run` without its object_name column, which is the last and
    whose cells hold no line break. `diff_object_names` compares the names."""
    head, columns, rest = ("\n" + text).partition("\nColumns: ")
    names, _, rest = rest.partition("\n")
    names = names.split(", ")
    if not columns or names[-1] != "object_name":
        return text
    matched, _, rest = rest.partition("\n")
    kept, row = [], []
    for line in rest.split("\n"):
        if not row and (line.startswith(("Not shown:", "Total:")) or not line):
            kept.append(line)
            continue
        row.append(line)
        record = "\n".join(row)
        if record.count(" | ") >= len(names) - 1:
            kept.append(" | ".join(record.split(" | ", len(names) - 1)[:-1]))
            row = []
    return "\n".join([head, "Columns: " + ", ".join(names[:-1]), matched, *kept, *row])[1:]


def run(command, log, env=None, keep_names=False):
    with open(log, "w") as out:
        status = subprocess.run(command, stdout=out, stderr=subprocess.STDOUT, env=env).returncode
    # On stderr with a file of several heaps; the checks read what comes on stdout.
    text = Path(log).read_text(errors="surrogateescape")
    if "note: the file holds " in text:
        Path(log).write_text(re.sub(r"(?m)^note: the file holds .*\n", "", text),
                             errors="surrogateescape")
    if command[1:2] == ["run"] and not keep_names:
        text = Path(log).read_text(errors="surrogateescape")
        Path(log).write_text(without_names(text), errors="surrogateescape")
    if status:
        raise ToolError(f"{command[0]} exited {status}:\n{Path(log).read_text()[-2000:]}")


def mat_query(dump, command, limit=NO_LIMIT, options=()):
    """Run one MAT query and return its CSV. `options` are MAT's `-filter=` and
    `-sort_column=`."""
    page, log = ask_mat(dump, command, ["-format=csv", f"-limit={limit}", *options],
                        "*_Query/**/*.csv")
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


def name_records(path):
    """The bytes of every name record of a dump."""
    with (gzip.open if path.name.endswith(".gz") else open)(path, "rb") as file:
        while file.read(1) not in (b"\0", b""):
            pass
        id_size = struct.unpack(">I8x", file.read(12))[0]
        while len(header := file.read(9)) == 9:
            tag, _, length = struct.unpack(">BII", header)
            if tag == 1:
                yield file.read(length)[id_size:]
            else:
                file.seek(length, 1)


@functools.cache
def split_names(path):
    """{name as MAT shows it: real name} of a dump. The JVM writes a letter outside
    the basic plane as two surrogates of three bytes, and NUL as C0 80. MAT reads
    them as plain UTF-8, so it shows two U+FFFD for each."""
    names = {}
    for data in name_records(path):
        shown = SPLIT_LETTER.sub("\ufffd\ufffd".encode(), data)
        if shown != data:
            real = SPLIT_LETTER.sub(split_letter, data)
            names.setdefault(java_name(shown.decode(errors="replace")), set()).add(
                java_name(real.decode(errors="replace")))
    # Two real names that MAT shows alike stay as MAT has them, and are reported.
    return {shown: real.pop() for shown, real in names.items() if len(real) == 1}


SPLIT_LETTER = re.compile(rb"\xed[\xa0-\xaf][\x80-\xbf]\xed[\xb0-\xbf][\x80-\xbf]|\xc0\x80")


def split_letter(match):
    if len(match[0]) == 2:
        return b"\0"
    pair = match[0].decode("utf-8", "surrogatepass")
    return pair.encode("utf-16-le", "surrogatepass").decode("utf-16-le").encode()


def real_names(home, text):
    """MAT's answer with the real name wherever it shows two U+FFFD for a letter."""
    if not text or "\ufffd\ufffd" not in text:
        return text
    names = split_names(Path(mat_dump(home)))
    if not names:
        return text
    longest_first = sorted(names, key=len, reverse=True)
    return re.sub("|".join(map(re.escape, longest_first)), lambda m: names[m[0]], text)


def shown_names(home, text):
    """The other way, for a question to MAT."""
    if all(c <= "\uffff" for c in text):
        return text
    for shown, real in split_names(Path(mat_dump(home))).items():
        text = text.replace(real, shown)
    return text


def ask_mat(dump, command, options, pattern):
    command = shown_names(dump.parent / "mat", command)
    page, log = ask_mat_as_is(dump, command, options, pattern)
    return real_names(dump.parent / "mat", page), log


def ask_mat_as_is(dump, command, options, pattern):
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


def ask_mat_report(dump, report, count):
    report = shown_names(dump.parent / "mat", report)
    pages = ask_mat_report_as_is(dump, report, count)
    return {number: real_names(dump.parent / "mat", page) for number, page in pages.items()}


def ask_mat_report_as_is(dump, report, count):
    """{query number: CSV} of a report with `count` queries named c<number>_."""
    home = dump.parent / "mat"
    answer = home / "answers" / f"{digest(report)}.json"
    if answer.exists():
        return {int(number): text for number, text in json.loads(answer.read_text()).items()}
    xml = home.resolve() / "sets.xml"
    xml.write_text(report)
    several = (home / "several-snapshots").exists()
    for old in home.glob("*_sets*"):
        shutil.rmtree(old) if old.is_dir() else old.unlink()
    run([str(MAT), mat_dump(home.resolve()), *KEEP_MAT, "-data",
         str(home.resolve() / "workspace"), "-unzip",
         *([f"-snapshot_identifier={FIRST_SNAPSHOT}"] if several else []),
         str(xml)], home / "mat.log", mat_env())
    pages = {int(re.match(r"c(\d+)_", p.name)[1]): p.read_text()
             for p in home.glob("*_sets/pages/c*.csv")}
    if len(pages) != count:
        raise ToolError(f"MAT answered {len(pages)} of {count} report queries:\n"
                        + (home / "mat.log").read_text()[-2000:])
    answer.parent.mkdir(exist_ok=True)
    partial = answer.with_suffix(".partial")
    partial.write_text(json.dumps(pages))
    partial.replace(answer)
    return pages


def run_mat(home, command, options, pattern, several_snapshots):
    home = home.resolve()
    for old in home.glob("*_Query*"):
        shutil.rmtree(old) if old.is_dir() else old.unlink()
    run([str(MAT), mat_dump(home), *KEEP_MAT, "-data", str(home / "workspace"),
         f"-command={command}", *options, "-unzip",
         *([f"-snapshot_identifier={FIRST_SNAPSHOT}"] if several_snapshots else []),
         "org.eclipse.mat.api:query"], home / "mat.log", mat_env())
    pages = [p for p in home.glob(pattern) if p.is_file()]
    log = (home / "mat.log").read_text()
    return pages[0].read_text() if len(pages) == 1 else None, log


def dump_name(source):
    """The name a copy of the dump takes: MAT reads gzip by the `.gz` ending."""
    return "dump.hprof.gz" if source.name.endswith(".gz") else "dump.hprof"


def mat_dump(home):
    """The dump in a MAT home, under either name."""
    packed = home / "dump.hprof.gz"
    return str(packed if packed.exists() else home / "dump.hprof")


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
        shutil.copyfile(source, home / dump_name(source))
    return home, lock


def compare(source, work, fresh_mat, show):
    dump = work / dump_name(source)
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
         "--collections", "--min-capacity", "0",
         "--by-referrer", "--classloaders",
         *KEEP_OURS, "--output-file", str(out)], work / "mnemosyne.log")
    report, no_graph = without_graph(json.loads(out.read_text()))

    mat = parse_histogram(mat_query(dump, "histogram"))
    (work / "mat/indexed").touch()
    ours = our_histogram(report)

    top_level = parse_dominators(mat_query(dump, "dominator_tree"))

    show(f"== {source}: {len(mat)} classes in MAT, {len(ours)} in Mnemosyne")
    # None means that nothing was compared, which is not the same as equal.
    class_sets = retained = None
    if not no_graph:
        # A class's retained size is the retained set of all its instances.
        class_sets = mat_class_sets(dump, mat)
        retained = [(name, size, ours[name][2] if name in ours else None)
                    for name, size in class_sets.items()
                    if name not in ours or ours[name][2] != size]
        largest = sorted(mat, key=lambda n: -mat[n][1])[:TOP]
        claimed = sorted(ours, key=lambda n: -ours[n][2])[:TOP]
        sample = sorted(set(largest) | (set(claimed) & set(mat)))
    sections = [
        ("totals (MAT, Mnemosyne)", diff_totals(mat, report)),
        ("reachable objects per class", diff_reachable(mat, report)),
        ("histogram (objects, shallow)", diff_histogram(mat, report)),
        ("class retained size", retained),
        ("thread retained total",
         None if no_graph or "java.lang.Thread" not in mat else diff_threads(dump, report)),
        ("collections", None if no_graph else diff_collections(dump, report, mat)),
        ("analyze text", None if no_graph else diff_text(source, dump, report)),
        ("totals of cut lists", None if no_graph else diff_cut_lists(dump, mat, report, len(top_level))),
        ("listed dominators", None if no_graph else diff_dominators(top_level, report)),
        ("objects immediately dominated", None if no_graph else diff_dominated(dump, report)),
        ("object retained size", None if no_graph else diff_retained(dump)),
        ("leak records", None if no_graph else diff_leak_records(dump, report.get("leaks", []))),
        ("class loaders", None if no_graph else diff_loaders(dump, report)),
        ("most referenced objects", None if no_graph else diff_referrers(dump, report)),
        ("inbounds and outbounds", None if no_graph else diff_references(dump, report, mat)),
        ("dominator_tree query", None if no_graph else diff_dominator_tree(dump)),
        ("grouped dominator tree", None if no_graph else diff_dominator_groups(dump)),
        ("show dominator tree", None if no_graph else diff_shown_dominators(dump, top_level)),
        ("immediate dominators", None if no_graph else diff_immediate_dominators(dump)),
        ("object sets", None if no_graph else diff_object_sets(dump, top_level)),
        ("preset menu entries", None if no_graph else diff_presets(dump, top_level)),
        ("custom retained sets",
         None if no_graph else diff_custom_retained_sets(dump, top_level)),
        ("class references", None if no_graph else diff_class_references(dump)),
        ("grouped histograms", None if no_graph else diff_grouped(dump)),
        ("minimum retained sizes", None if no_graph else diff_min_retained(dump)),
        ("column operations", None if no_graph else diff_column_ops(dump)),
        ("find_leaks query", None if no_graph else leaks.diff_find_leaks(sys.modules[__name__], dump)),
        ("big drops query", None if no_graph else leaks.diff_big_drops(sys.modules[__name__], dump)),
        ("reference_leak query", None if no_graph else leaks.diff_reference_leak(sys.modules[__name__], dump)),
        ("top consumers query", None if no_graph else consumers.diff_top_consumers(sys.modules[__name__], dump)),
        ("component report query", None if no_graph else components.diff_component_report(sys.modules[__name__], dump, mat)),
        ("top components query", None if no_graph else components.diff_component_report_top(sys.modules[__name__], dump)),
        ("unreachable objects query", None if no_graph else basics.diff_unreachable_objects(sys.modules[__name__], dump)),
        ("system properties query", None if no_graph else basics.diff_system_properties(sys.modules[__name__], dump)),
        ("thread overview query", None if no_graph else threads.diff_thread_overview(sys.modules[__name__], dump)),
        ("thread frames and locals", None if no_graph else threads.diff_thread_frames(sys.modules[__name__], dump)),
        ("thread details and stacks", None if no_graph else threads.diff_thread_details(sys.modules[__name__], dump)),
        ("class loader explorer", None if no_graph else loaders.diff_class_loader_explorer(sys.modules[__name__], dump)),
        ("duplicate classes query", None if no_graph else loaders.diff_duplicate_classes(sys.modules[__name__], dump)),
        ("collections grouped by size", None if no_graph else collection_queries.diff_grouped_by_size(sys.modules[__name__], dump)),
        ("collection fill ratio", None if no_graph else collection_queries.diff_fill_ratio(sys.modules[__name__], dump)),
        ("arrays grouped by size", None if no_graph else collection_queries.diff_arrays_by_size(sys.modules[__name__], dump)),
        ("constant primitive arrays", None if no_graph else constant_arrays.diff(sys.modules[__name__], dump)),
        ("waste in char arrays", None if no_graph else char_waste.diff(sys.modules[__name__], dump)),
        ("reference statistics", None if no_graph else reference_statistics.diff(sys.modules[__name__], dump)),
        ("finalizer overview", None if no_graph else finalizers.diff(sys.modules[__name__], dump)),
        ("sample objects", None if no_graph else selection.diff_sample_objects(sys.modules[__name__], dump)),
        ("select objects by field", None if no_graph else selection.diff_select_by_field(sys.modules[__name__], dump)),
        ("find strings", None if no_graph else string_queries.diff_find_strings(sys.modules[__name__], dump)),
        ("group by value", None if no_graph else string_queries.diff_group_by_value(sys.modules[__name__], dump)),
        ("map collision ratio", None if no_graph else collection_queries.diff_collision_ratio(sys.modules[__name__], dump)),
        ("hash entries", None if no_graph else collection_queries.diff_hash_entries(sys.modules[__name__], dump)),
        ("list and set values", None if no_graph else collection_queries.diff_values(sys.modules[__name__], dump)),
        ("array fill ratio", None if no_graph else collection_queries.diff_array_fill_ratio(sys.modules[__name__], dump)),
        ("heap overview", None if no_graph else diff_overview(dump)),
        ("html report", None if no_graph else html_report.diff_html_report(sys.modules[__name__], dump)),
    ]
    sections += [
        ("cache of a removed copy", None if no_graph else diff_copied_cache(dump)),
        ("object names", None if no_graph else diff_object_names(dump)),
        ("instance field values", diff_fields(dump, mat)),
        ("static field values", None if no_graph else diff_statics(dump, mat)),
        ("string values", None if no_graph else diff_strings(dump, mat)),
        *((f"{name} text", None if no_graph else diff_strings(dump, mat, name))
          for name in ("java.lang.StringBuilder", "java.lang.StringBuffer", "char[]")),
        ("paths to GC roots", None if no_graph else diff_paths(dump, mat)),
        ("path2gc query", None if no_graph else diff_path2gc(dump, mat)),
        ("merged shortest paths", None if no_graph else diff_merged_paths(dump, mat)),
        ("star patterns", None if no_graph else diff_star_patterns(dump, mat)),
        ("flame graph sizes", None if no_graph or KEEP_OURS else diff_flame_totals(dump, mat)),
        ("kind of every GC root", None if no_graph else diff_root_kinds(dump)),
        ("GC roots by type", None if no_graph else diff_gc_roots(dump)),
    ]
    if KEEP_OURS:
        show("  policy rules: not compared (ci-check cannot keep unreachable objects)")
    else:
        sections.append(("policy rules",
                         None if no_graph else diff_policy(dump, [(n, class_sets[n]) for n in sample], len(top_level), report.get("leaks", []))))
        sections.append(("diff changed classes",
                         None if no_graph else diff_changed_classes(dump, mat)))
        sections.append(("object diff class retained",
                         None if no_graph else diff_object_diff(
                             # No fingerprint stands for a class without instances.
                             dump, [(name, size) for name, size in sorted(class_sets.items()) if mat[name][0]])))
    if no_graph:
        show("  Mnemosyne built no object graph for this dump")
    different = int(no_graph)
    for title, rows in sections:
        if rows is None:
            show(f"  {title}: not compared")
            continue
        show(f"  {title}: {f'{len(rows)} differ' if rows else 'equal'}")
        for row in rows[:SHOWN]:
            show(f"    {fault_text(row)}")
        different += len(rows)
    bad_names = non_java_names(report)
    show(f"  class names not in Java form: {bad_names}")
    return different + bad_names


def fault_text(row):
    """Some sections say more, or less, of a fault than what each tool gave."""
    if len(row) != 3:
        return " / ".join(map(str, row))
    name, expected, actual = row
    return f"{name}: MAT {expected} / Mnemosyne {actual}"


def diff_copied_cache(dump):
    """A cache parsed from a copy of the dump that is gone answers as that parse did."""
    other = dump.parent / "copy"
    other.mkdir()
    copy = other / dump.name
    shutil.copyfile(dump, copy)

    def values(path, *options):
        out = other / "values.json"
        run([str(BIN), "analyze", str(path), "--format", "json", "--threads", "--strings",
             *options, *KEEP_OURS, "--output-file", str(out)], other / "values.log")
        report = json.loads(out.read_text())
        return {key: report.get(key) for key in ("string_report", "thread_report")}

    parsed = values(copy, "--refresh")
    copy.unlink()
    cached = values(dump)
    return [(key, str(parsed[key])[:200], str(cached[key])[:200])
            for key in parsed if parsed[key] != cached[key]]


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
    parser.add_argument("--heap", type=int)
    parser.add_argument("--fresh-mat", action="store_true")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("dumps", nargs="+", type=Path)
    args = parser.parse_args(args)
    if args.keep_unreachable:
        # MAT indexes the dump on its first run, so every run gets the option.
        KEEP_MAT.append("-keep_unreachable_objects")
        KEEP_OURS.append("--keep-unreachable")
    if args.heap:
        # In KEEP_MAT, so that each heap has MAT indexes and answers of its own.
        KEEP_MAT.append(f"-snapshot_identifier=#{args.heap}")
        os.environ["MNEMOSYNE_HEAP_NUMBER"] = str(args.heap)
    if "MNEMOSYNE_BIN" not in os.environ:
        build = ["cargo", "build", "--release", "--quiet", "--bin", "mnemosyne-cli"]
        if subprocess.run(build, cwd=REPO).returncode:
            print("could not build mnemosyne-cli", file=sys.stderr)
            return 2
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
