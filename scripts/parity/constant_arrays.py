"""Check of `primitive_arrays_with_a_constant_value` (P4-15).

MAT finds nothing with this query (it compares each element with an object
number, QB8), so the answer to compare with comes from this reader of the dump
file, which shares no code with Mnemosyne.

Alone, `constant_arrays.py DUMP` prints what it reads."""

import collections
import os
import struct
import sys

NAME = "primitive_arrays_with_a_constant_value"
# The element types of the format: code to (name, bytes).
TYPES = {4: ("boolean", 1), 5: ("char", 2), 6: ("float", 4), 7: ("double", 8),
         8: ("byte", 1), 9: ("short", 2), 10: ("int", 4), 11: ("long", 8)}


def read(path, heap=1, ends=None):
    """{(class, length, bytes of the value): arrays} of one heap of a dump: the
    arrays of more than one element whose elements all have the same bits.
    `ends` takes the (length, last element) of every `int[]`."""
    data = path.read_bytes()
    at = data.index(b"\0") + 1
    ids = struct.unpack_from(">I", data, at)[0]
    at += 12
    # What follows each kind of GC root record.
    roots = {0xff: ids, 0x01: 2 * ids, 0x02: ids + 8, 0x03: ids + 8, 0x04: ids + 4,
             0x05: ids, 0x06: ids + 4, 0x07: ids, 0x08: ids + 8}
    found = collections.Counter()
    current = 1

    def number(start, width):
        return int.from_bytes(data[start:start + width], "big")

    def value_width(kind):
        return ids if kind == 2 else TYPES[kind][1]

    while at < len(data):
        tag, length = data[at], number(at + 5, 4)
        at += 9
        if tag in (0x0c, 0x1c) and current == heap:
            q, end = at, at + length
            while q < end:
                kind = data[q]
                q += 1
                if kind in roots:
                    q += roots[kind]
                elif kind == 0x20:  # class
                    q += ids * 7 + 8
                    count = number(q, 2)
                    q += 2
                    for _ in range(count):  # constant pool
                        q += 3 + value_width(data[q + 2])
                    count = number(q, 2)
                    q += 2
                    for _ in range(count):  # statics
                        q += ids + 1 + value_width(data[q + ids])
                    count = number(q, 2)
                    q += 2 + count * (ids + 1)
                elif kind == 0x21:  # instance
                    q += 2 * ids + 8 + number(q + 2 * ids + 4, 4)
                elif kind == 0x22:  # object array
                    q += 2 * ids + 8 + number(q + ids + 4, 4) * ids
                elif kind == 0x23:  # primitive array
                    count, element = number(q + ids + 4, 4), data[q + ids + 8]
                    q += ids + 9
                    name, width = TYPES[element]
                    size = count * width
                    first = data[q:q + width]
                    if count > 1 and data[q:q + size] == first * count:
                        found[(name + "[]", count, first)] += 1
                    if ends is not None and element == 10 and count:
                        last = data[q + size - width:q + size]
                        ends.add((count, int.from_bytes(last, "big", signed=True)))
                    q += size
                else:
                    raise ValueError(f"heap record {kind:#x} at {q}")
        # A heap ends with its one record, or with the end of its segments.
        if tag in (0x0c, 0x2c):
            current += 1
        at += length
    return found


def shown(name, bits):
    """A value as Mnemosyne writes it."""
    kind = name[:-2]
    if kind == "boolean":
        return "true" if bits[0] else "false"
    if kind == "char":
        code = int.from_bytes(bits, "big")
        char = chr(code)
        return char if char == " " or char.isprintable() else f"\\u{code:04x}"
    if kind in ("float", "double"):
        value = struct.unpack(">f" if kind == "float" else ">d", bits)[0]
        return value
    return str(int.from_bytes(bits, "big", signed=True))


def same_value(name, ours, theirs):
    # How a fraction is written is not the point: its bits are.
    if name[:-2] in ("float", "double"):
        pack = ">f" if name == "float[]" else ">d"
        return struct.pack(pack, float(ours)) == struct.pack(pack, theirs)
    return ours == theirs


def diff(d, dump):
    ends = set()
    wanted = read(dump, int(os.environ.get("MNEMOSYNE_HEAP_NUMBER", "1")), ends)
    faults = []
    # MAT finds an array only by chance, and what it finds need not be
    # constant: on lists.hprof an int[] that ends in the number it looks for.
    theirs = d.csv_rows(d.mat_query(dump, f"{NAME} .*\\[\\]"))
    # The reader counts every array of the file, reachable or not.
    out = dump.parent / "constant.txt"
    d.run([str(d.BIN), "run", str(dump), "--keep-unreachable", NAME], out)
    lines = out.read_text().partition("Matched:")[2].splitlines()[1:]
    mine = [(cells[0], int(cells[1]), cells[2], int(cells[3]))
            for cells in (line.split(" | ") for line in lines if " | " in line)]
    left = dict(wanted)
    for name, length, value, objects in mine:
        match = next((key for key in left if key[:2] == (name, length)
                      and same_value(name, value, shown(name, key[2]))), None)
        if match is None or left[match] != objects:
            faults.append((f"{NAME} {name} of {length}", left.get(match), (value, objects)))
        left.pop(match, None)
    if left:
        faults.append((f"{NAME} missing", sorted((k[0], k[1], n) for k, n in left.items())[:5],
                       None))

    for length, value, objects, *_ in theirs:
        held = sum(n for _, size, ours, n in mine if size == int(length) and ours == value)
        if held < int(objects) and (int(length), int(value)) not in ends:
            faults.append((f"{NAME} MAT's row of {length}", (value, objects), held))

    # As the dump is opened here: never more than the file holds, largest first,
    # and a row stands for the arrays it counts.
    reachable = [line.split(" | ") for line in d.our_rows(dump, [NAME])]
    held = collections.Counter()
    for name, length, _, objects in mine:
        held[(name, str(length))] += objects
    for row in reachable:
        held[(row[0], row[1])] -= int(row[3])
    faults += [(f"{NAME} {key}", "no more than the file holds", -n)
               for key, n in held.items() if n < 0]
    shallow = [int(row[4]) for row in reachable]
    if shallow != sorted(shallow, reverse=True):
        faults.append((f"{NAME} order", "shallow size descending", shallow[:5]))
    for at, row in enumerate(reachable[:d.collection_queries.SELECTED], 1):
        d.our_rows(dump, [NAME], row=at)
        if d.LAST.selection["objects"] != int(row[3]):
            faults.append((f"{NAME} row {at} selection", row[3], d.LAST.selection["objects"]))
    return faults


if __name__ == "__main__":
    from pathlib import Path
    found = read(Path(sys.argv[1]))
    print("arrays", sum(found.values()), "groups", len(found))
    for (name, length, bits), count in found.most_common(6):
        print(name, length, shown(name, bits), count)
