"""diff.py's comparison of the collection queries with MAT's queries of the
same names (P4-06 to P4-12).

It takes diff.py's module as `d`.
"""

import json
import re

# Both tools take objects as class names; MAT needs them, and `.*` is the heap.
SETS = [
    ".*",
    "java.util.HashMap",
    "java.util.ArrayList",
    r"java.lang.Object\[\]",
    "java.util.AbstractMap -include_subclasses",
    "java.util.AbstractCollection -include_subclasses",
    "java.util.Dictionary -include_subclasses",
]
# A field that is not the size, so that reading by the table instead would show.
OWN = "-collection java.util.HashMap -size_attribute threshold"
OWN_FILL = OWN + " -array_attribute table"
# Rows whose selection is asked for.
SELECTED = 3


def ours(d, dump, name, options, wanted):
    values = options.split() + ([] if wanted == ".*" else wanted.split())
    return [line.split(" | ") for line in d.our_rows(dump, [name, *values])]


def selections(d, dump, name, rows, counted):
    """A row stands for the objects it counts."""
    faults = []
    for at, row in enumerate(rows[:SELECTED], 1):
        d.our_rows(dump, [name], row=at)
        if d.LAST.selection["objects"] != int(row[counted]):
            faults.append((f"{name} row {at} selection", row[counted],
                           d.LAST.selection["objects"]))
    return faults


def compare(d, dump, name, options, wanted, theirs, order):
    """`theirs` are MAT's rows as ours are written; `order` is ours' sort key."""
    mine = ours(d, dump, name, options, wanted)
    what = " ".join(f"{name} {options} {wanted}".split())
    theirs, found = sorted(map(tuple, theirs)), sorted(map(tuple, mine))
    faults = []
    if theirs != found:
        faults.append((what, sorted(set(theirs) - set(found))[:5],
                       sorted(set(found) - set(theirs))[:5]))
    if mine != sorted(mine, key=order):
        faults.append((what + " order", "sorted", mine[:4]))
    return faults, mine


def own_cases(d, dump, options):
    """The user's own class is named, so a dump without it has no such case."""
    found = any(c["name"] == "java/util/HashMap" or c["name"] == "java.util.HashMap"
                for c in d.mat_classes(dump))
    return [(options, "java.util.HashMap")] if found else []


def diff_grouped_by_size(d, dump):
    name, faults = "collections_grouped_by_size", []
    for options, wanted in [("", wanted) for wanted in SETS] + own_cases(d, dump, OWN):
        command = f"{name} {options} {wanted}"
        theirs = [(row[0], row[1], row[2], row[3])
                  for row in d.csv_rows(d.mat_query(dump, command))]
        found, mine = compare(d, dump, name, options, wanted, theirs,
                              lambda row: (-int(row[2]), int(row[0])))
        faults += found
        if wanted == ".*":
            faults += selections(d, dump, name, mine, 1)
    return faults


def diff_arrays_by_size(d, dump):
    name, faults = "arrays_grouped_by_size", []
    for wanted in [".*", r"int\[\]", r"java.lang.Object\[\]", "java.util.HashMap"]:
        command = f"{name} {wanted}"
        theirs = [tuple(row[:5]) for row in d.csv_rows(d.mat_query(dump, command))]
        found, mine = compare(d, dump, name, "", wanted, theirs,
                              lambda row: (-int(row[3]), int(row[0]), int(row[1])))
        faults += found
        if wanted == ".*":
            faults += selections(d, dump, name, mine, 2)
    return faults


MAP_SETS = [
    ".*",
    "java.util.HashMap",
    "java.util.TreeMap",
    "java.util.AbstractMap -include_subclasses",
    "java.util.AbstractCollection -include_subclasses",
    "java.util.Dictionary -include_subclasses",
]


def diff_collision_ratio(d, dump):
    name, faults = "map_collision_ratio", []
    cases = [("", wanted) for wanted in MAP_SETS]
    cases += [("-segments=10", ".*")] + own_cases(d, dump, OWN_FILL)
    for options, wanted in cases:
        command = f"{name} {options.replace('=', ' ')} {wanted}"
        theirs = [(f"<= {float(row[0]):.2f}", row[1], row[2], row[3])
                  for row in d.csv_rows(d.mat_query(dump, command))]
        found, mine = compare(d, dump, name, options, wanted, theirs,
                              lambda row: float(row[0].split()[1]))
        faults += found
        if not options and wanted == ".*":
            faults += selections(d, dump, name, mine, 1)
    return faults


