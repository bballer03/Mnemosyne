STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-20 (one used-heap size everywhere). Commit 4389623 holds the started work: continue from it, prove it, run the UI suite
**Next three rows:** P0-21, P0-22, P0-23 (then P0-24)
**Blocked:** none

## Last session
- P0-30 verified: all 18 dumps equal MAT; Rust suite 884 passed. UI suite not run (no output change in this step).
- Fixed two harness unit tests that 4389623 had broken (python3 -m unittest scripts/tests/test_parity_diff.py).
- The full `diff.py $(python3 scripts/parity/dumps.py)` now takes about 12 minutes; MAT's answers are cached, so later runs are shorter.
- Do not run `@gcRootPath` over many objects (P0-24): narrow with `WHERE @objectAddress = "0x..."`.
- gdb cannot attach to a running process here (ptrace_scope); start the program under gdb instead.
