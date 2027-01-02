#!/usr/bin/env python3
"""Temporary index files of dead processes are deleted (ledger P1-53). MAT has
no such cache, so there is nothing to compare: this checks Mnemosyne by itself.

    python3 scripts/parity/tmpfiles.py BIG SMALL

BIG should be large (1 GB), so that its index takes long enough to write to be
caught at it. A `snapshot save` of BIG is stopped in the middle of the write: a
save by another process must keep its file. It is then killed, and the next save
must delete the file. The release CLI is used ($MNEMOSYNE overrides it).
"""

import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
CLI = Path(os.environ.get("MNEMOSYNE", REPO / "target/release/mnemosyne-cli"))


def main():
    big, small = sys.argv[1:3]
    with tempfile.TemporaryDirectory(dir=REPO / "target") as cache:
        cache = Path(cache)
        env = dict(os.environ, MNEMOSYNE_SNAPSHOT_DIR=str(cache))

        def save(dump):
            subprocess.run([str(CLI), "snapshot", "save", dump], env=env,
                           check=True, stdout=subprocess.DEVNULL)

        # Not ours: a save must leave it.
        other = cache / "other.tmp"
        other.write_text("not an index")

        writer = subprocess.Popen([str(CLI), "snapshot", "save", big], env=env,
                                  stdout=subprocess.DEVNULL)
        try:
            while True:
                found = [p for p in cache.glob("*.tmp")
                         if p != other and p.stat().st_size > 0]
                if found:
                    break
                assert writer.poll() is None, "the save ended before it was caught"
                time.sleep(0.001)
            writer.send_signal(signal.SIGSTOP)
            left = found[0]
            assert left.exists(), "the write ended before the process stopped"
            print(f"stopped the writer at {left.stat().st_size} bytes")
            save(small)
            assert left.exists(), "FAILED: deleted the file of a live writer"
            print("kept while its writer lives")
        finally:
            writer.kill()
            writer.wait()
        assert left.exists()
        save(small)
        assert not left.exists(), "FAILED: the dead writer's file is still there"
        assert other.exists(), "FAILED: deleted a file that is not an index"
        print("deleted by the next save after its writer died")


main()
