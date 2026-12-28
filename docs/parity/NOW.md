STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-10 (Java style class names)
**Next three rows:** P0-11, P0-12, P0-13
**Blocked:** none

## Last session
- P0-09 verified: the object count equals MAT on the 15 dumps with a graph; "not available" without one. New row P0-20, question Q9.
- `cargo test --workspace` can deadlock (P0-16): run it under `timeout 500` and rerun.
- `diff.py $(dumps.py)` takes about 15 minutes; run it in the background with a timeout of at least 30 minutes.
