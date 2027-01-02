"""Check of finalizer_overview (P4-20) against MAT."""

import leaks

PARTS = ["in processing", "ready for finalizer", "ready for finalizer by class",
         "finalizer threads", "finalizer thread locals"]
# MAT's page for each part, by how its title begins and what its first two
# columns are.
PAGES = [("In_processing", ["Class Name", "Shallow Heap"]),
         ("Ready_for_Finalizer", ["Class Name", "Shallow Heap"]),
         ("Ready_for_Finalizer", ["Class Name", "Objects"]),
         ("Finalizer_Thread", ["Object / Stack Frame", "Name"]),
         ("Finalizer_Thread_Loc", ["Class Name", "Shallow Heap"])]


def number(text):
    return int(text.strip().lstrip(">= ").replace(",", ""))


def mat_parts(d, dump):
    """The five tables; a part MAT leaves out has no rows."""
    pages = leaks.mat_pages(d, dump, "finalizer_overview")
    parts = []
    for title, header in PAGES:
        rows = []
        for _, name, text in pages:
            # MAT shortens the titles, so that one begins like another.
            head = [cell.strip() for cell in text.partition("\n")[0].split("|")[:2]]
            if name.startswith(title) and head == header and (
                    "Loc" in title or "Loc" not in name):
                rows = leaks.table_rows(text)
        parts.append(rows)
    lists = [[(leaks.class_of_label(r[0]), leaks.ADDRESS.search(r[0])[0], number(r[1]), number(r[2]))
              for r in parts[at]] for at in (0, 1, 4)]
    classes = [(r[0].strip(), number(r[1]), number(r[2]), number(r[3])) for r in parts[2]]
    threads = [(leaks.ADDRESS.search(r[0])[0], r[1].strip(), number(r[2]), number(r[3]))
               for r in parts[3]]
    return [lists[0], lists[1], classes, threads, lists[2]]


def our_parts(d, dump):
    heads = [line.split(" | ") for line in d.our_rows(dump, ["finalizer_overview"])]
    if [head[0].partition(":")[0] for head in heads] != PARTS:
        raise d.ToolError(f"finalizer_overview: the parts are {heads}")
    parts, totals = [], []
    for at, head in enumerate(heads, 1):
        totals.append((head[0], head[10]))
        rows = [line.split(" | ")
                for line in d.our_rows(dump, ["finalizer_overview"], expand=[at])]
        if at == 3:
            parts.append([(r[0], int(r[10]), int(r[2]), int(r[11])) for r in rows])
        elif at == 4:
            parts.append([(leaks.ADDRESS.search(r[0])[0], r[1], int(r[2]), int(r[3]))
                          for r in rows])
        else:
            parts.append([(leaks.class_of_label(r[0]), leaks.ADDRESS.search(r[0])[0],
                           int(r[2]), int(r[3])) for r in rows])
    return parts, totals


def same(rows):
    """Addresses as numbers, in one order: MAT lists objects in none of its
    own (neither the queue's nor by address)."""
    return sorted(tuple(int(v.lstrip("@ "), 16) if isinstance(v, str)
                        and v.lstrip("@ ").startswith("0x") else v for v in row)
                  for row in rows)


def diff(d, dump):
    faults = []
    theirs = mat_parts(d, dump)
    ours, totals = our_parts(d, dump)
    for at, (name, our, their, (title, count)) in enumerate(zip(PARTS, ours, theirs, totals)):
        our, their = same(our), same(their)
        if our != their:
            faults.append(("finalizer_overview", name, len(our), len(their),
                           [r for r in our if r not in their][:3],
                           [r for r in their if r not in our][:3]))
        want = sum(r[1] for r in ours[at]) if at == 2 else len(ours[at])
        if count != "null" and int(count) != want:
            faults.append(("finalizer_overview", name, "objects", count, want))
        d.our_rows(dump, ["finalizer_overview"], row=at + 1)
        if count != "null" and d.LAST.selection["objects"] != int(count):
            faults.append(("finalizer_overview", name, "selects",
                           d.LAST.selection["objects"], count))
    return faults
