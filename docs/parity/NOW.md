STATE: RUN
NEXT: GATE phase=0

# Now

**Phase:** 0 Truth
**Current row:** none
**Next three rows:** the phase 0 gate (2nd attempt)
**Blocked:** none

## Last session
- P0-35 verified: diff.py compares every class's and object's retained size and every MAT root's kind. No product code changed; all equal.
- diff.py runs our side with min severity low.
- The generated dumps were rebuilt with new strings. `rm target/parity-dumps/generated-*.hprof target/parity-dumps/classes -r` after changing DumpSet.java.
- Draft PR #132 is open; all four CI jobs passed on 80f92b8, and the desktop session tests ran there (P0-31).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `analyze` and `leaks` with --refresh take 0.2 s on generated-garbage. There is no /usr/bin/time here.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 7 minutes when MAT's answers are cached (longer with --fresh-mat: run it in the background).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).
