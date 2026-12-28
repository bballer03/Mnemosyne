STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-11 (snapshot cache invalidation)
**Next three rows:** P0-12, P0-13, P0-14
**Blocked:** none

## Last session
- P0-10 verified: every output writes Java class names; both parsers convert them once. A snapshot cache from before still holds slash names (P0-11 fixes that).
- `cargo test --workspace` can deadlock (P0-16): run it under `timeout 500` and rerun.
- `diff.py $(dumps.py)` takes about 15 minutes; run it in the background with a timeout of at least 30 minutes.
