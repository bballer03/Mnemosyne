STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-31 (CI runs the desktop session crate tests)
**Next three rows:** P0-31, then the phase 0 gate
**Blocked:** none

## Last session
- P0-24 verified: @gcRootPath has no depth limit; equal to MAT on all 18 dumps; Rust 888 passed, clippy clean. UI suite not run (no ui/, tauri/ or format change).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `leaks` takes 8 s on generated-garbage, close to the 10 s limit.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 1 minute when MAT's answers are cached (12 minutes without).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).
