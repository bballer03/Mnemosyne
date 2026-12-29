STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** none
**Next three rows:** P0-32, P0-33, P0-34
**Blocked:** none

## Fixes from the failed phase 0 gate (1st NO-GO)
1. P0-32: non-Latin-1 strings come back byte-swapped.
2. P0-33: strings over 1 MiB read as null.
3. P0-34: a leak_suspect policy rule passes on 0 when nothing matches.
4. P0-35: harness gaps (false path difference on shadowed fields, narrow checks).

## Last session
- Gate on 9faab9b: clean build, fresh MAT: 180/180 sections equal on 18 dumps (keep-unreachable 144/144), Rust 888, session 58, UI, clippy, fmt pass; core tests 100/100. No row sent back.
- Four new dumps (16-byte alignment, ZGC, 40 GB heap flags, with garbage) equal MAT except the P0-35 false difference.
- Draft PR #132 is open; all four CI jobs passed on 80f92b8, and the desktop session tests ran there (P0-31).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `leaks` takes 8 s on generated-garbage, close to the 10 s limit. There is no /usr/bin/time here.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 1 minute when MAT's answers are cached (15 minutes without).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).
