STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-25 (desktop session crate compiles again)
**Next three rows:** P0-22, P0-23, P0-24
**Blocked:** none

## Last session
- P0-21 verified: 18 dumps equal MAT with and without --keep-unreachable; Rust 886 passed, UI suite passed.
- tauri/session-ops does not compile since before P0-21 (P0-25); `leaks` takes 8 s on generated-garbage, close to the 10 s limit.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 20 seconds when MAT's answers are cached (12 minutes without).
- Do not run `@gcRootPath` over many objects (P0-24): narrow with `WHERE @objectAddress = "0x..."`. gdb cannot attach to a running process (ptrace_scope).
