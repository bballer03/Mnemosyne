STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-14 (object graph for every HPROF dump, or report the failure)
**Next three rows:** P0-15, P0-16, P0-17
**Blocked:** none

## Last session
- P0-13 verified: docs name the dominator algorithm the code runs and no longer describe fallbacks that were removed.
- `cargo test --workspace` and `-p mnemosyne-core` can both deadlock (P0-16). Run `timeout 590 cargo test -p mnemosyne-core --features test-fixtures -- --test-threads=1`, then `cargo test --workspace --exclude mnemosyne-core`.
- `diff.py $(dumps.py)` takes about 30 minutes; run it in the background with a timeout of at least 40 minutes.
