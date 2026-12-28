STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-02 (class objects, statics, superclass and loader edges)
**Next three rows:** P0-05, P0-06, P0-07
**Blocked:** none

## Last session
- P0-01 verified: own fields are decoded before inherited ones; harness section "instance field values" equals MAT on 15 of 18 dumps.
- The 3 hprofagent dumps fail with an unsupported HEAP_DUMP sub-tag (noted in P0-14).
- `diff.py $(dumps.py)` now takes about 10 minutes; run it in the background, output to a file under target/.
