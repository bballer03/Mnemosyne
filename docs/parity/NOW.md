STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-17 (top dominators are the top level of the dominator tree)
**Next three rows:** P0-18, P0-19, P0-20
**Blocked:** none

## Last session
- P0-16 verified: the test deadlock was two tests taking two locks in the reverse order. `cargo test --workspace` no longer needs the workaround.
- Only the harness section "top 10 dominators" still differs from MAT (P0-17).
- `diff.py $(dumps.py)` takes 30 to 50 minutes; run it in the background with a timeout of at least 60 minutes.
- gdb cannot attach to a running process here (ptrace_scope); start the program under gdb instead.
