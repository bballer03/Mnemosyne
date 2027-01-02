"""diff.py's comparison of `component_report` and `component_report_top` with MAT's
reports of the same names (P3-05, P3-06).

It takes diff.py's module as `d`. The waste sections are not compared: they say
"not available" until P3-500.
"""

import json
import re

import leaks
from consumers import mat_parts_of, shown
from leaks import address, class_of_label, mat_pages, number, table_rows

# Patterns tried on every dump; those of the generated dumps where they match.
EVERYWHERE = (r"java\..*", "java.lang.String", "java.lang.ref.Finalizer")
GENERATED = (r"DumpSet.*", r"Leaky.*", r"TextValues.*", r"Names.*")
HOLDERS = ("Texts", "WideTexts", "Builders", "RawBytes", "ZeroBytes", "Chars", "FewAmongMany",
           "Softs", "Weaks", "Finalizables")

DETAILS = re.compile(r"Size: (.+) Classes: (\S+) Objects: (\S+) Class Loader: (\S+)")
COUNT = r"([\d,]+|one|no)"
REFERENCES = re.compile(rf"(?:A total of )?{COUNT} \S+ objects? ha(?:ve|s) been found, which \w+ references? {COUNT} objects?", re.I)
FINALIZERS = re.compile(rf"(?:A total of )?{COUNT} objects? implements? the finalize method", re.I)

# MAT lists no more rows than this, and groups the values of this many arrays
# of each class, picked at random.
MAT_ROWS = 500
MAT_SAMPLE = 100


def short(value, step, units):
    """A number as MAT shortens it: 1.1 MB, 24.2k."""
    unit = 0
    while value >= step and unit < len(units) - 1:
        value, unit = value / step, unit + 1
    return f"{value:.1f}".removesuffix(".0") + units[unit]


def count(text):
    return {"one": 1, "no": 0}.get(text.lower()) if text.isalpha() else number(text)


def class_rows(text):
    return [(row[0].strip(), *map(number, row[1:])) for row in table_rows(text)]


def component_of_mat(pages):
    """MAT's pages on one component, as the parts that are compared."""
    out = {"soft": None, "weak": None, "finalizers": None, "duplicates": {}}
    strength = None
    for _, title, text in pages:
        header = next((line for line in text.splitlines() if "|" in line), "").split("|")[0].strip()
        if title == "Details":
            out["details"] = DETAILS.search(text).groups()
        elif title == "Retained_Set":
            out["retained"] = class_rows(text)
        elif title == "Comment":
            if found := REFERENCES.search(text):
                strength = "soft" if "softly" in found[0] else "weak"
                out[strength] = {"counts": tuple(map(count, found.groups()))}
            elif found := FINALIZERS.search(text):
                out["finalizers"] = [count(found[1])]
            elif "been found, which" in text or "the finalize method" in text:
                raise ValueError(f"a comment of MAT that is not read: {text}")
        elif header == "String Value":
            out["duplicates"][title] = [(row[0].rstrip(), number(row[1]), number(row[2]))
                                        for row in table_rows(text) if ">=" not in row[1]]
        elif title.startswith("Histogram_of_Objects"):
            out["finalizers"].append(class_rows(text))
        elif title.startswith(("Histogram_of_Soft_Re", "Histogram_of_Weak_Re")):
            out[strength]["references"] = class_rows(text)
        elif title.startswith("Histogram_of_"):
            out[strength]["referents"] = class_rows(text)
        elif title.startswith("Only_"):
            out[strength]["only"] = class_rows(text)
        elif title.startswith("Referents_strongly"):
            out[strength]["strong"] = class_rows(text)
    out["consumers"] = mat_parts_of([p for p in pages if p[1].startswith("Biggest_")])
    out["leak"] = leaks.merged_of_mat(pages)
    out["examples"] = [sorted({int(a, 16) for a in leaks.ADDRESS.findall(text)})
                       for _, title, text in pages if title.startswith("Two_paths")]
    return out


