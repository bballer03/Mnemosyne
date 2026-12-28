STATE: RUN
NEXT: BUILD phase=0 HARD

# Now

**Phase:** 0 Truth
**Current row:** P0-07 (group retained size is the retained set of the group)
**Next three rows:** P0-08, P0-09, P0-10
**Blocked:** none

## Last session
- P0-05 verified: shallow size of every class equals MAT on the 15 dumps that build a graph.
- Class retained size and top dominators still differ (P0-07). With sizes now equal, the small gaps (AppClassLoader 736848 in MAT, 737136 here) are a graph difference: find it there.
- `cargo test --workspace` can deadlock (P0-16, older than P0-05): run it under `timeout 500` and rerun.
- `diff.py $(dumps.py)` takes about 12 minutes; run it in the background with a timeout of at least 30 minutes.
