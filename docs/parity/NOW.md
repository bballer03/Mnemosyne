STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-01 (decode instance fields in HPROF order)
**Next three rows:** P0-02, P0-05, P0-06
**Blocked:** none

## Last session
- P0-04 verified: `scripts/parity/diff.py $(scripts/parity/dumps.py)` compares 18 dumps in about 9 minutes; run it in the background, output to a file under target/.
- All 18 differ. `generated-*` dumps (DumpSet.java) hold inheritance, statics, references, two class loaders and a parked thread.
- New row P0-14: no object graph for the three hprofagent dumps.
