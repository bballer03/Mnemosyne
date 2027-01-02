"""diff.py's comparison of the collection queries with MAT's queries of the
same names (P4-06 to P4-11).

It takes diff.py's module as `d`.
"""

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