class Ours:
    """One query's tree, read level by level from one `serve`."""

    def __init__(self, d, dump, query, objects):
        self.params = {"heap_path": str(dump), "limit": 100000}
        self.params.update({"objects": [objects]} if objects else {})
        self.params.update({"keep_unreachable": True} if d.KEEP_OURS else {})
        self.d, self.dump, self.query, self.seen = d, dump, query, {}
        arguments = [query, *([objects] if objects else [])]
        out = dump.parent / "components.txt"
        d.run([str(d.BIN), "run", str(dump), *d.KEEP_OURS, *arguments], out)
        listed = out.read_text().partition("Matched:")[2].splitlines()[1:]
        tool = [" | ".join(map(shown, cells)) for cells in self.fetch([()])[()]["rows"]]
        if "\n".join(tool).splitlines() != [l for l in listed if not l.startswith("Total:")]:
            raise d.ToolError(f"run_{query} and `run` differ for {arguments}")

    def ask(self, query, **params):
        """The rows of another request on the same dump."""
        keep = {"keep_unreachable": True} if self.d.KEEP_OURS else {}
        params = {"heap_path": str(self.dump), "limit": 10**5, **keep, **params}
        reply = self.d.subprocess.run(
            [str(self.d.BIN), "serve"], capture_output=True, text=True, check=True,
            input=json.dumps({"id": 1, "method": "run_" + query, "params": params}) + "\n")
        answer = json.loads(reply.stdout.rstrip("\n").split("\n")[-1])
        if not answer.get("success") or "more" in answer["result"]:
            raise self.d.ToolError(f"run_{query} {params}: {str(answer)[:500]}")
        return [[None if cell == "Null" else next(iter(cell.values())) for cell in row]
                for row in answer["result"]["rows"]]

    def objects(self, path):
        """[address, class, shallow, retained] of what the row at a path stands for."""
        params = {key: value for key, value in self.params.items() if key != "limit"}
        return self.ask(self.query, **params, expand=list(path[:-1]), row=path[-1])

    def fetch(self, paths):
        paths = [path for path in paths if path not in self.seen]
        lines = "".join(json.dumps({"id": at, "method": "run_" + self.query,
                                    "params": {**self.params, "expand": list(path)}}) + "\n"
                        for at, path in enumerate(paths))
        reply = self.d.subprocess.run([str(self.d.BIN), "serve"], capture_output=True, text=True,
                                      check=True, input=lines)
        answers = {a["id"]: a for a in map(json.loads, filter(None, reply.stdout.split("\n"))) if "id" in a}
        for at, path in enumerate(paths):
            if not answers.get(at, {}).get("success"):
                raise self.d.ToolError(f"run_{self.query} {path}: {answers.get(at)}")
            if "more" in answers[at]["result"]:
                raise self.d.ToolError(f"run_{self.query} {path}: more rows than asked for")
            self.seen[path] = answers[at]["result"]
        return self.seen

    def rows(self, path):
        """The rows under a path, as cells by column with their `place`."""
        result = self.fetch([path])[path]
        return [{"place": at, "opens": result["has_children"][at - 1],
                 **{c["name"]: None if v == "Null" else next(iter(v.values()))
                    for c, v in zip(result["columns"], cells)}}
                for at, cells in enumerate(result["rows"], 1)]


def histogram(rows, *columns):
    return [(row["name"], *(row[column] for column in ("objects", "shallow_size", *columns)))
            for row in rows]


def share(row):
    return shown({"Share": row["retained_share"]})


def class_objects_twice(mat, ours, path, rows):
    """`rows` by class as MAT counts them. In some dumps its biggest classes have
    every class object of the bootstrap loader twice: then it counts more
    `java.lang.Class` than its own retained set has."""
    name = "java.lang.Class"
    has = sum(row[1] for row in mat["retained"] if row[0] == name)
    if not any(row[0] == name and row[1] > has for row in mat["consumers"]["by_class"]):
        return rows
    loaders = ours.ask("histogram", by_class_loader=True)
    bootstrap = next(at for at, row in enumerate(loaders, 1) if row[0] == "<bootstrap>")
    defined = {"class " + row[0]
               for row in ours.ask("histogram", by_class_loader=True, expand=[bootstrap])}
    place = next((at for at, row in enumerate(rows, 1) if row[0] == name), None)
    if place is None:
        return rows
    twice = [row for row in ours.objects((*path, place)) if row[1] in defined]
    _, objects, shallow, retained, _ = rows[place - 1]
    objects += len(twice)
    shallow += sum(row[2] for row in twice)
    retained += sum(row[3] for row in twice)
    whole = ours.rows(path)[place - 1]["retained_share"][1]
    row = (name, objects, shallow, retained, share({"retained_share": (retained, whole)}))
    return [*rows[:place - 1], row, *rows[place:]]


