"""Check of `waste_in_char_arrays` (P4-18) against MAT."""

import re

import collection_queries

NAME = "waste_in_char_arrays"
# `None` leaves the argument out: 50.
MINIMUMS = [None, 0, 1, 10, 44, 51, 1000]


def diff(d, dump):
    faults = []
    for minimum in MINIMUMS:
        option = [] if minimum is None else ["-minimumWaste", str(minimum)]
        command = " ".join([NAME, *option])
        theirs = [(int(re.search(r"@ 0x([0-9a-f]+)", row[0])[1], 16), int(row[1]), int(row[2]))
                  for row in d.csv_rows(d.mat_query(dump, command))]
        try:
            lines = d.our_rows(dump, [NAME, *option])
        except d.ToolError as error:
            # "Not available" may stand only where MAT finds nothing either.
            if "not available: no String of this dump holds a char[]" not in str(error):
                raise
            if theirs:
                faults.append((command, theirs[:3], "not available"))
            continue
        rows = [line.split(" | ") for line in lines if " | " in line]
        mine = [(int(row[0], 16), int(row[2]), int(row[3])) for row in rows]
        if sorted(theirs) != sorted(mine):
            faults.append((command, sorted(set(theirs) - set(mine))[:3],
                           sorted(set(mine) - set(theirs))[:3]))
        if mine != sorted(mine):
            faults.append((command + " order", "object order", mine[:3]))
        # A row opens to what references the array: strings only.
        for at in range(1, min(len(mine), collection_queries.SELECTED) + 1):
            under = d.our_rows(dump, [NAME, *option], expand=[at])
            other = [line for line in under if " java.lang.String " not in f" {line} "
                     and "| java.lang.String |" not in line]
            if other:
                faults.append((f"{command} under row {at}", "strings", other[:3]))
    return faults
