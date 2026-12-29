STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** none
**Next three rows:** P0-39, P0-40, then the phase 0 gate
**Blocked:** none

## Fixes from the failed phase 0 gate (2nd NO-GO; a 3rd means STATE: WAITING)
1. ~~P0-36: collection sizes and waste~~ verified.
2. ~~P0-37: leak record counts and ids~~ verified.
3. ~~P0-38: `--by-referrer` hang~~ verified.
4. P0-39: small sizes print as 0.00 MB.
5. P0-40: a UI test batch is at its memory ceiling, so CI fails now and then (re-run passed on 643d8e1).

## Last session
- P0-38 verified: `--by-referrer` is linear and counts incoming references as MAT does (Q25); new harness section "most referenced objects", equal on 18 dumps (also keep-unreachable); Rust 890, clippy, fmt pass. No UI or format change, so the UI suite was not run.
- New row P1-16: inspect and OQL inbounds leave out the class reference and scan per object.
- DumpSet.java changed, so delete target/parity-dumps/generated-* and classes if they are older than it.
- `ObjectGraph.reference_size` holds 4 under compressed oops.
- Gate 2 on c2c084d: clean build, fresh MAT: 234/234 sections equal on 18 dumps (keep-unreachable 198/198), Rust 889, session 58, UI, clippy, fmt pass. Harness tests 10/12.
- A new OOM dump (virtual threads, blocked threads, Parallel GC) equals MAT in every section.
- Gate tools are in target/gate-log (gate.sh, not committed) and target/gate-new (Gate2.java, chm/Chm.java, measure.py).
- Draft PR #132 is open; CI passed on 80f92b8 (P0-31).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `analyze` and `leaks` with --refresh take 0.2 s on generated-garbage. There is no /usr/bin/time here.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 7 minutes when MAT's answers are cached (longer with --fresh-mat: run it in the background).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).
