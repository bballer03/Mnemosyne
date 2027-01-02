//! P0-49: output into a pipe that nobody reads must not panic or change the
//! exit code.

use std::{
    io::{self, Write},
    process::{Command, Stdio},
};

use mnemosyne_core::hprof::test_fixtures::build_graph_fixture;
use tempfile::{tempdir, NamedTempFile};

/// The write end of a pipe whose read end is already closed.
fn closed_pipe() -> Stdio {
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    writer.into()
}

fn command(args: &[&str]) -> (Command, tempfile::TempDir) {
    let sandbox = tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mnemosyne-cli"));
    command
        .args(args)
        .current_dir(sandbox.path())
        .env("HOME", sandbox.path())
        .env("XDG_CONFIG_HOME", sandbox.path())
        .env_remove("MNEMOSYNE_CONFIG");
    (command, sandbox)
}

#[test]
fn closed_stdout_is_not_an_error() {
    let mut heap = NamedTempFile::new().unwrap();
    heap.write_all(&build_graph_fixture()).unwrap();
    let heap = heap.path().to_str().unwrap();

    for args in [
        vec!["config"],
        vec!["parse", heap],
        vec!["analyze", heap],
        vec!["analyze", heap, "--format", "json"],
        vec!["leaks", heap],
    ] {
        let (mut command, _sandbox) = command(&args);
        let output = command.stdout(closed_pipe()).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
        assert!(output.status.success(), "{args:?}: {stderr}");
    }
}

#[test]
fn closed_stderr_keeps_the_exit_code() {
    let (mut command, _sandbox) = command(&["parse", "no-such-file.hprof"]);
    let status = command.stderr(closed_pipe()).status().unwrap();

    assert_eq!(status.code(), Some(1));
}
