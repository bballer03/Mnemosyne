"""Writes a dump with `char[]` that strings share by `offset` and `count`, as
`substring` did before Java 7u6, for `waste_in_char_arrays` (P4-18). Java 9 and
later cannot make such a dump, so it is written byte by byte."""

import struct
import sys

# (length of the array, [(offset, count) of each String], also held by an Object[]).
# The comments say what is unused, for a minimum of 50.
CASES = [
    (100, [(10, 5)], False),                # one String, 95 unused: listed
    (100, [(0, 51)], False),                # 49 unused
    (101, [(0, 51)], False),                # 50 unused: listed
    (200, [(0, 10), (5, 15)], False),       # overlapping, 180 unused: listed
    (102, [(0, 26), (76, 26)], False),      # apart, 50 unused: not more than 50
    (100, [(0, 25), (25, 24)], False),      # touching, 51 unused: listed
    (103, [(0, 1)], True),                  # held by something else too
    (51, [], False),                        # no referrer, longer than 50: listed
    (50, [], False),                        # no referrer, not longer
    (49, [(0, 0)], False),                  # shorter than 50
    (60, [(0, 10), (0, 10)], False),        # the same part twice, 50 unused
    (120, [(0, 40), (5, 10)], False),       # one part inside another: listed
    (104, [(0, 60), (50, 10)], False),      # one String leaves only 44
    (105, [(100, 5), (0, 5)], False),       # apart, 95 unused: listed
]


def write(path):
    def record(tag, body):
        return struct.pack(">BII", tag, 0, len(body)) + body

    classes = {"java/lang/Object": 0x1000, "java/lang/Class": 0x1100,
               "java/lang/ClassLoader": 0x1200, "java/lang/String": 0x1300,
               "[C": 0x1400, "[Ljava/lang/Object;": 0x1500,
               # diff.py asks about threads by name and wants ten classes with
               # objects, so each class from here on has one live instance.
               "java/lang/Thread": 0x1600,
               **{f"Live{n}": 0x1700 + 0x100 * n for n in range(10)}}
    head, heap = [], []
    fields = (("value", 2), ("offset", 10), ("count", 10))
    for number, (name, _) in enumerate(fields, 100):
        head.append(record(0x01, struct.pack(">I", number) + name.encode()))
    for number, (name, address) in enumerate(classes.items(), 1):
        head.append(record(0x01, struct.pack(">I", number) + name.encode()))
        head.append(record(0x02, struct.pack(">IIII", number, address, 0, number)))
        parent = 0 if address == 0x1000 else 0x1000
        own = fields if name == "java/lang/String" else ()
        heap.append(struct.pack(">BI", 0x05, address))  # ROOT_STICKY_CLASS
        heap.append(struct.pack(">BIII5IIHHH", 0x20, address, 0, parent, *[0] * 5,
                                12 if own else 0, 0, 0, len(own)))
        heap.extend(struct.pack(">IB", at, kind) for at, (_, kind) in enumerate(own, 100))

    def root(address):
        heap.append(struct.pack(">BI", 0xFF, address))  # ROOT_UNKNOWN

    for address in classes.values():
        if address >= 0x1600:
            root(address + 0x2000)
            heap.append(struct.pack(">BIIII", 0x21, address + 0x2000, 0, address, 0))

    # One object nothing holds: MAT gives no table of unreachable objects without.
    heap.append(struct.pack(">BIIII", 0x21, 0x5000, 0, 0x1700, 0))

    string = 0x100000
    for number, (length, strings, held) in enumerate(CASES, 1):
        array = 0x10000 + 0x400 * number
        heap.append(struct.pack(">BIIIB", 0x23, array, 0, length, 5)
                    + ("x" * length).encode("utf-16-be"))
        if not strings:
            root(array)
        for offset, count in strings:
            string += 0x20
            root(string)
            heap.append(struct.pack(">BIIIIIii", 0x21, string, 0, 0x1300, 12,
                                    array, offset, count))
        if held:
            holder = array + 0x200000
            root(holder)
            heap.append(struct.pack(">BIIIII", 0x22, holder, 0, 1, 0x1500, array))
    path.write_bytes(b"JAVA PROFILE 1.0.2\0" + struct.pack(">IQ", 4, 0) + b"".join(head)
                     + record(0x0C, b"".join(heap)) + record(0x2C, b""))


if __name__ == "__main__":
    from pathlib import Path
    write(Path(sys.argv[1]))
