STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-12 (unreachable objects removed by default, option to keep them)
**Next three rows:** P0-13, P0-14, P0-15
**Blocked:** none

## Last session
- P0-11 verified: a snapshot written by a build with different parser or graph code is re-parsed (explicit `--snapshot`: exit 11). `core/build.rs` does the fingerprint.
- `cargo test --workspace` can deadlock (P0-16): run it under `timeout 500` and rerun.
- `diff.py $(dumps.py)` takes about 15 minutes; run it in the background with a timeout of at least 30 minutes.
