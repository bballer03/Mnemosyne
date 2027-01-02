"""diff.py's check of `html-report` (P3-08): what the file holds equals what its
queries answer, the page says what its JSON does, and it loads nothing.

MAT is not asked: diff.py's other sections compare the queries with MAT.
It takes diff.py's module as `d`.
"""

import json
import re
from html.parser import HTMLParser

from consumers import shown

KINDS = ("suspects", "overview", "top_components")

# Rows of each section whose lower rows are asked for again.
EXPANDED = 12


class Page(HTMLParser):
    """The sections of a report page: its title and its tables' rows of cells."""

    def __init__(self):
        super().__init__()
        self.sections, self.cell, self.row, self.tags = [], None, None, []

    def handle_starttag(self, tag, attributes):
        self.tags.append((tag, dict(attributes)))
        if tag == "details":
            self.sections.append(["", []])
        if tag == "tr":
            self.row = []
        if tag in ("td", "h2"):
            self.cell = ""
        if tag == "th":
            self.cell = ""

    def handle_endtag(self, tag):
        if tag == "h2":
            self.sections[-1][0], self.cell = self.cell, None
        if tag in ("td", "th"):
            self.row.append((tag, self.cell))
            self.cell = None
        if tag == "tr":
            self.sections[-1][1].append(self.row)

    def handle_data(self, data):
        if self.cell is not None:
            self.cell += data


def loads(page):
    """What in the page would fetch or run something."""
    return sorted({f"<{tag} {name}>" for tag, attributes in page.tags for name in attributes
                   if name in ("src", "data", "action")
                   or (name == "href" and not attributes[name].startswith("#"))
                   or name.startswith("on")}
                  | {f"<{tag}>" for tag, _ in page.tags
                     if tag in ("script", "link", "img", "iframe", "object", "form")})


def as_written(cell):
    # A control character has no place in the page.
    text = "" if cell == "Null" else shown(cell)
    return "".join("\ufffd" if c < " " or "\x7f" <= c <= "\x9f" else c for c in text)


def expected_rows(section):
    """The rows of cells the page should have for a section of the JSON."""
    if section["not_available"] or not section["rows"]:
        return []
    columns = [column.replace("_", " ") for column in section["columns"]]
    if section["title"] == "Heap summary":
        return [[("th", name), ("td", as_written(cell))]
                for name, cell in zip(columns, section["rows"][0]["cells"]) if cell != "Null"]
    rows = [[("th", name) for name in columns]]
    for line in section["rows"]:
        cells = [line["cut"]] if "cut" in line else [as_written(c) for c in line["cells"]]
        rows.append([("td", cell) for cell in cells])
    return rows


def tree(lines):
    """The section's lines as nodes: cells, children and the cut under them."""
    top = {"children": [], "cut": None}
    path = [top]
    for line in lines:
        del path[line["depth"] + 1:]
        if "cut" in line:
            path[-1]["cut"] = line["cut"]
        else:
            node = {"cells": line["cells"], "children": [], "cut": None}
            path[-1]["children"].append(node)
            path.append(node)
    return top


def params_of(d, dump, command):
    params = {"heap_path": str(dump), "limit": 1000}
    if d.KEEP_OURS:
        params["keep_unreachable"] = True
    params.update({flag.lstrip("-"): True for flag in command[1:]})
    if command[0] == "histogram":
        params["sort"] = "shallow_size"
    return params


def ask(d, requests):
    lines = "".join(json.dumps({"id": at, "method": f"run_{query}", "params": params}) + "\n"
                    for at, (query, params) in enumerate(requests))
    reply = d.subprocess.run([str(d.BIN), "serve"], capture_output=True, text=True,
                             check=True, input=lines)
    answers = {a["id"]: a for a in map(json.loads, filter(None, reply.stdout.split("\n"))) if "id" in a}
    for at in range(len(requests)):
        if not answers.get(at, {}).get("success"):
            raise d.ToolError(f"{requests[at]}: {answers.get(at)}")
    return [answers[at]["result"] for at in range(len(requests))]


def made(d, dump, kind, *options):
    out = dump.parent / f"report-{kind}"
    d.run([str(d.BIN), "html-report", str(dump), kind, "--refresh", *d.KEEP_OURS, *options,
           "-o", str(out)], dump.parent / "report.log")
    return out.read_text()


def claims(d, dump, section, at):
    """(label, query, params, nodes, rows left out) for the section's rows and
    for those under up to EXPANDED of them. `at` is the place of a component."""
    query, top = section["query"], tree(section["rows"])
    base = params_of(d, dump, query)
    waiting = []
    if query[0] == "component_report_top":
        waiting = [([at], top["children"][0])]
    else:
        yield (section["title"], query[0], base, top["children"], section["rows_cut"])
        waiting = [([place], node) for place, node in enumerate(top["children"], 1)]
    asked = 0
    while waiting and asked < EXPANDED:
        path, node = waiting.pop(0)
        cut = node["cut"]
        if not node["children"] and not (cut and "more rows" in cut):
            continue
        asked += 1
        more = int(cut.split()[0]) if cut and "more rows" in cut else 0
        # The table's own limit can stop a level without its count.
        yield (f"{section['title']} {path}", query[0], {**base, "expand": path},
               node["children"], more)
        waiting += [(path + [place], child)
                    for place, child in enumerate(node["children"], 1)]


def diff_html_report(d, dump):
    faults, requests, wanted = [], [], []
    for kind in KINDS:
        report = json.loads(made(d, dump, kind, "--json"))
        page = Page()
        page.feed(made(d, dump, kind))
        faults += [(f"{kind}: loads", "nothing", what) for what in loads(page)]
        titles = [section["title"] for section in report["sections"]]
        if titles != [title for title, _ in page.sections]:
            faults.append((f"{kind}: sections of the page", titles,
                           [title for title, _ in page.sections]))
        for at, (section, (_, rows)) in enumerate(zip(report["sections"], page.sections), 1):
            expected = expected_rows(section)
            if rows != expected:
                first = next((i for i, (a, b) in enumerate(zip(expected, rows)) if a != b),
                             min(len(expected), len(rows)))
                faults.append((f"{kind}: {section['title']} row {first} of the page",
                               expected[first:first + 1], rows[first:first + 1]))
            if section["not_available"] or not section["rows"]:
                continue
            for label, query, params, nodes, more in claims(d, dump, section, at):
                requests.append((query, params))
                wanted.append((f"{kind}: {label}", nodes, more))
    for (label, nodes, more), answer in zip(wanted, ask(d, requests)):
        cells = [node["cells"] for node in nodes]
        if answer["rows"][:len(cells)] != cells:
            faults.append((label, str(answer["rows"][:2])[:300], str(cells[:2])[:300]))
        if answer["total_rows"] != len(cells) + more:
            faults.append((f"{label}: rows", answer["total_rows"], f"{len(cells)} + {more} cut"))
    return faults
