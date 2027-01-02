"""Check of `find_strings` (P4-16) and `group_by_value` (P4-17) against MAT."""

import re

import collection_queries

# (objects, pattern). The text has to match as a whole.
FINDS = [
    ("java.lang.String", ".*java.*"),
    ("java.lang.String", "java"),
    ("java.lang.String", ".*"),
    ("java.lang.Integer", "1.."),
    ("java.lang.StringBuilder", ".+"),
    ("char[]", ".*[Ee]rror.*"),
    ("java.lang.Thread -include_subclasses", ".*"),
]
# (objects, field).
GROUPS = [
    ("java.lang.String", None),
    ("java.lang.Integer", None),
    ("java.util.HashMap", None),
    ("java.lang.Thread -include_subclasses", None),
    ("java.util.ArrayList", "size"),
    ("java.lang.String", "value"),
    ("java.lang.String", "hash"),
    ("java.lang.Thread -include_subclasses", "name"),
    ("java.util.HashMap", "loadFactor"),
    ("java.util.HashMap", "table"),
    ("java.lang.Thread -include_subclasses", "name.none"),
]


def cell(value):
    """A cell of our JSON rows as a number or a text, None if it has no value."""
    return None if value == "Null" else next(iter(value.values()))


def ours(d, dump, arguments):
    d.our_rows(dump, arguments)
    return [[cell(value) for value in row] for row in d.LAST.rows]


# An object list of MAT cuts a name after this many characters, as its CSV
# writes it (`\uxxxx` counts as six); ours is whole.
MAT_NAME = 256


def text(value):
    return collection_queries.entry_text(value)


def diff_find_strings(d, dump):
    name, faults = "find_strings", []
    for wanted, pattern in FINDS:
        theirs, starts = [], {}
        for row in d.csv_rows(d.mat_query(dump, f"{name} {wanted} -pattern {pattern}")):
            found = re.match(r"(?s)(.*?) @ 0x([0-9a-f]+)  (.*)", row[0])
            if not found:
                faults.append((f"{name} {wanted}", row[0], "a text"))
                continue
            address, value = int(found[2], 16), found[3]
            if value.endswith("...") and len(value) == MAT_NAME + 3:
                # Without an escape that the cut left half of.
                start = re.sub(r"\\(u[0-9a-f]{0,3})?$", "", value[:-3])
                starts[address] = collection_queries.unescaped(start)
                value = starts[address]
            else:
                value = collection_queries.unescaped(value)
            theirs.append((address, found[1], value, int(row[1]), int(row[2])))
        rows = ours(d, dump, [name, *wanted.split(), "-pattern", pattern])
        # Of a name that MAT cuts, ours has to start with what it shows.
        mine = [(row[0], row[1], starts[row[0]] if row[0] in starts
                 and row[2].startswith(starts[row[0]]) else row[2], row[3], row[4])
                for row in rows]
        # MAT matches the first MAT_MATCHED characters and "..." only, so a
        # match further on is ours alone.
        found_by_both = {row[0] for row in theirs}
        cut = {row[0] for row in rows if len(row[2]) > collection_queries.MAT_TEXT
               and not re.fullmatch(pattern, row[2][:collection_queries.MAT_TEXT] + "...", re.DOTALL)}
        mine = [row for row in mine if row[0] in found_by_both or row[0] not in cut]
        what = f"{name} {wanted} {pattern}"
        if sorted(theirs) != sorted(mine):
            faults.append((what, sorted(set(theirs) - set(mine))[:3],
                           sorted(set(mine) - set(theirs))[:3]))
        if mine != sorted(mine):
            faults.append((what + " order", "object order", mine[:3]))
        if mine:
            d.our_rows(dump, [name, *wanted.split(), "-pattern", pattern], row=1)
            if d.LAST.selection["objects"] != 1:
                faults.append((what + " selection", 1, d.LAST.selection["objects"]))
    return faults


def diff_group_by_value(d, dump):
    name, faults = "group_by_value", []
    for wanted, field in GROUPS:
        option = ["-field", field] if field else []
        command = " ".join([name, wanted, *option])
        theirs = sorted((text(row[0]) if row[0] else "", int(row[1]), int(row[2]),
                         int(row[3]), int(row[4]))
                        for row in d.csv_rows(d.mat_query(dump, command)))
        arguments = [name, *wanted.split(), *option]
        rows = ours(d, dump, arguments)
        # MAT writes the objects without a value like those of the empty text.
        # Where it has one row for both, their counts and shallow sizes add up.
        mine = [("" if row[0] is None else text(row[0]), *row[1:]) for row in rows]
        if field == "loadFactor":  # MAT writes a whole float without its point
            mine = [(row[0].removesuffix(".0"), *row[1:]) for row in mine]
        empty = [row for row in mine if row[0] == ""]
        if len(empty) == 2 and sum(row[0] == "" for row in theirs) == 1:
            mine = [row for row in mine if row[0] != ""]
            both = [row for row in theirs if row[0] == ""]
            summed = tuple(sum(row[at] for row in empty) for at in (1, 2))
            if [row[1:3] for row in both] != [summed]:
                faults.append((command + " without a value", both, empty))
            theirs = [row for row in theirs if row[0] != ""]
        if theirs != sorted(mine):
            faults.append((command, sorted(set(theirs) - set(mine))[:3],
                           sorted(set(mine) - set(theirs))[:3]))
        order = [(-row[2], [] if row[0] is None else [1, row[0].encode("utf-16-be", "surrogatepass")])
                 for row in rows]
        if order != sorted(order):
            faults.append((command + " order", "shallow size, then value", rows[:4]))
        for at, row in enumerate(rows[:collection_queries.SELECTED], 1):
            d.our_rows(dump, arguments, row=at)
            if d.LAST.selection["objects"] != row[1]:
                faults.append((f"{command} row {at} selection", row[1],
                               d.LAST.selection["objects"]))
    return faults
