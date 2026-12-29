STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-15 (histogram lists classes that have no instances)
**Next three rows:** P0-16, P0-17, P0-18
**Blocked:** none

## Last session
- P0-14 verified: every dump in the set builds a graph. Only histogram (P0-15) and top dominators (P0-17) still differ from MAT.
- `cargo test --workspace` and `-p mnemosyne-core` can both deadlock (P0-16). Run `timeout 590 cargo test -p mnemosyne-core --features test-fixtures -- --test-threads=1`, then `cargo test --workspace --exclude mnemosyne-core`.
- `diff.py $(dumps.py)` takes about 30 minutes; run it in the background with a timeout of at least 40 minutes.
