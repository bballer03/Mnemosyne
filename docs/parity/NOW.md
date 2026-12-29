STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-24 (OQL @gcRootPath finds paths longer than 32 references)
**Next three rows:** P0-31, then the phase 0 gate
**Blocked:** none

## Last session
- P0-23 verified: object diff retained bytes are retained sets; equal to MAT on all 18 dumps; Rust 887 passed. UI suite not run (no ui/, tauri/ or format change).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `leaks` takes 8 s on generated-garbage, close to the 10 s limit.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 40 seconds when MAT's answers are cached (12 minutes without).
- Do not run `@gcRootPath` over many objects (P0-24): narrow with `WHERE @objectAddress = "0x..."`. gdb cannot attach to a running process (ptrace_scope).
