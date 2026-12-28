STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-09 (one object count everywhere)
**Next three rows:** P0-10, P0-11, P0-12
**Blocked:** none

## Last session
- P0-08 verified: GC paths match MAT on the 15 dumps with a graph; nothing is guessed any more. New row P0-19, question Q8.
- `cargo test --workspace` can deadlock (P0-16): run it under `timeout 500` and rerun.
- `diff.py $(dumps.py)` takes about 15 minutes; run it in the background with a timeout of at least 30 minutes.
