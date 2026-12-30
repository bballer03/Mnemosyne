#!/usr/bin/env python3
"""Build the reference dump set and print one path per line.

Usage: scripts/parity/dumps.py [--fresh]
       scripts/parity/diff.py $(scripts/parity/dumps.py)

The set is our generated dumps (needs a JDK) plus every HPROF dump that MAT
tests with, read from the sibling clone ($MAT_SOURCE, default ../mat). It goes
to target/parity-dumps, which is never committed.

two-heaps.hprof holds two heaps; `diff.py --heap 2` compares the second.
"""

import gzip
import os
import shutil
import subprocess
import sys
from pathlib import Path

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
    return [*paths, two_heaps(classes), text_values(classes)]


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
