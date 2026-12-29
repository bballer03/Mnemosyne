STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-13 (README algorithm claims match the code)
**Next three rows:** P0-14, P0-15, P0-16
**Blocked:** none

## Last session
- P0-12 verified: unreachable objects are removed at the end of the parse; `analyze --keep-unreachable` keeps them. Fixtures that test parsing only need `keep_unreachable: true` (they have no GC roots).
- `cargo test --workspace` can deadlock (P0-16): run it under `timeout 500` and rerun.
- `diff.py $(dumps.py)` takes about 30 minutes; run it in the background with a timeout of at least 40 minutes.
