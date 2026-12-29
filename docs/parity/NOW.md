STATE: RUN
NEXT: GATE phase=0

# Now

**Phase:** 0 Truth
**Current row:** none
**Next three rows:** the phase 0 gate
**Blocked:** none

## Last session
- P0-31 verified: CI desktop-check now runs the session crate tests (58 pass locally). Rust 888 passed. No UI or format change.
- GATE: after opening the draft PR, check that the new desktop-check step ran and passed on GitHub (P0-31).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `leaks` takes 8 s on generated-garbage, close to the 10 s limit.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 1 minute when MAT's answers are cached (12 minutes without).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).
