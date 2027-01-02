"""Check of sample_objects (P4-21) and select_objects_by_field (P4-22).

MAT's build has no sample_objects (QB12), so its samples are made from MAT's
`list_objects` of the same set, sorted by the rule of the spec."""

import re
import shlex

RECORD = r'^"?[^\n@]+? @ (0x[0-9a-f]+)[\s\S]*?,(\d+),(\d+),$'
SETS = ["java.util.HashMap", "java.lang.String"]
# The path, and for a class object its statics.
FIELDS = [
    "java.util.HashMap -field table",
    "java.util.HashMap$Node -field key.value",
    "java.lang.String -field value",
    "java.util.AbstractMap -include_subclasses -field table",
    "java.lang.Thread -include_subclasses -field name",
    "java.lang.Boolean -include_class_instance -field TRUE",
    "java.util.HashMap -field no_such_field",
]


def mat_objects(d, dump, command):
    """{address: (shallow, retained)} of MAT's object list."""
    text = d.mat_query(dump, command)
    found = {int(a, 16): (int(shallow), int(retained))
             for a, shallow, retained in re.findall(RECORD, text, re.M)}
    if not found and d.csv_rows(text):
        raise d.ToolError(f"no object read from MAT's answer to {command!r}")
    return found


def ours(d, dump, command):
    rows = [line.split(" | ") for line in d.our_rows(dump, shlex.split(command))]
    return [int(row[0], 16) for row in rows]


def diff_sample_objects(d, dump):
    faults = []
    for name in SETS:
        theirs = mat_objects(d, dump, f"list_objects {name}")
        order = sorted(theirs)
        expected = {"FIRST": order, "LAST": order}
        for at, size in enumerate(["SHALLOW", "RETAINED"]):
            expected["LARGEST_" + size] = sorted(order, key=lambda a: -theirs[a][at])
            expected["SMALLEST_" + size] = sorted(order, key=lambda a: theirs[a][at])
        for number in (7, len(order) + 1):
            for sample, objects in expected.items():
                command = f"sample_objects {name} -sample {sample} -number {number}"
                want = objects[-number:] if sample == "LAST" else objects[:number]
                # A set that fits comes back whole, in object order.
                if number >= len(order):
                    want = order
                got = ours(d, dump, command)
                if got != want:
                    faults.append((command, len(want), len(got), want[:3], got[:3]))
        command = f"sample_objects {name} -number 7"
        got = ours(d, dump, command)
        if (len(got) != min(7, len(order)) or len(set(got)) != len(got)
                or not set(got) <= set(order) or got != ours(d, dump, command)):
            faults.append((command, "not a repeatable subset", got))
    return faults


def diff_select_by_field(d, dump):
    faults = []
    for arguments in FIELDS:
        command = f"select_objects_by_field {arguments}"
        theirs = set(mat_objects(d, dump, command))
        got = ours(d, dump, command)
        if set(got) != theirs or len(got) != len(theirs):
            faults.append((command, len(theirs), len(got),
                           sorted(theirs - set(got))[:3], sorted(set(got) - theirs)[:3]))
    return faults