def least_retained(ours, path, rows):
    """The references by class with the lower bound MAT shows of what each
    class's objects retain. Ours is the whole of it."""
    addresses = [f"0x{row[0]:x}" for row in ours.objects(path)]
    least = {row[0]: row[3] for row in
             ours.ask("histogram", objects=addresses, min_retained_size=True)}
    low = [(name, objects, size, least[name]) for name, objects, size, _ in rows]
    more = [row for row, bound in zip(rows, low) if row[3] < bound[3]]
    return low if not more else [("less than the lower bound", more)]


def packages(ours, path, names=()):
    """(path of names, retained, share, top dominators) of every package row."""
    found, level = [], [(path, names)]
    while level:
        ours.fetch([path for path, _ in level])
        below = []
        for path, names in level:
            for row in ours.rows(path):
                at = (*names, row["name"])
                found.append((at, row["retained_size"], share(row), row["objects"]))
                if row["opens"]:
                    below.append(((*path, row["place"]), at))
        level = below
    return found


def diff_histogram(mat, ours):
    """MAT's rows against all of ours; it may have cut its own."""
    if len(mat) < MAT_ROWS:
        return [] if sorted(mat) == sorted(ours) else [(sorted(mat)[:8], sorted(ours)[:8])]
    left = list(ours)
    missing = []
    for row in mat:
        left.remove(row) if row in left else missing.append(row)
    least = min(row[2] for row in mat)
    return [(missing[:8], "no such rows")] if missing or any(row[2] > least for row in left) else []


def diff_duplicates(mat, rows, arrays):
    """The values many arrays hold. MAT looks at 100 arrays of each class at
    random, so where there are more, it can only find fewer than we do."""
    faults = []
    for name in ("byte", "char"):
        ours = sorted((row["objects"], row["shallow_size"]) for row in rows
                      if row["finding"] == name + "[]")
        found = sorted(row[1:] for row in mat.get(name, []))
        if arrays.get(name + "[]", 0) <= MAT_SAMPLE:
            if found != ours:
                faults.append((f"duplicate {name}[]", found, ours))
            continue
        # Each of MAT's values is one of ours, with as many arrays or more.
        left = list(ours)
        for objects, size in reversed(found):
            fits = [row for row in left if row[0] >= objects and row[1] >= size]
            if not fits:
                faults.append((f"duplicate {name}[], sampled", found, ours))
                break
            left.remove(min(fits))
    return faults


def diff_component(d, mat, ours, path):
    """Faults of one component; `path` is where our sections are."""
    sections = {row["name"]: row for row in ours.rows(path)}

    def under(*names):
        at, rows = path, sections
        for name in names:
            at = (*at, rows[name]["place"])
            rows = {row["name"]: row for row in ours.rows(at)}
        return at

    faults = []

    def same(what, expected, have):
        if expected != have:
            faults.append((what, expected, have))

    overview = sections["overview"]
    classes, loaders = re.fullmatch(r"classes: (\d+), class loaders: (\d+)", overview["finding"]).groups()
    same("details", mat["details"],
         (short(overview["shallow_size"], 1024, [" B", " KB", " MB", " GB"]), classes,
          short(overview["objects"], 1000, ["", "k", "m"]), loaders))
    retained = histogram(ours.rows(under("retained set")))
    faults += [("retained set", *fault) for fault in diff_histogram(mat["retained"], retained)]
    same("retained set total", (overview["objects"], overview["shallow_size"]),
         (sum(row[1] for row in retained), sum(row[2] for row in retained)))

    arrays = {}
    for name, objects, _ in retained:
        arrays[name] = arrays.get(name, 0) + objects
    faults += diff_duplicates(mat["duplicates"], ours.rows(under("duplicate strings")), arrays)

    listed = {None: [(row["address"], class_of_label(row["name"]), row["shallow_size"], row["retained_size"])
                     for row in ours.rows(under("top consumers", "biggest objects"))],
              "by_package": packages(ours, under("top consumers", "biggest packages"))}
    for part, name in (("by_class", "biggest classes"), ("by_class_loader", "biggest class loaders")):
        listed[part] = [((address(row["name"]) or 0) if part == "by_class_loader" else row["name"],
                         row["objects"], row["shallow_size"], row["retained_size"], share(row))
                        for row in ours.rows(under("top consumers", name))]
    listed["by_class"] = class_objects_twice(mat, ours, under("top consumers", "biggest classes"),
                                             listed["by_class"])
    for part, rows in listed.items():
        same(f"top consumers {part or 'objects'}", sorted(mat["consumers"][part], key=str)[:8],
             sorted(rows, key=str)[:8])
        same(f"number of top consumers {part or 'objects'}", len(mat["consumers"][part]), len(rows))

    leaking = []
    for strength in ("soft", "weak"):
        row = sections[f"{strength} references"]
        if mat[strength] is None:
            same(f"{strength} references", 0, row["objects"])
            continue
        at = under(row["name"])
        rows = {r["name"]: r for r in ours.rows(at)}
        same(f"{strength} counts", mat[strength]["counts"],
             (row["objects"], rows["referents by class"]["objects"]))
        for part, name, columns in (
                ("references", "references by class", ["retained_size"]),
                ("referents", "referents by class", []),
                ("only", f"kept only by {strength} references", []),
                ("strong", "referents held strongly by their references", [])):
            have = histogram(ours.rows((*at, rows[name]["place"])), *columns)
            if columns:
                have = least_retained(ours, (*at, rows[name]["place"]), have)
            faults += [(f"{strength} {part}", *fault)
                       for fault in diff_histogram(mat[strength][part], have)]
        if mat[strength]["strong"]:
            leaking.append((strength, at))
    if len(leaking) > 1:
        faults.append(("reference leak", "two strengths leak: not compared", len(leaking)))
    elif leaking:
        faults += diff_leak(mat, ours, *leaking[0])

    finalizers = sections["objects with a finalizer"]
    if mat["finalizers"] is None:
        same("finalizers", 0, finalizers["objects"] or 0)
    else:
        rows = histogram(ours.rows(under("objects with a finalizer")))
        same("finalizers", mat["finalizers"][0], finalizers["objects"])
        faults += [("finalizers", *fault) for fault in diff_histogram(mat["finalizers"][1], rows)]
    return faults


