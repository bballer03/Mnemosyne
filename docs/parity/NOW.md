STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-21 (keep-unreachable option on leaks, gc-path, inspect and query)
**Next three rows:** P0-22, P0-23, P0-24
**Blocked:** none

## Last session
- P0-20 verified: 18 dumps equal MAT including used heap; Rust 884 passed, UI suite passed.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 20 seconds when MAT's answers are cached (12 minutes without).
- Do not run `@gcRootPath` over many objects (P0-24): narrow with `WHERE @objectAddress = "0x..."`. gdb cannot attach to a running process (ptrace_scope).
