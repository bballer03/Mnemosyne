STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-18 (leak, policy and thread totals do not add up nested retained sizes)
**Next three rows:** P0-19, P0-20, P0-21 (then P0-22)
**Blocked:** none

## Last session
- P0-17 verified: the harness now exits 0, every section equal to MAT on all 18 dumps.
- `diff.py $(dumps.py)` takes 30 to 50 minutes; run it in the background with a timeout of at least 60 minutes.
- gdb cannot attach to a running process here (ptrace_scope); start the program under gdb instead.