def diff_leak(mat, ours, strength, at):
    """The paths to referents that their own references hold."""
    faults = []
    rows = ours.rows(at)
    examples = [sorted({row["address"] for row in ours.rows((*at, example["place"]))})
                for example in rows if example["name"].startswith("example ")]
    if sorted(mat["examples"]) != sorted(examples):
        faults.append((f"{strength} leak examples", mat["examples"], examples))
    column, tree = mat["leak"]
    top = next(row["place"] for row in rows if row["name"] == "paths to all leaking referents")
    places = []
    for depth, name, *numbers in tree:
        places = places[:depth]
        level = ours.rows((*at, top, *places))
        found = [row for row in level
                 if (f"0x{row['address'] or 0:08X}" if column else row["name"]) == name]
        have = []
        if len(found) == 1:
            places.append(found[0]["place"])
            referents, size = re.fullmatch(r"referents: (\d+), (\d+) bytes", found[0]["finding"]).groups()
            have = [found[0]["objects"], int(referents), int(size)]
        if have != numbers:
            faults.append((f"{strength} leak paths", (depth, name, *numbers), have))
            break
    return faults


def cases(mat_classes):
    """The objects of each report asked for on this dump."""
    yield from EVERYWHERE
    for pattern in GENERATED:
        if any(re.fullmatch(pattern, name) for name in mat_classes):
            yield pattern
    for holder in HOLDERS:
        if f"Component${holder}" in mat_classes:
            yield rf"Component\${holder}"


def diff_component_report(d, dump, mat_classes):
    faults = []
    for objects in cases(mat_classes):
        command = f"component_report {objects}"
        mat = component_of_mat(mat_pages(d, dump, command))
        ours = Ours(d, dump, "component_report", objects)
        faults += [(f"{command}: {what}", *fault)
                   for what, *fault in diff_component(d, mat, ours, ())]
    return faults


def diff_component_report_top(d, dump):
    pages = mat_pages(d, dump, "component_report_top")
    starts = [at for at, page in enumerate(pages) if page[1] == "Details"]
    mat = [component_of_mat(pages[at:end]) for at, end in zip(starts, [*starts[1:], len(pages)])]
    ours = Ours(d, dump, "component_report_top", None)
    rows = ours.rows(())
    if len(mat) != len(rows):
        return [("components", len(mat), [row["name"] for row in rows])]
    return [(f"component_report_top {row['name']}: {what}", *fault)
            for part, row in zip(mat, rows)
            for what, *fault in diff_component(d, part, ours, (row["place"],))]
