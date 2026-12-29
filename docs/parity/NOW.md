STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-30 (from the owner: build, run the full comparison once, mark it verified)
**After that:** P0-20 (one used-heap size everywhere)
**Unfinished:** commit 4389623 holds the started work on the next row. Continue from it
**Next three rows:** P0-21, P0-22, P0-23 (then P0-24)
**Blocked:** none

## Last session
- P0-19 verified: OQL and flame graph GC paths use the dominator tree's roots; added row P0-24.
- `diff.py $(python3 scripts/parity/dumps.py)` takes over 30 minutes; run it in the background with timeout 7200000.
- Do not run `@gcRootPath` over many objects (P0-24): narrow with `WHERE @objectAddress = "0x..."`.
- gdb cannot attach to a running process here (ptrace_scope); start the program under gdb instead.