# MAT cuts a text after this many characters; ours is whole.
MAT_TEXT = 1024
# The user's own names for what HashMap keeps.
OWN_ENTRIES = ("-collection java.util.HashMap -array_attribute table "
               "-key_attribute key -value_attribute value")


def unescaped(text):
    """MAT's CSV writes a character that is not ASCII as `\\uxxxx`, one below
    U+0100 as `\\uffxx`. Read the same way in both, so that they compare."""
    def char(match):
        code = int(match[1], 16)
        return chr(code - 0xFF00 if 0xFF80 <= code < 0xFFFD else code)
    text = re.sub(r"\\u([0-9a-f]{4})", char, text)
    return text.encode("utf-16", "surrogatepass").decode("utf-16", "replace")


def entry_text(text):
    if text is None or text == "<null>":
        return "<null>"
    text = unescaped(text)
    if len(text) > MAT_TEXT:
        text = text[:MAT_TEXT] + "..."
    # MAT writes addresses in lower case and without leading zeros.
    text = re.sub(r" @ 0x([0-9a-fA-F]+)$", lambda m: f" @ 0x{int(m[1], 16):x}", text)
    return re.sub(r"[\x00-\x1f]", lambda m: f"\\u{ord(m[0]):04x}", text)


ENUM_SETS = "java.util.RegularEnumSet"


def enum_set_sizes(d, dump):
    """{address: size} of each `RegularEnumSet` by the bits MAT reads, and the
    addresses of the views over one."""
    ask = lambda oql: d.csv_rows(d.mat_query(dump, f'oql "{oql}"'))
    if not any(c["name"].replace("/", ".") == ENUM_SETS for c in d.mat_classes(dump)):
        return {}, set()
    sizes = {int(row[0]): bin(int(row[1]) % 2 ** 64).count("1") for row in ask(
        f"SELECT x.@objectAddress, x.elements FROM {ENUM_SETS} x")}
    views = set()
    for view in ["UnmodifiableSet", "SynchronizedSet", "CheckedSet"]:
        name = f"java.util.Collections${view}"
        if any(c["name"].replace("/", ".") == name for c in d.mat_classes(dump)):
            views |= {int(row[0]) for row in ask(
                f"SELECT x.@objectAddress FROM {name} x WHERE x.c != null AND "
                f"classof(x.c).@name = \\\"{ENUM_SETS}\\\"")}
    return sizes, views


def address(row):
    return int(row[0].rpartition(" @ 0x")[2], 16)


def by_map(rows):
    """Each map's entries, in the order listed."""
    maps = {}
    for row in rows:
        maps.setdefault(row[0], []).append(row[1:])
    return maps


def diff_hash_entries(d, dump):
    name, faults = "hash_entries", []
    sizes, views = enum_set_sizes(d, dump)
    left_out = set(sizes) | views
    cases = [("", wanted) for wanted in MAP_SETS] + own_cases(d, dump, OWN_ENTRIES)
    for options, wanted in cases:
        command = f"{name} {options} {wanted}"
        what = " ".join(command.split())
        theirs = [tuple(entry_text(text) for text in row[:3])
                  for row in d.csv_rows(d.mat_query(dump, command))]
        mine, failed = whole(d, dump, name, options, wanted)
        if failed:
            faults.append((what, len(theirs), failed))
            continue
        # MAT lists the constants of an enum set wrongly (all or none of them,
        # whatever its bits say), so those sets are checked against the bits.
        listed = by_map(row for row in mine if address(row) in sizes)
        wrong = [(a, len(rows), sizes[address((a,))]) for a, rows in listed.items()
                 if len(rows) != sizes[address((a,))]]
        if wrong:
            faults.append((what + " enum sets (listed, bits)", wrong[:3]))
        theirs = [row for row in theirs if address(row) not in left_out]
        mine = [row for row in mine if address(row) not in left_out]
        a, b = by_map(theirs), by_map(mine)
        different = [key for key in {**a, **b} if a.get(key) != b.get(key)]
        if different:
            key = different[0]
            faults.append((f"{what} ({len(theirs)} vs {len(mine)} rows, "
                           f"{len(different)} maps differ) {key}",
                           a.get(key, [])[:3], b.get(key, [])[:3]))
        # Of one class, the maps are in one order in both. Of several, MAT
        # goes class by class and ours in the order of the objects.
        elif " " not in wanted and wanted != ".*" and theirs != mine:
            faults.append((what + " order", theirs[:2], mine[:2]))
    # That `run` and the tool agree, and what a row selects.
    d.our_rows(dump, [name, "java.util.Hashtable"])
    return faults


