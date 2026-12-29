STATE: RUN
NEXT: BUILD phase=1 HARD

# Now

**Phase:** 1 Engine (phase 0 passed on P0-44's own proof, your answer to Q36)
**Current row:** none
**Next three rows:** P1-01 (decision note with measurements first), P1-02, P1-03
**Blocked:** none

## Last session
- All phase 1 rows now have specs (P1-17 and P1-18 added, reproduced on the release build). No code changed. Choices: Q38.
- P1-01: choose the index layout with less peak memory (CLAUDE.md). P1-05 and P1-07 need splitting when their turn comes; P1-10 may too.
- `grep` here skips files that hold NUL bytes: use `command grep -a` on analyze output.

## Gate 6
- On b112466, clean build, empty cache, fresh MAT: 18 dumps equal (432 sections; 360 with --keep-unreachable). Rust 899, session 58, harness 13/13, UI 513, clippy (stable and 1.101), fmt pass.
- New JDK 21 dump (Shenandoah, hidden classes, proxies, child loader, parked threads; target/gate6-new/Gate6.java): all sections equal, default and --keep-unreachable.
- No MAT code or text found in the branch's added lines.
- Time and peak memory, 522 MB dump: 1.7 s / 523 MB, MAT 3.1 s / 249 MB (memory is P1-01). New dump 0.1 s / 59 MB, MAT 2.9 s / 284 MB.
- Smaller findings are P1-18.

## Last session
- P0-44 fixed and verified: `analyze` text and Markdown say "Showing 12 of N top-level objects.", TOON has `total_top_level_objects`. The harness checks all three against MAT's dominator tree.
- 18 reference dumps and the gate 6 dump equal, default and --keep-unreachable (456 and 380 sections). Rust 900, session 58, harness tests, UI, clippy (stable) and fmt pass. Clippy 1.101 was not run.
- Both diff.py modes can run at the same time with `--jobs 3` each, next to the Rust tests: 7 minutes in all this time.
- Run the UI suite on its own: next to a diff.py run, QueryConsolePanel tests pass their 5 s limit and the batch fails. Alone it takes 21 s.
- The drop and gate5 dumps for extra checks are in target/gate5-new.

## Notes from gate 4
- Gate 4 on b9e865f, clean build, empty cache, fresh MAT: 18 dumps equal (342 sections; 270 with --keep-unreachable). Rust 895, harness 12/12, UI, clippy (stable and 1.101), fmt pass. Session 57 of 58.
- New JDK 21 dump (Parallel GC, no compressed class pointers, virtual threads, Unicode class names, 400-link list): 2 field values differ (P0-51), all else equal. Source: target/gate4-new/Gate4.java; the 60000-link dump for P0-50 is target/gate4-new/gate4-longchain.hprof.
- MAT's own parse crashed on the 4000 and 60000 link variants (stack overflow in its text output), so chain dumps cannot be compared at length.
- Time and peak memory: 522 MB dump 1.1 s / 522 MB, MAT 1.7 s / 228 MB (memory is P1-01). New dump 0.2 s / 83 MB, MAT 1.8 s / 286 MB.
- No MAT package names in the product code.
- A change to any output must run `cargo test --manifest-path tauri/Cargo.toml --locked -p mnemosyne-desktop-session --features test-fixtures`: the workspace tests skip it.
- A full --fresh-mat run of both modes takes about 50 minutes.
- Gate tools are in target/gate4-log/gate.sh (not committed) and target/gate-new/measure.py.
- To run CI's Clippy here: `RUSTUP_HOME=$PWD/target/rustup-ci cargo +1.101 clippy --workspace --all-targets --keep-going -- -D warnings` with its own CARGO_TARGET_DIR. Installing it also self-updated ~/.cargo/bin/rustup to 1.29.4; add `--no-self-update` next time.
- DumpSet.java changed, so delete target/parity-dumps/generated-* and classes if they are older than it.
- `ObjectGraph.reference_size` holds 4 under compressed oops.
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `analyze` and `leaks` with --refresh take 0.2 s on generated-garbage. There is no /usr/bin/time here.
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).
