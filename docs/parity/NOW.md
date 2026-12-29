STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-23 (object diff does not add up nested retained sizes)
**Next three rows:** P0-24, P0-31, then the phase 0 gate
**Blocked:** none

## Last session
- P0-22 verified: `dominator_root_count` equals MAT on all 18 dumps; Rust 886 passed, UI suite passed. diff.py now also asks MAT for the whole dominator tree.
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `leaks` takes 8 s on generated-garbage, close to the 10 s limit.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 20 seconds when MAT's answers are cached (12 minutes without).
- Do not run `@gcRootPath` over many objects (P0-24): narrow with `WHERE @objectAddress = "0x..."`. gdb cannot attach to a running process (ptrace_scope).
