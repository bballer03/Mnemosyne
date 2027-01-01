"""diff.py's comparison of `class_loader_explorer` with MAT's
ClassLoaderExplorerQuery (P4-04), and of `duplicate_classes` with MAT's query of
that name (P4-05).

MAT run headless writes only the first level, so the rows under a loader are
compared with its classes and the `parent` fields as MAT's other queries tell
them.

It takes diff.py's module as `d`.
"""

import re

import leaks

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


def our_rows(d, dump, values, path=(), name="class_loader_explorer"):
    lines = d.our_rows(dump, [name, *values], expand=path)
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


def diff_duplicate_classes(d, dump):
    """`duplicate_classes` (P4-05). MAT's CSV has the first level and its text
    page the first name opened; the rows under every name are compared with the
    classes as MAT's other queries tell them."""
    faults = []
    theirs = [(d.java_name(r[0]), int(r[1]))
              for r in d.csv_rows(d.mat_query(dump, "duplicate_classes"))]
    rows = our_rows(d, dump, [], name="duplicate_classes")
    ours = [(r[0], int(r[1])) for r in rows]
    if sorted(theirs) != sorted(ours):
        faults.append(("duplicate_classes", sorted(set(theirs) - set(ours))[:5],
                       sorted(set(ours) - set(theirs))[:5]))
    if ours != sorted(ours, key=lambda r: (-r[1], r[0])):
        faults.append(("duplicate_classes order", "most classes first", ours[:8]))

    classes = d.mat_classes(dump)
    loaders, names = {}, {}
    for c in classes:
        loaders.setdefault(c["loader"], []).append(c["objects"])
        names.setdefault(d.java_name(c["name"]), []).append(c["loader"])

    def children(at):
        """[(loader's address, defined classes, their objects)] under a name."""
        found = []
        for label_, _, defined, objects in our_rows(
                d, dump, [], (at,), name="duplicate_classes"):
            loader = label_.split(" (")[0]
            address = 0 if loader == BOOT else int(loader.rsplit(" @ ", 1)[1], 16)
            found.append((address, int(defined), int(objects)))
        return found

    for at, (name, _) in enumerate(ours[:OPENED], 1):
        expected = sorted((a, len(loaders[a]), sum(loaders[a])) for a in names.get(name, []))
        actual = sorted(children(at))
        if expected != actual:
            faults.append((f"duplicate_classes under {name}", expected[:5], actual[:5]))

    # The page MAT writes: the first of its names, opened, with each loader.
    pages = leaks.mat_pages(d, dump, "duplicate_classes")
    lines = [line for _, _, text in pages for line in text.splitlines()]
    opened = next((i for i, line in enumerate(lines) if line.startswith("|- ")), None)
    if bool(ours) != (opened is not None):
        faults.append(("duplicate_classes page", "rows under the first name", lines[:8]))
    elif ours:
        name = d.java_name(lines[opened - 1].split("|")[0].strip())
        shown = []
        for line in lines[opened:]:
            if not line.startswith(("|- ", "'- ")) or "Total:" in line:
                break
            cells = [cell.strip() for cell in line[3:].split("|")]
            # MAT writes a class's GC root types after its loader; we bracket
            # them. It also gives the bootstrap loader the address 0, which we
            # have no object for.
            found = re.fullmatch(r"(.* @ 0x[0-9a-f]+)(?: (.+))?", cells[0])
            loader = label(found[1])
            loader = BOOT if loader.startswith(BOOT) else loader
            if found[2]:
                loader += f" ({found[2].lower()})"
            shown.append((loader,
                          int(cells[2].replace(",", "")),
                          int(cells[3].replace(",", ""))))
        under = our_rows(d, dump, [], ([n for n, _ in ours].index(name) + 1,),
                         name="duplicate_classes")
        mine = [(r[0], int(r[2]), int(r[3])) for r in under]
        if sorted(shown) != sorted(mine):
            faults.append((f"duplicate_classes page under {name}", sorted(shown)[:5],
                           sorted(mine)[:5]))
    return faults