def whole(d, dump, name, options, wanted):
    """All rows of the MCP tool, whose cells hold whole texts, line breaks too,
    and why there are none."""
    params = {"heap_path": str(dump), "limit": 100000, "objects": wanted.split()[:1]}
    words = iter(options.split() + wanted.split()[1:])
    for word in words:
        flag = word[1:]
        params[flag] = True if flag == "include_subclasses" else next(words)
    if d.KEEP_OURS:
        params["keep_unreachable"] = True
    rows = []
    while True:
        reply = d.subprocess.run(
            [str(d.BIN), "serve"], capture_output=True, text=True, check=True,
            input=json.dumps({"id": 1, "method": "run_" + name,
                              "params": {**params, "offset": len(rows)}}) + "\n")
        answer = json.loads(reply.stdout.rstrip("\n").split("\n")[-1])
        if not answer.get("success"):
            return [], str(answer)[:300]
        page = [tuple(entry_text(None if c == "Null" else c["Str"]) for c in row)
                for row in answer["result"]["rows"]]
        rows += page
        if not page or len(rows) >= answer["result"]["total_rows"]:
            return rows, None


def diff_fill_ratio(d, dump):
    cases = [("", wanted) for wanted in SETS]
    cases += [("-segments=10", ".*"), ("-segments=3", ".*")] + own_cases(d, dump, OWN_FILL)
    return fill_ratios(d, dump, "collection_fill_ratio", 5, cases)


def diff_array_fill_ratio(d, dump):
    cases = [("", wanted) for wanted in SETS]
    cases += [("-segments=10", ".*"), ("-segments=3", ".*")]
    return fill_ratios(d, dump, "array_fill_ratio", 1, cases)


def fill_ratios(d, dump, name, top, cases):
    faults = []
    for options, wanted in cases:
        command = f"{name} {options.replace('=', ' ')} {wanted}"
        # MAT bounds the range above the last one with the largest number there is.
        theirs = [(f"> {top:.2f}" if float(row[0]) > top else f"<= {float(row[0]):.2f}",
                   row[1], row[2], row[3], row[4])
                  for row in d.csv_rows(d.mat_query(dump, command))]
        found, mine = compare(d, dump, name, options, wanted, theirs,
                              lambda row: float("inf") if row[0][0] == ">" else float(row[0].split()[1]))
        faults += found
        if not options and wanted == ".*":
            faults += selections(d, dump, name, mine, 1)
    return faults


# The lists, queues and sets of the JDK whose values are asked for.
LISTS = """ArrayList Vector Stack PriorityQueue Arrays$ArrayList ArrayList$SubList
ArrayDeque LinkedList concurrent.CopyOnWriteArrayList concurrent.ArrayBlockingQueue
concurrent.LinkedBlockingQueue concurrent.LinkedBlockingDeque concurrent.ConcurrentLinkedQueue
concurrent.ConcurrentLinkedDeque concurrent.LinkedTransferQueue concurrent.SynchronousQueue
concurrent.PriorityBlockingQueue concurrent.DelayQueue ImmutableCollections$ListN
ImmutableCollections$List12 Collections$EmptyList Collections$SingletonList
Collections$CopiesList Collections$UnmodifiableRandomAccessList
Collections$UnmodifiableCollection Collections$SynchronizedRandomAccessList
HashMap$Values LinkedHashMap$LinkedValues Hashtable$ValueCollection TreeMap$Values
WeakHashMap$Values IdentityHashMap$Values EnumMap$Values
concurrent.ConcurrentHashMap$ValuesView concurrent.ConcurrentSkipListMap$Values""".split()
SETS_OF_ONE = """HashSet LinkedHashSet TreeSet RegularEnumSet concurrent.CopyOnWriteArraySet
concurrent.ConcurrentSkipListSet concurrent.ConcurrentHashMap$KeySetView HashMap$KeySet
LinkedHashMap$LinkedKeySet TreeMap$KeySet ImmutableCollections$SetN ImmutableCollections$Set12
Collections$EmptySet Collections$SingletonSet Collections$UnmodifiableSet
Collections$SynchronizedSet Collections$SetFromMap
HashMap$EntrySet LinkedHashMap$LinkedEntrySet Hashtable$EntrySet TreeMap$EntrySet
WeakHashMap$EntrySet IdentityHashMap$EntrySet EnumMap$EntrySet
concurrent.ConcurrentHashMap$EntrySetView concurrent.ConcurrentSkipListMap$EntrySet""".split()
MAT_REFUSES = {("hash_set_values", "concurrent.CopyOnWriteArraySet"): "extract_list_values"}
OWN_SET = "-collection java.util.HashSet -array_attribute map.table -key_attribute key"
# Objects of each class that are asked about.
EACH = 40


