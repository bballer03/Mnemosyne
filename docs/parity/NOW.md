STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth (third gate: NO-GO; its fixes are being made, see Q26 and Q27)
**Current row:** none
**Next three rows:** P0-45, P0-46, P0-44
**Blocked:** none

## Fixes from the failed phase 0 gate (3rd NO-GO)
1. P0-45: diff lists record tags as classes.
2. P0-46: made-up model and confidence in rule-based insights.
3. P0-44: cut lists do not say how many rows there are.
4. P0-47: a core test fails about 1 run in 100.

## Last session
- P0-39 and P0-43 verified: no 0.00 GB or MB in `parse` or TOON; every format holds the flag reports (`render_extra_reports`, Q28). 18 dumps equal, Rust 893, harness 12/12, UI, clippy (stable and 1.101), fmt pass.
- Before that, gate 3 on ead3bda: clean build, empty cache, fresh MAT: 18 dumps equal (and with --keep-unreachable). Rust 891, session 58, harness 12/12, UI, clippy (stable and 1.101), fmt pass.
- New JDK 17 dump (Serial GC, class loaders with equal class names) equals MAT in every section. analyze 0.3 s / 130 MB, MAT 1.6 s / 241 MB.
- NO-GO is on values outside the harness (rows above). Large-dump memory stays with P1-01.
- To run CI's Clippy here: `RUSTUP_HOME=$PWD/target/rustup-ci cargo +1.101 clippy --workspace --all-targets --keep-going -- -D warnings` with its own CARGO_TARGET_DIR. Installing it also self-updated ~/.cargo/bin/rustup to 1.29.4; add `--no-self-update` next time.
- DumpSet.java changed, so delete target/parity-dumps/generated-* and classes if they are older than it.
- `ObjectGraph.reference_size` holds 4 under compressed oops.
- Gate tools are in target/gate3-log (gate.sh, not committed), target/gate3-new (Gate3.java) and target/gate-new (Gate2.java, measure.py).
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `analyze` and `leaks` with --refresh take 0.2 s on generated-garbage. There is no /usr/bin/time here.
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 7 minutes when MAT's answers are cached (longer with --fresh-mat: run it in the background).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).

## Note from the owner
Try every blocked row again with a different approach. Split a row that is too
big. If a gate failed, fix its findings first. Never weaken the proof. Remove
this note when done.
