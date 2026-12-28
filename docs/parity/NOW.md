STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-08 (never show an invented GC path or a heuristic leak)
**Next three rows:** P0-09, P0-10, P0-11
**Blocked:** none

## Last session
- P0-07 verified: class retained size equals MAT on the 15 dumps that build a graph. New rows P0-17 (top dominators, the last retained-size difference in the harness) and P0-18.
- `cargo test --workspace` can deadlock (P0-16): run it under `timeout 500` and rerun.
- `diff.py $(dumps.py)` takes about 12 minutes; run it in the background with a timeout of at least 30 minutes.
