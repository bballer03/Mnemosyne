#!/usr/bin/env python3
"""Build the reference dump set and print one path per line.

Usage: scripts/parity/dumps.py [--fresh]
       scripts/parity/diff.py $(scripts/parity/dumps.py)

The set is our generated dumps (needs a JDK) plus every HPROF dump that MAT
tests with, read from the sibling clone ($MAT_SOURCE, default ../mat). It goes
to target/parity-dumps, which is never committed.

garbage-cycles.hprof is written here, not by a JVM: garbage in cycles of many
shapes, for `diff.py --keep-unreachable` (which object of each becomes a root).
two-heaps.hprof holds two heaps; `diff.py --heap 2` compares the second.
leaky.hprof has a known leak. component.hprof has small components with known
waste, for the component report. duplicates.hprof has a duplicated class that
is a GC root. lists.hprof has each kind of list, queue and set. finalizers.hprof has
a finalizer thread that is stuck, with objects waiting for it. names.hprof has one of
each object MAT names by what it holds.
"""

import gzip
import os
import random
import shutil
import struct
import subprocess
import sys
from pathlib import Path

import shared_chars

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
OUT = REPO / "target/parity-dumps"
MAT_DUMPS = (
    Path(os.environ.get("MAT_SOURCE", REPO.parent / "mat"))
    / "plugins/org.eclipse.mat.tests/dumps"
)

# name -> (JVM options, "live" or "all" to keep unreachable objects)
GENERATED = {
    "generated-compressed": (["-XX:+UseCompressedOops"], "live"),
    "generated-uncompressed": (["-XX:-UseCompressedOops"], "live"),
    "generated-garbage": (["-XX:+UseCompressedOops"], "all"),
}


def generate():
    classes = OUT / "classes"
    paths = []
    for name, (options, mode) in GENERATED.items():
        path = OUT / f"{name}.hprof"
        if not path.exists():
            if not classes.exists():
                subprocess.run(["javac", "-d", str(classes), str(HERE / "DumpSet.java")], check=True)
            subprocess.run(
                ["java", "-Xmx256m", *options, "-cp", str(classes), "DumpSet", str(path), mode],
                check=True,
                stdout=sys.stderr,
            )
        paths.append(path)
    return [*paths, two_heaps(classes), text_values(classes), garbage_cycles(),
            leaky(classes), component(classes),
            duplicates(classes), lists(classes), names(classes), shared_chars_dump(),
            finalizers(classes)]


def shared_chars_dump():
    path = OUT / "shared-chars.hprof"
    if not path.exists():
        shared_chars.write(path)
    return path


