STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-16 (mnemosyne-core test binary deadlocks on some runs)
**Next three rows:** P0-17, P0-18, P0-19
**Blocked:** none

## Last session
- P0-15 verified: the class histogram equals MAT on all 18 dumps. Only top dominators (P0-17) still differs.
- `cargo test --workspace` and `-p mnemosyne-core` can both deadlock (P0-16). Run `timeout 590 cargo test -p mnemosyne-core --features test-fixtures -- --test-threads=1`, then `cargo test --workspace --exclude mnemosyne-core`.
- `diff.py $(dumps.py)` takes about 30 minutes; run it in the background with a timeout of at least 40 minutes.
