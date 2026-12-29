STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** none
**Next three rows:** P0-35, then the phase 0 gate
**Blocked:** none

## Fixes from the failed phase 0 gate (1st NO-GO)
4. P0-35: harness gaps (false path difference on shadowed fields, narrow checks).

## Last session
- P0-34 verified: a leak_suspect rule with no matching suspect is not available (Q21). diff.py now runs our side with min severity low.
- The generated dumps were rebuilt with new strings. `rm target/parity-dumps/generated-*.hprof target/parity-dumps/classes -r` after changing DumpSet.java.
- Draft PR #132 is open; all four CI jobs passed on 80f92b8, and the desktop session tests ran there (P0-31).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `analyze` and `leaks` with --refresh take 0.2 s on generated-garbage. There is no /usr/bin/time here.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 1 minute when MAT's answers are cached (15 minutes without).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).