def finalizers(classes):
    path = OUT / "finalizers.hprof"
    if not path.exists():
        subprocess.run(["javac", "-d", str(classes), str(HERE / "Finalizers.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-cp", str(classes), "Finalizers", str(path)],
                       check=True, stdout=sys.stderr)
    return path


def lists(classes):
    path = OUT / "lists.hprof"
    if not path.exists():
        subprocess.run(["javac", "-d", str(classes), str(HERE / "Lists.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-cp", str(classes), "Lists", str(path)],
                       check=True, stdout=sys.stderr)
    return path


def names(classes):
    """One of each object MAT names by what it holds, beyond boxes and texts."""
    path = OUT / "names.hprof"
    if not path.exists():
        subprocess.run(["javac", "-d", str(classes), str(HERE / "Names.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-cp", str(classes), "Names", str(path)],
                       check=True, stdout=sys.stderr)
    return path


def two_heaps(classes):
    """One JVM dumped twice, the records of the second appended to the first."""
    path = OUT / "two-heaps.hprof"
    if not path.exists():
        first, second = OUT / "first.hprof", OUT / "second.hprof"
        first.unlink(missing_ok=True)
        second.unlink(missing_ok=True)
        subprocess.run(["javac", "-d", str(classes), str(HERE / "TwoHeaps.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-cp", str(classes), "TwoHeaps", str(first), str(second)],
                       check=True, stdout=sys.stderr)
        records = second.read_bytes()
        # The header: a name ending in NUL, the identifier size and the time.
        path.write_bytes(first.read_bytes() + records[records.index(0) + 13:])
        first.unlink()
        second.unlink()
    return path


def text_values(classes):
    path = OUT / "text-values.hprof"
    if not path.exists():
        subprocess.run(["javac", "-d", str(classes), str(HERE / "TextValues.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-cp", str(classes), "TextValues", str(path)],
                       check=True, stdout=sys.stderr)
    return path


def leaky(classes):
    """A known leak (a static cache), a weak map whose values hold their keys and
    two lists over the same objects, for the leak queries."""
    path = OUT / "leaky.hprof"
    if not path.exists():
        subprocess.run(["javac", "-d", str(classes), str(HERE / "Leaky.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-XX:+UseSerialGC", "-cp", str(classes), "Leaky",
                        str(path)], check=True, stdout=sys.stderr)
    return path


def component(classes):
    """Small components with duplicate text, references and finalizers."""
    path = OUT / "component.hprof"
    if not path.exists():
        subprocess.run(["javac", "-d", str(classes), str(HERE / "Component.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-XX:+UseSerialGC", "-cp", str(classes), "Component",
                        str(path)], check=True, stdout=sys.stderr)
    return path


def duplicates(classes):
    """Class names defined twice or more, one of the classes a system class."""
    path = OUT / "duplicates.hprof"
    if not path.exists():
        subprocess.run(["javac", "-d", str(classes), str(HERE / "Duplicates.java")], check=True)
        subprocess.run(["java", "-Xmx256m", "-XX:+UseSerialGC", "-cp", str(classes), "Duplicates",
                        str(path)], check=True, stdout=sys.stderr)
    return path


def garbage_cycles():
    """Groups of Object[] that nothing live references, each object referenced at
    least once by its own group. Some groups have objects with many references."""
    path = OUT / "garbage-cycles.hprof"
    if path.exists():
        return path
    pick = random.Random(82)
    objects = {}
    base = 0x100000
    for group in range(260):
        size = pick.randint(2, 8) if group < 200 else pick.randint(20, 60)
        extra = pick.choice((0, 0.3, 1, 2))
        # A few objects of a group take most of the references, in and out.
        out, into = ([1 / (1 + pick.random() * size) for _ in range(size)] for _ in range(2))
        addresses = [base + 0x100 * i for i in range(size)]
        references = [(pick.choices(addresses, out)[0], target) for target in addresses]
        references += [(pick.choices(addresses, out)[0], pick.choices(addresses, into)[0])
                       for _ in range(int(size * extra))]
        for address in addresses:
            objects[address] = [target for source, target in references if source == address]
        base += 0x100 * size

    def record(tag, body):
        return struct.pack(">BII", tag, 0, len(body)) + body

    classes = {"java/lang/Object": 0x1000, "java/lang/Class": 0x1100,
               "java/lang/ClassLoader": 0x1200, "[Ljava/lang/Object;": 0x1300,
               # diff.py asks about these by name and wants ten classes with objects,
               # so each class from here on has one live instance.
               "java/lang/Thread": 0x1400, "java/lang/String": 0x1500,
               **{f"Live{n}": 0x1600 + 0x100 * n for n in range(10)}}
    head, heap = [], []
    for number, (name, address) in enumerate(classes.items(), 1):
        head.append(record(0x01, struct.pack(">I", number) + name.encode()))
        head.append(record(0x02, struct.pack(">IIII", number, address, 0, number)))
        parent = 0 if address == 0x1000 else 0x1000
        heap.append(struct.pack(">BI", 0x05, address))  # ROOT_STICKY_CLASS
        heap.append(struct.pack(">BIII5IIHHH", 0x20, address, 0, parent, *[0] * 9))
        if address >= 0x1400:
            heap.append(struct.pack(">BI", 0xFF, address + 0x1000))  # ROOT_UNKNOWN
            heap.append(struct.pack(">BIIII", 0x21, address + 0x1000, 0, address, 0))
    # The largest live objects are arrays, so that no String or Thread is among them.
    for address, length in ((0x10000, 1000), (0x20000, 900), (0x30000, 800)):
        heap.append(struct.pack(">BI", 0xFF, address))
        heap.append(struct.pack(f">BIIII{length}I", 0x22, address, 0, length, 0x1300, *[0] * length))
    in_file = list(objects)
    pick.shuffle(in_file)  # The address counts, not the place in the file.
    for address in in_file:
        targets = objects[address]
        heap.append(struct.pack(f">BIIII{len(targets)}I", 0x22, address, 0, len(targets),
                                0x1300, *targets))
    path.write_bytes(b"JAVA PROFILE 1.0.2\0" + struct.pack(">IQ", 4, 0) + b"".join(head)
                     + record(0x0C, b"".join(heap)) + record(0x2C, b""))
    return path


def unpack_mat_dumps():
    sources = sorted([*MAT_DUMPS.glob("*.hprof"), *MAT_DUMPS.glob("*.hprof.gz")])
    if not sources:
        sys.exit(f"no HPROF dumps in {MAT_DUMPS}")
    paths = []
    for source in sources:
        path = OUT / "mat" / source.name.removesuffix(".gz")
        if not path.exists():
            opener = gzip.open if source.suffix == ".gz" else open
            partial = path.with_suffix(".partial")
            with opener(source, "rb") as read, open(partial, "wb") as write:
                shutil.copyfileobj(read, write)
            partial.replace(path)
        paths.append(path)
    return paths


def main(args):
    if args == ["--fresh"]:
        shutil.rmtree(OUT, ignore_errors=True)
    elif args:
        sys.exit(__doc__)
    (OUT / "mat").mkdir(parents=True, exist_ok=True)
    for path in generate() + unpack_mat_dumps():
        print(path)


if __name__ == "__main__":
    main(sys.argv[1:])
