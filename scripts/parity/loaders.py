"""diff.py's comparison of `class_loader_explorer` with MAT's
ClassLoaderExplorerQuery (P4-04).

MAT run headless writes only the first level, so the rows under a loader are
compared with its classes and the `parent` fields as MAT's other queries tell
them.

It takes diff.py's module as `d`.
"""

SETS = ["", "java.lang.Class", "java.lang.Thread", ".*ClassLoader.*"]
BOOT = "<system class loader>"
# Rows opened under the first level; each asks for its classes.
OPENED = 12


def label(name):
    """A loader as we write it: MAT drops leading zeros and uses lower case."""
    if " @ " not in name:
        return name
    name, address = name.rsplit(" @ ", 1)
    return f"{name} @ 0x{int(address, 16):08X}"


def mat_rows(d, dump, wanted, tree):
    options = " -tree" if tree else ""
    command = f"ClassLoaderExplorerQuery{options} {wanted}".strip()
    return [(label(name), int(defined), int(objects))
            for name, defined, objects, *_ in d.csv_rows(d.mat_query(dump, command))]


def our_rows(d, dump, values, path=()):
    lines = d.our_rows(dump, ["class_loader_explorer", *values], expand=path)
    return [tuple(None if cell == "null" else cell for cell in line.split(" | ")) for line in lines]


def first_level(rows):
    return [(name, int(defined), int(objects)) for name, defined, objects in rows]


def diff_class_loader_explorer(d, dump):
    faults = []
    for wanted in SETS:
        for tree in (False, True):
            theirs = mat_rows(d, dump, wanted, tree)
            ours = first_level(our_rows(d, dump, wanted.split() + ["-tree"] * tree))
            what = f"class_loader_explorer {wanted}{' -tree' * tree}"
            if sorted(theirs) != sorted(ours):
                faults.append((what, sorted(set(theirs) - set(ours))[:5],
                               sorted(set(ours) - set(theirs))[:5]))
            counts = [row[1] for row in ours]
            if counts != sorted(counts, reverse=True):
                faults.append((what + " order", "most classes first", counts[:8]))

    # What each loader defined, and each loader's parent.
    classes = {}
    for c in d.mat_classes(dump):
        classes.setdefault(c["loader"], []).append((d.java_name(c["name"]), c["objects"]))
    every = first_level(our_rows(d, dump, []))
    addresses = {name: int(name.rsplit(" @ ", 1)[1], 16) for name, *_ in every if " @ " in name}
    addresses[BOOT] = 0
    parents = {}
    for child, parent, *_ in d.mat_table(
            dump, "SELECT s.@objectAddress, s.parent.@objectAddress "
                  "FROM INSTANCEOF java.lang.ClassLoader s"):
        if parent not in ("", "null") and int(parent):
            parents[int(child)] = int(parent)

    for tree in (False, True):
        arguments = ["-tree"] * tree
        top = first_level(our_rows(d, dump, arguments))
        if tree:
            listed = {addresses[name] for name, *_ in top}
            expected = {a for a in addresses.values() if a not in parents}
            if listed != expected:
                faults.append(("loaders without a parent", expected - listed, listed - expected))
        # Breadth first from the loaders with the most classes.
        waiting = [((at,), addresses[row[0]]) for at, row in enumerate(top, 1)]
        for path, address in waiting:
            if len(path) > 4 or waiting.index((path, address)) >= OPENED:
                break
            rows = our_rows(d, dump, arguments, path)
            what = f"class_loader_explorer{' -tree' * tree} rows under {path} ({address:#x})"
            related = [r for r in rows if r[1] is not None] if tree else \
                [r for r in rows if r[2] is None]
            own = [r for r in rows if r[1] is None and r[2] is not None]
            if related + own != rows:
                faults.append((what + " order", "loaders, then classes", rows[:4]))
            names = [r[0].removesuffix(" (parent)") for r in related]
            found = sorted(addresses[name] for name in names)
            wanted = (sorted(child for child, parent in parents.items() if parent == address)
                      if tree else [parents[address]] if address in parents else [])
            if found != wanted:
                faults.append((what + " loaders", wanted, found))
            expected = sorted(classes.get(address, []))
            actual = sorted((d.java_name(r[0]), int(r[2])) for r in own)
            if expected != actual:
                faults.append((what, sorted(set(expected) - set(actual))[:5],
                               sorted(set(actual) - set(expected))[:5]))
            order = [(-int(r[2]), r[0]) for r in own]
            if order != sorted(order):
                faults.append((what + " order", "most objects first, then by name", own[:4]))
            waiting += [(path + (number,), addresses[name])
                        for number, name in enumerate(names, 1)]
    return faults
