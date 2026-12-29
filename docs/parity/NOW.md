STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-19 (OQL and flame graph GC paths use the same roots as the dominator tree)
**Next three rows:** P0-20, P0-21, P0-22 (then P0-23)
**Blocked:** none

## Last session
- P0-18 verified: thread total and `retained_size` class rules equal MAT on all 18 dumps.
- `diff.py $(python3 scripts/parity/dumps.py)` takes 30 to 50 minutes; run it in the background with a timeout of at least 60 minutes.
- gdb cannot attach to a running process here (ptrace_scope); start the program under gdb instead.