def null_array_faults(d, dump, name, at, short):
    """An `ArrayList` of size 0 without an array, by MAT's own reading of its
    fields (it writes null as nothing), is an empty list. Any other case MAT
    stops on is a fault."""
    fields = [row[:2] for row in d.csv_rows(d.mat_query(
        dump, f'oql "SELECT s.size, s.elementData FROM OBJECTS {at.lower()} s"'))]
    rows = d.our_rows(dump, [name, at])
    if short == "ArrayList" and fields == [["0", ""]] and not rows:
        return []
    return [(name, short, at, "MAT stops on it", fields, rows[:3])]


def diff_values(d, dump):
    """`extract_list_values` of lists and sets and `hash_set_values` of sets."""
    names = {c["name"].replace("/", ".") for c in d.mat_classes(dump)}
    cases = []
    for short in LISTS + SETS_OF_ONE + ["[]"]:
        name = "java.lang.Object[]" if short == "[]" else "java.util." + short
        if name not in names:
            continue
        pattern = name.replace("[]", r"\[\]")
        found = d.our_rows(dump, ["list_objects", pattern], limit=EACH)
        for line in found:
            if line.startswith("Not shown"):
                continue
            at = line.split(" | ")[0]
            # MAT has no order of its own for a list, and takes the array's.
            cases.append(("extract_list_values", at, short))
            if short in SETS_OF_ONE:
                cases.append(("hash_set_values", at, short))
    if not cases:
        return []
    # A set read by the fields the user names.
    own = [at for name, at, short in cases
           if name == "hash_set_values" and short == "HashSet"]
    cases += [("hash_set_values", at, OWN_SET) for at in own[:SELECTED]]
    # MAT's `hash_set_values` refuses this set, so ours is held against its
    # `extract_list_values`.
    asked = [(MAT_REFUSES.get((name, short), name), at) for name, at, short in cases]
    # MAT fails on an array that names an object the dump does not hold, where
    # ours lists what is held; such a case is not asked.
    commands = [f"{name} {at.lower()}" for name, at in asked]
    commands = [command + " " + OWN_SET if case[2] == OWN_SET else command
                for command, case in zip(commands, cases)]
    kept = list(range(len(cases)))
    faults, crashed = [], set()
    while True:
        try:
            pages = d.mat_reports(dump, [commands[i] for i in kept])
            break
        except d.ToolError:
            log = (dump.parent / "mat/mat.log").read_text()
            lost = {int(n) for n in re.findall(
                r"Ignoring result of 'c(\d+)_' due to Object 0x[0-9a-f]+ not found", log)}
            # MAT stops on a list whose array is null, such as one that was
            # being made; what ours says of it is checked by its fields.
            stopped = {int(n) for n in re.findall(
                r"Ignoring result of 'c(\d+)_' due to Cannot invoke .*getReferenceArray", log)}
            crashed |= {kept[at] for at in stopped}
            lost |= stopped
            if not lost or len(kept) < len(cases) - 20:
                raise
            kept = [i for at, i in enumerate(kept) if at not in lost]
    for name, at, short in (cases[i] for i in sorted(crashed)):
        faults += null_array_faults(d, dump, name, at, short)
    cases = [cases[i] for i in kept]
    # MAT lists the constants of an enum set by all or none of them, as in
    # `hash_entries`, so those are checked against the bits.
    sizes, views = enum_set_sizes(d, dump)
    for (name, at, short), page in zip(cases, pages):
        theirs = [(int(row[0].split(" @ ")[1].split()[0], 16), row[1], row[2])
                  for row in d.csv_rows(page) if " @ 0x" in row[0]]
        try:
            mine = [(int(c[0], 16), c[2], c[3]) for c in
                    (line.split(" | ") for line in d.our_rows(
                        dump, [name, at, *(short.split() if short == OWN_SET else [])]))]
        except d.ToolError as e:
            faults.append((name, short, at, len(theirs), str(e)[:200]))
            continue
        if int(at, 16) in sizes:
            if len(mine) != sizes[int(at, 16)]:
                faults.append((name, short, at, "bits", sizes[int(at, 16)], len(mine)))
        elif int(at, 16) not in views and theirs != mine:
            faults.append((name, short, at, len(theirs), len(mine), theirs[:3], mine[:3]))
    return faults
