"""Check of the reference statistics queries (P4-19) against MAT."""

import leaks

PARTS = ["referents", "retained only through the referent fields",
         "referents held strongly by their references"]
QUERIES = [[f"{strength}_references_statistics"]
           for strength in ("soft", "weak", "phantom", "finalizer")]
# One class without its subclasses.
QUERIES.append(["references_statistics", "java.lang.ref.WeakReference"])


def mat_parts(d, dump, command):
    """The three class histograms of MAT's report: [{class: (objects, shallow)}]."""
    parts = []
    for _, name, text in leaks.mat_pages(d, dump, command):
        rows = leaks.table_rows(text)
        table = {}
        for row in rows:
            objects, shallow = table.get(row[0].strip(), (0, 0))
            table[row[0].strip()] = (objects + int(row[1].strip().replace(",", "")),
                                     shallow + int(row[2].strip().replace(",", "")))
        # The report's other pages are not tables of classes.
        if "Objects" in text and "Shallow Heap" in text:
            parts.append(table)
    return parts


def our_parts(d, dump, query):
    parts, faults = [], []
    heads = [line.split(" | ") for line in d.our_rows(dump, query)]
    if [head[0] for head in heads] != PARTS:
        raise d.ToolError(f"{query}: the parts are {heads}")
    totals = [(int(head[1]), int(head[2])) for head in heads]
    for at in range(1, len(PARTS) + 1):
        table, sizes = {}, []
        for line in d.our_rows(dump, query, expand=[at]):
            name, objects, shallow = line.split(" | ")
            before = table.get(name, (0, 0))
            table[name] = (before[0] + int(objects), before[1] + int(shallow))
            sizes.append(int(shallow))
        parts.append(table)
        if sizes != sorted(sizes, reverse=True):
            faults.append(f"{query} part {at}: not largest first")
    return parts + faults, totals


def diff(d, dump):
    faults = []
    for query in QUERIES:
        command = " ".join(query)
        theirs = mat_parts(d, dump, command)
        mine, totals = our_parts(d, dump, query)
        if len(theirs) != len(PARTS):
            faults.append((command, f"MAT gave {len(theirs)} tables"))
            continue
        for name, their, our, total in zip(PARTS, theirs, mine, totals):
            if their != our:
                keys = [k for k in their.keys() | our if their.get(k) != our.get(k)]
                faults.append((command, name, [(k, their.get(k), our.get(k)) for k in keys[:4]]))
            summed = (sum(v[0] for v in our.values()), sum(v[1] for v in our.values()))
            if total != summed:
                faults.append((command, name, "total", total, summed))
        faults += mine[len(PARTS):]
        # A part stands for its objects.
        for at, total in enumerate(totals, 1):
            d.our_rows(dump, query, row=at)
            if d.LAST.selection["objects"] != total[0]:
                faults.append((command, f"row {at} selects", d.LAST.selection["objects"], total[0]))
    return faults
