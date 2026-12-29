STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth (fourth gate: NO-GO, see Q32)
**Current row:** none
**Next three rows:** P0-50, P0-51, P0-52 (then GATE)
**Blocked:** none

## Fixes from the failed gate
1. P0-50: analyze and leaks at low severity are quadratic in chain length (over 400 s on a 22 MB dump).
2. P0-51: objects with a byte[] or char[] field named `value` are shown as strings.
3. P0-52: direct dominator children are called "descendants".

## Last session
- P0-46 and P0-25 verified: the desktop chat shows a rules answer as rules, and the Desktop Tauri Check is green again. Engine code did not change.
- Screenshots work here: headless Windows Chrome at "/mnt/c/Program Files/Google/Chrome/Application/chrome.exe" can open a WSL localhost page (command shape: --headless=new --user-data-dir and --screenshot with `wslpath -w` paths); target/p046/host.py serves ui/dist with a bridge to the real MCP server.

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
- The full `diff.py $(python3 scripts/parity/dumps.py)` takes about 7 minutes when MAT's answers are cached (longer with --fresh-mat: run it in the background).
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).

## Note from the owner
Try every blocked row again with a different approach. Split a row that is too
big. If a gate failed, fix its findings first. Never weaken the proof. Remove
this note when done.
