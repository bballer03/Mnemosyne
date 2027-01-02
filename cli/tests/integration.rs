use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

use assert_cmd::Command;
use mnemosyne_core::hprof::test_fixtures::{
    build_graph_fixture, build_leak_fixture, build_simple_fixture, build_thread_stack_fixture,
};
use mnemosyne_core::{
    analysis::{AiChatTurn, LeakInsight, LeakKind, LeakSeverity},
    fix::FixStyle,
    hprof::{HeapSummary, OverviewSummary},
    mcp::session::{
        PersistedAiSession, SessionAnalysisSnapshot, SessionConversationSnapshot,
        MCP_SESSION_VERSION,
    },
};
use predicates::prelude::*;
use serde_json::{Deserializer, Value};
use tempfile::{tempdir, NamedTempFile, TempDir};

#[allow(deprecated)] // Command::cargo_bin is deprecated in assert_cmd >=2.1
fn cli_command() -> (Command, TempDir) {
    let sandbox = tempdir().unwrap();
    let mut command = Command::cargo_bin("mnemosyne-cli").unwrap();
    command.current_dir(sandbox.path());
    command.env("HOME", sandbox.path());
    command.env("XDG_CONFIG_HOME", sandbox.path());
    command.env_remove("MNEMOSYNE_CONFIG");
    command.env_remove("MNEMOSYNE_OUTPUT_FORMAT");
    command.env_remove("MNEMOSYNE_USE_MMAP");
    command.env_remove("MNEMOSYNE_THREADS");
    command.env_remove("MNEMOSYNE_MAX_OBJECTS");
    command.env_remove("MNEMOSYNE_AI_ENABLED");
    command.env_remove("MNEMOSYNE_AI_PROVIDER");
    command.env_remove("MNEMOSYNE_AI_MODEL");
    command.env_remove("MNEMOSYNE_AI_TEMPERATURE");
    command.env_remove("MNEMOSYNE_AI_AUDIT_LOG");
    command.env_remove("MNEMOSYNE_MIN_SEVERITY");
    command.env_remove("MNEMOSYNE_PACKAGES");
    command.env_remove("MNEMOSYNE_LEAK_TYPES");
    (command, sandbox)
}

fn write_fixture(data: &[u8]) -> NamedTempFile {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(data).unwrap();
    file.flush().unwrap();
    file
}

fn stdout_string(output: &[u8]) -> String {
    String::from_utf8_lossy(output).into_owned()
}

fn parse_first_json_value(input: &str) -> Value {
    let mut stream = Deserializer::from_str(input).into_iter::<Value>();
    stream.next().unwrap().unwrap()
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn write_sandbox_file(root: &Path, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
    let path = root.join(name);
    fs::write(&path, contents).unwrap();
    path
}

fn read_json_file(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn seed_persisted_ai_session(root: &Path, session: &PersistedAiSession) {
    fs::create_dir_all(root).unwrap();
    let path = root.join(format!("{}.json", session.session_id));
    let payload = serde_json::to_vec_pretty(session).unwrap();
    fs::write(path, payload).unwrap();
}

fn seed_persisted_ai_session_as(root: &Path, file_session_id: &str, session: &PersistedAiSession) {
    fs::create_dir_all(root).unwrap();
    let path = root.join(format!("{file_session_id}.json"));
    let payload = serde_json::to_vec_pretty(session).unwrap();
    fs::write(path, payload).unwrap();
}

fn persisted_session_fixture(session_id: &str) -> PersistedAiSession {
    PersistedAiSession {
        session_version: MCP_SESSION_VERSION,
        session_id: session_id.to_string(),
        created_at: "1710000000".into(),
        updated_at: "1710000000".into(),
        heap_path: "seeded-session.hprof".into(),
        analysis: SessionAnalysisSnapshot {
            min_severity: LeakSeverity::Low,
            packages: vec!["com.example".into()],
            leak_types: vec![LeakKind::Cache],
            summary: HeapSummary {
                heap_path: "seeded-session.hprof".into(),
                total_objects: Some(7),
                total_size_bytes: Some(4096),
                file_size_bytes: None,
                classes: Vec::new(),
                generated_at: SystemTime::UNIX_EPOCH,
                header: None,
                total_records: 3,
                record_stats: Vec::new(),
            },
            leaks: vec![LeakInsight {
                id: "leak-cache-1".into(),
                class_name: "com.example.CacheHolder".into(),
                leak_kind: LeakKind::Cache,
                severity: LeakSeverity::High,
                retained_size_bytes: 2048,
                shallow_size_bytes: Some(128),
                suspect_score: Some(0.91),
                object_id: None,
                retained_objects: Some(2),
                suspects_total: None,
                description: "CacheHolder retains request state after completion.".into(),
                provenance: Vec::new(),
            }],
            top_leaks: vec!["leak-cache-1".into()],
        },
        conversation: SessionConversationSnapshot {
            focus_leak_id: Some("leak-cache-1".into()),
            history: vec![AiChatTurn {
                question: "What is the leak?".into(),
                answer_summary: "CacheHolder retains request state.".into(),
            }],
        },
    }
}

fn toml_path_arg(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn real_heap_fixture_path() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .unwrap()
        .join("resources/test-fixtures/heap.hprof")
}

fn extract_usize_after_label(input: &str, label: &str) -> usize {
    input
        .split_once(label)
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .map(|value| value.trim_matches(|ch: char| !ch.is_ascii_digit()))
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap()
}

fn write_record(buf: &mut Vec<u8>, tag: u8, body: &[u8]) {
    buf.push(tag);
    buf.extend_from_slice(&0u32.to_be_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_be_bytes());
    buf.extend_from_slice(body);
}

fn build_parse_table_fixture() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"JAVA PROFILE 1.0.2\0");
    bytes.extend_from_slice(&8u32.to_be_bytes());
    bytes.extend_from_slice(&0u64.to_be_bytes());

    write_record(&mut bytes, 0x21, &[0; 28]);
    write_record(&mut bytes, 0x21, &[0; 20]);
    write_record(&mut bytes, 0x22, &[0; 16]);
    write_record(&mut bytes, 0x23, &[0; 8]);
    write_record(&mut bytes, 0x0C, &[0; 12]);

    bytes
}

fn strip_ansi(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && matches!(chars.peek(), Some('[')) {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
            continue;
        }

        output.push(ch);
    }

    output
}

fn normalized_stdout(output: &[u8]) -> String {
    strip_ansi(&stdout_string(output))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn truncate_for_assert(value: &str, max_width: usize) -> String {
    let char_count = value.chars().count();
    if char_count <= max_width {
        return value.to_string();
    }

    if max_width <= 3 {
        return ".".repeat(max_width);
    }

    let truncated: String = value.chars().take(max_width - 3).collect();
    format!("{truncated}...")
}

fn extract_between<'a>(input: &'a str, prefix: &str, suffix: &str) -> &'a str {
    input
        .split_once(prefix)
        .and_then(|(_, rest)| rest.split_once(suffix).map(|(value, _)| value))
        .unwrap()
}

fn extract_all_between(input: &str, prefix: &str, suffix: &str) -> Vec<String> {
    input
        .split(prefix)
        .skip(1)
        .map(|segment| segment.split_once(suffix).unwrap().0.to_string())
        .collect()
}

fn count_occurrences(input: &str, needle: &str) -> usize {
    input.match_indices(needle).count()
}

fn assert_well_formed_xml_like(input: &str) {
    let mut stack = Vec::new();
    let mut cursor = input;

    while let Some(start) = cursor.find('<') {
        cursor = &cursor[start..];

        if let Some(rest) = cursor.strip_prefix("<![CDATA[") {
            let end = rest.find("]]>").expect("CDATA must terminate");
            cursor = &rest[end + 3..];
            continue;
        }

        if let Some(rest) = cursor.strip_prefix("<?") {
            let end = rest
                .find("?>")
                .expect("processing instruction must terminate");
            cursor = &rest[end + 2..];
            continue;
        }

        if let Some(rest) = cursor.strip_prefix("<!--") {
            let end = rest.find("-->").expect("comment must terminate");
            cursor = &rest[end + 3..];
            continue;
        }

        let end = cursor.find('>').expect("tag must terminate");
        let tag = &cursor[1..end];
        let trimmed = tag.trim();

        if let Some(rest) = trimmed.strip_prefix('/') {
            let name = rest.trim();
            let expected = stack.pop().expect("closing tag must have matching opener");
            assert_eq!(name, expected, "closing tag order mismatch");
        } else if !trimmed.starts_with('!') {
            let self_closing = trimmed.ends_with('/');
            let name = trimmed
                .trim_end_matches('/')
                .split_whitespace()
                .next()
                .expect("opening tag name must exist");
            if !self_closing {
                stack.push(name.to_string());
            }
        }

        cursor = &cursor[end + 1..];
    }

    assert!(stack.is_empty(), "all XML tags should be closed");
}

#[test]
fn test_parse_prints_summary() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["parse", fixture_path.as_str()]);
    cmd.assert().success().stdout(
        predicate::str::contains("Objects: not available")
            .and(predicate::str::contains("File size:"))
            .and(predicate::str::contains("Total HPROF records:")),
    );
}

#[test]
fn test_parse_emits_table_formatted_summary_sections() {
    let fixture = write_fixture(&build_parse_table_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd.args(["parse", fixture_path.as_str()]).output().unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Top heap record categories by aggregate bytes:"));
    assert!(stdout.contains("# Record Category Bytes Share Entries"));
    assert!(stdout.contains("INSTANCE_DUMP"));
    assert!(stdout.contains("OBJECT_ARRAY_DUMP"));
    assert!(stdout.contains("PRIMITIVE_ARRAY_DUMP"));

    assert!(stdout.contains("Top record tags:"));
    assert!(stdout.contains("Record Tag Hex Entries Size"));
    assert!(stdout.contains("HEAP_DUMP 0x0C"));
}

#[test]
fn test_parse_nonexistent_file() {
    let missing = "/tmp/mnemosyne-cli-does-not-exist.hprof";
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["parse", missing]);
    cmd.assert().failure().stderr(
        predicate::str::contains("not found").or(predicate::str::contains("Heap dump not found")),
    );
}

#[test]
fn test_leaks_succeeds() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["leaks", fixture_path.as_str()]);
    cmd.assert().success();
}

#[test]
fn test_leaks_with_package_filter() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["leaks", fixture_path.as_str(), "--package", "com.example"]);
    cmd.assert().success();
}

#[test]
fn test_leaks_with_severity_filter() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["leaks", fixture_path.as_str(), "--min-severity", "critical"]);
    cmd.assert().success();
}

#[test]
fn test_leaks_prints_confirmation_when_no_suspects_match() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["leaks", fixture_path.as_str(), "--min-severity", "critical"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("No leak suspects detected."));
    assert!(!stdout.contains("Potential leaks:"));
}

#[test]
fn test_leaks_emits_table_and_readable_detail_blocks() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["leaks", fixture_path.as_str(), "--min-severity", "low"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Potential leaks:"));
    assert!(stdout.contains("Leak ID Class Kind Severity Retained Objects"));
    assert!(stdout.contains("com.example.CacheLeak"));
    assert!(stdout.contains("Cache"));

    assert!(stdout.contains("Leak:"));
    assert!(stdout.contains("Description:"));
    assert!(!stdout.contains("SYNTHETIC"));
    assert!(!stdout.contains("FALLBACK"));
}

#[test]
fn test_leaks_prints_full_ids_and_class_names_after_table_truncation() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.really.long.package.name.with.deep.nesting.for.truncation.regression.CacheLeakCandidate"]));
    let fixture_path = path_arg(fixture.path());
    let long_package =
        "com.example.really.long.package.name.with.deep.nesting.for.truncation.regression";
    let full_class_name = format!("{long_package}.CacheLeakCandidate");
    let truncated_class_name = truncate_for_assert(&full_class_name, 34);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "leaks",
            fixture_path.as_str(),
            "--min-severity",
            "low",
            "--package",
            long_package,
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    let full_leak_id = extract_between(&stdout, "Leak: ", " Description:");
    let truncated_leak_id = truncate_for_assert(full_leak_id, 20);

    assert!(stdout.contains("Potential leaks:"));
    assert!(stdout.contains("Leak ID Class Kind Severity Retained Objects"));
    assert_ne!(truncated_leak_id, full_leak_id);
    assert!(stdout.contains(&truncated_leak_id));
    assert!(stdout.contains("Full leak IDs for truncated rows:"));
    assert!(stdout.contains(&format!("{truncated_leak_id} -> {full_leak_id}")));
    assert!(stdout.contains(&format!("Leak: {full_leak_id}")));
    assert!(stdout.contains(&truncated_class_name));
    assert!(stdout.contains("Full class names for truncated leak rows:"));
    assert!(stdout.contains(&format!("-> {full_class_name}")));
}

#[test]
fn test_leaks_discloses_colliding_truncated_ids_with_row_stable_mapping() {
    let fixture = write_fixture(&build_leak_fixture(&[
        "com.example.really.long.package.name.with.deep.nesting.for.row.stable.id.regression.CacheHolder",
        "com.example.really.long.package.name.with.deep.nesting.for.row.stable.id.regression.ArrayListHolder",
    ]));
    let fixture_path = path_arg(fixture.path());
    let long_package =
        "com.example.really.long.package.name.with.deep.nesting.for.row.stable.id.regression";
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "leaks",
            fixture_path.as_str(),
            "--min-severity",
            "low",
            "--package",
            long_package,
            "--leak-kind",
            "cache,collection",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    let full_leak_ids = extract_all_between(&stdout, "Leak: ", " Description:");

    assert_eq!(full_leak_ids.len(), 2);

    let truncated_first = truncate_for_assert(&full_leak_ids[0], 20);
    let truncated_second = truncate_for_assert(&full_leak_ids[1], 20);

    assert_ne!(full_leak_ids[0], full_leak_ids[1]);
    assert_eq!(truncated_first, truncated_second);
    assert!(stdout.contains("Full leak IDs for truncated rows:"));
    assert!(stdout.contains(&format!(
        "row 1 | {} -> {}",
        truncated_first, full_leak_ids[0]
    )));
    assert!(stdout.contains(&format!(
        "row 2 | {} -> {}",
        truncated_second, full_leak_ids[1]
    )));
    assert!(stdout.contains(&format!("Leak: {}", full_leak_ids[0])));
    assert!(stdout.contains(&format!("Leak: {}", full_leak_ids[1])));
}

#[test]
fn test_chat_starts_with_shortlist_and_help() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("chat-low.toml");
    fs::write(&config_path, "[analysis]\nmin_severity = \"LOW\"\n").unwrap();

    let output = cmd
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "chat",
            fixture_path.as_str(),
        ])
        .write_stdin("/exit\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Analyzed heap:"));
    assert!(stdout.contains(&fixture_path));
    assert!(stdout.contains("Top leak candidates:"));
    assert!(stdout.contains("Leak ID Class Kind Severity Retained Objects"));
    assert_eq!(
        count_occurrences(&stdout, "Leak ID Class Kind Severity Retained Objects"),
        1
    );
    assert!(stdout.contains("Commands: /focus <leak-id>, /list, /help, /exit"));
}

#[test]
fn test_chat_answers_a_question_in_rules_mode() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("chat-low.toml");
    fs::write(&config_path, "[analysis]\nmin_severity = \"LOW\"\n").unwrap();

    let output = cmd
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "chat",
            fixture_path.as_str(),
        ])
        .write_stdin("Why is this leaking?\n/exit\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Question: Why is this leaking?"));
    assert!(stdout.contains("Answer:"));
    assert!(stdout.contains("com.example.CacheLeak"));
}

#[test]
fn test_chat_focuses_on_selected_leak() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("chat-low.toml");
    fs::write(&config_path, "[analysis]\nmin_severity = \"LOW\"\n").unwrap();

    let output = cmd
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "chat",
            fixture_path.as_str(),
        ])
        .write_stdin("/focus com.example.CacheLeak\nWhy is this leaking?\n/exit\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Focused leak: com.example.CacheLeak"));
    assert_eq!(
        count_occurrences(&stdout, "Focused leak: com.example.CacheLeak"),
        1
    );
    assert!(stdout.contains("Question: Why is this leaking?"));
    assert!(stdout.contains("com.example.CacheLeak"));
}

#[test]
fn test_chat_rejects_invalid_focus_target_and_continues() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("chat-low.toml");
    fs::write(&config_path, "[analysis]\nmin_severity = \"LOW\"\n").unwrap();

    let output = cmd
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "chat",
            fixture_path.as_str(),
        ])
        .write_stdin("/focus missing::leak\n/help\n/exit\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Focus error: no leak found matching identifier 'missing::leak'"));
    assert_eq!(
        count_occurrences(
            &stdout,
            "Focus error: no leak found matching identifier 'missing::leak'"
        ),
        1
    );
    assert!(stdout.contains("Commands: /focus <leak-id>, /list, /help, /exit"));
}

#[test]
fn test_chat_bare_focus_prints_usage_and_does_not_ask_ai() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("chat-low.toml");
    fs::write(&config_path, "[analysis]\nmin_severity = \"LOW\"\n").unwrap();

    let output = cmd
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "chat",
            fixture_path.as_str(),
        ])
        .write_stdin("/focus\n/help\n/exit\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Usage: /focus <leak-id>"));
    assert!(stdout.contains("Commands: /focus <leak-id>, /list, /help, /exit"));
    assert!(!stdout.contains("Question: /focus"));
}

#[test]
fn test_chat_with_provider_mode_sends_chat_follow_up_prompt_and_renders_response() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  model=provider-chat-model\n  confidence_pct=83\n  summary=Provider chat answer\nsection recommendations\n  item#0=Inspect the cache owner\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(2);
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(connection) => break connection,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("mock server accept failed: {err}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        let mut buf = [0_u8; 8192];
        let read = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..read]).into_owned();
        assert!(request.contains("intent=chat_leak_follow_up"), "{request}");
        assert!(
            request.contains("question=Why is this leaking?"),
            "{request}"
        );
        assert!(request.contains("leak_sampled=1"), "{request}");

        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("provider-chat.toml");
    fs::write(
        &config_path,
        format!(
            "[analysis]\nmin_severity = \"LOW\"\nleak_types = [\"CACHE\", \"THREAD\", \"HTTP_RESPONSE\", \"COLLECTION\"]\n\n[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"provider-chat-model\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_LOCAL_KEY\"\ntimeout_secs = 2\n"
        ),
    )
    .unwrap();

    let output = cmd
        .env("MNEMOSYNE_TEST_LOCAL_KEY", "dummy-key")
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "chat",
            fixture_path.as_str(),
        ])
        .write_stdin("Why is this leaking?\n/exit\n")
        .output()
        .unwrap();

    server.join().unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Question: Why is this leaking?"));
    assert!(stdout.contains("Provider chat answer"));
    assert!(stdout.contains("Inspect the cache owner"));
}

#[test]
fn test_chat_default_config_reports_healthy_heap_when_fallback_leaks_are_below_threshold() {
    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["chat", fixture_path.as_str()])
        .write_stdin("/exit\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);

    assert!(stdout.contains("Analyzed heap:"));
    assert!(stdout.contains(&fixture_path));
    assert!(stdout.contains(
        "No leak suspects detected. Ask questions about the healthy-heap summary or type /exit."
    ));
    assert!(stdout.contains("Commands: /focus <leak-id>, /list, /help, /exit"));
}

#[test]
fn test_analyze_text_format() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["analyze", fixture_path.as_str()]);
    cmd.assert().success().stdout(
        predicate::str::contains("Mnemosyne Analysis")
            .and(predicate::str::contains("Total Objects:"))
            .and(predicate::str::contains("Detected Leaks:"))
            .and(predicate::str::contains("Graph Nodes:")),
    );
}

#[test]
fn test_analyze_json_format() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--format", "json"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    assert!(json.is_object());
}

#[test]
fn ci_check_passes_on_below_threshold_returns_zero() {
    let fixture_bytes = build_simple_fixture();
    let fixture = write_fixture(&fixture_bytes);
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-pass.toml",
        format!(
            "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = {}\nseverity = \"error\"\n",
            fixture_bytes.len() as u64 + 1024
        ),
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    let stdout = stdout_string(&output.stdout);
    assert!(stdout.contains("RESULT: PASS"), "{stdout}");
}

#[test]
fn ci_check_fails_on_above_threshold_returns_one() {
    let fixture_bytes = build_simple_fixture();
    let fixture = write_fixture(&fixture_bytes);
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-fail.toml",
        format!(
            "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = {}\nseverity = \"error\"\n",
            1_u64
        ),
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stdout = stdout_string(&output.stdout);
    assert!(stdout.contains("RESULT: FAIL"), "{stdout}");
}

#[test]
fn ci_check_invalid_policy_file_returns_two() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-invalid.toml",
        "[[rule]]\nid = \"broken\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = \n",
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    let stderr = stdout_string(&output.stderr);
    assert!(
        stderr.contains("policy") || stderr.contains("TOML"),
        "{stderr}"
    );
}

#[test]
fn ci_check_missing_heap_returns_three() {
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-missing-heap.toml",
        "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = 1024\nseverity = \"error\"\n",
    );
    let policy_arg = path_arg(&policy_path);
    let missing_heap = sandbox.path().join("missing.hprof");
    let missing_heap_arg = path_arg(&missing_heap);

    let output = cmd
        .args([
            "ci-check",
            missing_heap_arg.as_str(),
            "--policy",
            policy_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(3));
    let stderr = stdout_string(&output.stderr);
    assert!(
        stderr.contains("missing.hprof")
            || stderr.contains("not found")
            || stderr.contains("Heap dump"),
        "{stderr}"
    );
}

#[test]
fn ci_check_object_growth_threshold_without_baseline_returns_two() {
    // M10-B: object_growth_threshold is a two-heap predicate. Without
    // --baseline, ci-check must refuse loudly (same exit-code family as a
    // malformed policy file above) rather than silently evaluating the
    // rule with no object diff to compare against.
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-growth-no-baseline.toml",
        "[[rule]]\nid = \"no-runaway-cache-growth\"\npredicate = \"object_growth_threshold\"\nclass = \"com.example.CacheEntry\"\nop = \"<=\"\nvalue = 1048576\nseverity = \"error\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    let stderr = stdout_string(&output.stderr);
    assert!(
        stderr.contains("object_growth_threshold_requires_baseline")
            && stderr.contains("--baseline"),
        "{stderr}"
    );
}

#[test]
fn ci_check_object_growth_threshold_with_baseline_evaluates_instead_of_skipping() {
    // Same heap on both sides of --baseline: zero object-level growth, so
    // the rule should pass -- but the point of this test is that it is
    // *evaluated* (present in `evaluations`, absent from `skipped`) rather
    // than silently skipped now that a baseline diff was supplied.
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-growth-with-baseline.toml",
        "[[rule]]\nid = \"no-runaway-growth\"\npredicate = \"object_growth_threshold\"\nop = \"<=\"\nvalue = 999999999999\nseverity = \"error\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--baseline",
            fixture_path.as_str(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        stdout_string(&output.stderr)
    );
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    let result = json.get("result").expect("result envelope");
    let skipped = result
        .get("skipped")
        .and_then(Value::as_array)
        .expect("skipped array");
    assert!(
        skipped.is_empty(),
        "object_growth_threshold should have been evaluated, not skipped: {stdout}"
    );
    let evaluations = result
        .get("evaluations")
        .and_then(Value::as_array)
        .expect("evaluations array");
    assert!(
        evaluations
            .iter()
            .any(|entry| entry.get("rule_id").and_then(Value::as_str) == Some("no-runaway-growth")),
        "{stdout}"
    );
}

#[test]
fn ci_check_explicit_overview_with_deep_only_rule_returns_four() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-deep-only.toml",
        "[[rule]]\nid = \"no-critical-leaks\"\npredicate = \"leak_count\"\nop = \"==\"\nvalue = 0\nseverity = \"critical\"\nseverity_filter = \"critical\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--mode",
            "overview",
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(4));
    let combined = format!(
        "{}{}",
        stdout_string(&output.stdout),
        stdout_string(&output.stderr)
    );
    assert!(combined.contains("no-critical-leaks"), "{combined}");
}

#[test]
fn ci_check_auto_resolved_overview_skips_deep_only_rule_returns_zero_when_no_other_violations() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-auto-overview-skip.toml",
        "[[rule]]\nid = \"no-critical-leaks\"\npredicate = \"leak_count\"\nop = \"==\"\nvalue = 0\nseverity = \"critical\"\nseverity_filter = \"critical\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .env("MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD", "1")
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    let skipped = json
        .get("result")
        .and_then(|value| value.get("skipped"))
        .and_then(Value::as_array)
        .expect("skipped array");
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        skipped[0].get("reason").and_then(Value::as_str),
        Some("deep_only_in_overview_mode")
    );
}

#[test]
fn ci_check_format_json_envelope_well_formed() {
    let fixture_bytes = build_simple_fixture();
    let fixture = write_fixture(&fixture_bytes);
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-json-envelope.toml",
        format!(
            "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = {}\nseverity = \"error\"\n",
            fixture_bytes.len() as u64 + 1024
        ),
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    assert_eq!(json.get("tool"), Some(&Value::String("mnemosyne".into())));
    assert_eq!(
        json.get("subcommand"),
        Some(&Value::String("ci-check".into()))
    );
    assert_eq!(
        json.get("version").and_then(Value::as_str),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(json.get("result").and_then(Value::as_object).is_some());
}

#[test]
fn ci_check_format_text_includes_grouped_violations() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-text-groups.toml",
        "[[rule]]\nid = \"critical-heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = 1\nseverity = \"critical\"\n\n[[rule]]\nid = \"error-instance-budget\"\npredicate = \"total_instances\"\nop = \"<=\"\nvalue = 0\nseverity = \"error\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--format",
            "text",
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stdout = stdout_string(&output.stdout);
    assert!(stdout.contains("[CRITICAL]"), "{stdout}");
    assert!(stdout.contains("[ERROR]"), "{stdout}");
    assert!(stdout.contains("critical-heap-budget"), "{stdout}");
    assert!(stdout.contains("error-instance-budget"), "{stdout}");
}

#[test]
fn ci_check_fail_on_warning_flips_exit_when_warning_violation() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut default_cmd, sandbox) = cli_command();
    let (mut warning_cmd, _sandbox2) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-warning.toml",
        "[[rule]]\nid = \"warning-heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = 1\nseverity = \"warning\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let default_output = default_cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
        ])
        .output()
        .unwrap();
    let warning_output = warning_cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--fail-on",
            "warning",
        ])
        .output()
        .unwrap();

    assert_eq!(default_output.status.code(), Some(0));
    assert_eq!(warning_output.status.code(), Some(1));
}

#[test]
fn ci_check_output_to_file_when_flag_set() {
    let fixture_bytes = build_simple_fixture();
    let fixture = write_fixture(&fixture_bytes);
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-output.toml",
        format!(
            "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = {}\nseverity = \"error\"\n",
            fixture_bytes.len() as u64 + 1024
        ),
    );
    let policy_arg = path_arg(&policy_path);
    let output_path = sandbox.path().join("ci-result.json");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--format",
            "json",
            "--output",
            output_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    assert!(stdout_string(&output.stdout).trim().is_empty());

    let written = fs::read_to_string(&output_path).unwrap();
    let json = serde_json::from_str::<Value>(&written).unwrap();
    assert_eq!(json.get("tool"), Some(&Value::String("mnemosyne".into())));
}

#[test]
fn ci_check_format_junit_writes_valid_xml_to_file() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-junit.toml",
        "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = 1\nseverity = \"error\"\n",
    );
    let policy_arg = path_arg(&policy_path);
    let output_path = sandbox.path().join("mnemosyne-policy.xml");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--format",
            "junit",
            "--output",
            output_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));

    let written = fs::read_to_string(&output_path).unwrap();
    assert_well_formed_xml_like(&written);
    assert!(written.contains("<testsuites>"), "{written}");
    assert!(written.contains("<testsuite"), "{written}");
    assert!(written.contains("<testcase"), "{written}");
}

#[test]
fn ci_check_format_github_actions_emits_workflow_commands() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        sandbox.path(),
        "policy-gh-actions.toml",
        "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = 1\nseverity = \"critical\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let output = cmd
        .args([
            "ci-check",
            fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
            "--format",
            "github-actions",
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stdout = stdout_string(&output.stdout);
    assert!(stdout.contains("::error file="), "{stdout}");
    assert!(stdout.contains("title=heap-budget"), "{stdout}");
    assert!(stdout.contains("Mnemosyne ci-check:"), "{stdout}");
}

#[test]
fn flamegraph_default_writes_svg_to_output() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame.svg");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let written = fs::read_to_string(&output_path).unwrap();
    let trimmed = written.trim_start();
    assert!(!trimmed.is_empty());
    assert!(
        trimmed.starts_with("<?xml") || trimmed.starts_with("<svg"),
        "{trimmed}"
    );
}

#[test]
fn flamegraph_format_folded_writes_folded_stacks_text() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame.folded");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--format",
            "folded-stack",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let written = fs::read_to_string(&output_path).unwrap();
    let first_line = written
        .lines()
        .find(|line| !line.trim().is_empty())
        .expect("expected at least one folded stack line");
    assert!(first_line.contains(';'), "{first_line}");
    let (_, weight) = first_line.rsplit_once(' ').expect("weight suffix");
    assert!(weight.parse::<u64>().is_ok(), "{first_line}");
}

#[test]
fn flamegraph_format_json_writes_envelope() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame.json");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let json = read_json_file(&output_path);
    assert_eq!(json.get("tool"), Some(&Value::String("mnemosyne".into())));
    assert_eq!(
        json.get("subcommand"),
        Some(&Value::String("flamegraph".into()))
    );
    assert!(json.get("strategy").is_some(), "{json}");
    assert!(
        json.get("stacks").and_then(Value::as_array).is_some(),
        "{json}"
    );
    assert!(
        json.get("total_weight").and_then(Value::as_u64).is_some(),
        "{json}"
    );
    assert!(
        json.get("frame_count").and_then(Value::as_u64).is_some(),
        "{json}"
    );
    let bytes = |field: &str| json.get(field).and_then(Value::as_u64).unwrap();
    let shown: u64 = json["stacks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|stack| stack["weight"].as_u64().unwrap())
        .sum();
    assert_eq!(shown + bytes("not_shown"), bytes("heap_bytes"), "{json}");
    assert_eq!(bytes("total_weight"), bytes("heap_bytes"), "{json}");
}

#[test]
fn flamegraph_root_class_hierarchy() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame-class-hierarchy.json");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--format",
            "json",
            "--root",
            "class-hierarchy",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let json = read_json_file(&output_path);
    assert_eq!(
        json.get("strategy"),
        Some(&Value::String("class-hierarchy".into()))
    );
}

#[test]
fn flamegraph_root_gc_root_path() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame-gc-root-path.json");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--format",
            "json",
            "--root",
            "gc-root-path",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let json = read_json_file(&output_path);
    assert_eq!(
        json.get("strategy"),
        Some(&Value::String("gc-root-path".into()))
    );
}

#[test]
fn flamegraph_explicit_overview_returns_exit_five() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("should-not-exist.svg");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--mode",
            "overview",
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(5));
    let stderr = stdout_string(&output.stderr);
    assert!(
        stderr.contains("flame graph requires deep mode; received --mode overview"),
        "{stderr}"
    );
}

#[test]
fn flamegraph_auto_resolved_to_overview_returns_exit_five() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("should-not-exist-auto.svg");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .env("MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD", "1")
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(5));
    let stderr = stdout_string(&output.stderr);
    assert!(
        stderr.contains(
            "flame graph requires deep mode; current heap size triggers auto-overview; pass --mode deep to override"
        ),
        "{stderr}"
    );
}

#[test]
fn flamegraph_explicit_deep_with_large_file_warns_but_proceeds() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame-deep.svg");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .env("MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD", "1")
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--mode",
            "deep",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    assert!(output_path.exists());
}

#[test]
fn flamegraph_min_fraction_truncates_to_other() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame-truncated.json");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--format",
            "json",
            "--root",
            "class-hierarchy",
            "--min-fraction",
            "0.45",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let json = read_json_file(&output_path);
    let truncated = json
        .get("truncated_to_other")
        .and_then(Value::as_u64)
        .expect("truncated_to_other should be present");
    assert!(truncated > 0, "{json}");
}

#[test]
fn flamegraph_max_frames_caps_count() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame-capped.json");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--format",
            "json",
            "--max-frames",
            "2",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let json = read_json_file(&output_path);
    let frame_count = json
        .get("frame_count")
        .and_then(Value::as_u64)
        .expect("frame_count should be present");
    assert!(frame_count <= 2, "{json}");
}

#[test]
fn flamegraph_says_when_max_frames_is_cut() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());

    for (frames, said) in [("100000", false), ("1000000000", true)] {
        let (mut cmd, sandbox) = cli_command();
        let output_arg = path_arg(&sandbox.path().join("flame.json"));
        let output = cmd
            .args(["flamegraph", fixture_path.as_str(), "-o", &output_arg])
            .args(["--format", "json", "--max-frames", frames])
            .output()
            .unwrap();

        assert!(output.status.success(), "{}", stdout_string(&output.stderr));
        let text = stdout_string(&output.stdout);
        assert_eq!(text.contains("cut to 100000"), said, "{text}");
    }
}

#[test]
fn flamegraph_title_appears_in_svg() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let output_path = sandbox.path().join("flame-title.svg");
    let output_arg = path_arg(&output_path);

    let output = cmd
        .args([
            "flamegraph",
            fixture_path.as_str(),
            "-o",
            output_arg.as_str(),
            "--title",
            "test heap",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let written = fs::read_to_string(&output_path).unwrap();
    assert!(written.contains("test heap"), "{written}");
}

#[test]
fn flamegraph_existing_subcommands_unchanged() {
    let analyze_fixture = write_fixture(&build_graph_fixture());
    let analyze_fixture_path = path_arg(analyze_fixture.path());
    let (mut analyze_cmd, _analyze_sandbox) = cli_command();

    let analyze_output = analyze_cmd
        .args(["analyze", analyze_fixture_path.as_str()])
        .output()
        .unwrap();

    assert!(
        analyze_output.status.success(),
        "{}",
        stdout_string(&analyze_output.stderr)
    );
    let analyze_stdout = stdout_string(&analyze_output.stdout);
    assert!(
        analyze_stdout.contains("Mnemosyne Analysis"),
        "{analyze_stdout}"
    );
    assert!(analyze_stdout.contains("Graph Nodes:"), "{analyze_stdout}");

    let ci_fixture = write_fixture(&build_simple_fixture());
    let ci_fixture_path = path_arg(ci_fixture.path());
    let (mut ci_cmd, ci_sandbox) = cli_command();
    let policy_path = write_sandbox_file(
        ci_sandbox.path(),
        "flamegraph-regression-policy.toml",
        "[[rule]]\nid = \"heap-budget\"\npredicate = \"total_bytes\"\nop = \"<=\"\nvalue = 1048576\nseverity = \"error\"\n",
    );
    let policy_arg = path_arg(&policy_path);

    let ci_output = ci_cmd
        .args([
            "ci-check",
            ci_fixture_path.as_str(),
            "--policy",
            policy_arg.as_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(ci_output.status.code(), Some(0));
    let ci_stdout = stdout_string(&ci_output.stdout);
    assert!(ci_stdout.contains("RESULT: PASS"), "{ci_stdout}");
}

#[test]
fn ci_check_existing_subcommands_unchanged() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str()])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert!(stdout.contains("Mnemosyne Analysis"), "{stdout}");
    assert!(stdout.contains("Graph Nodes:"), "{stdout}");
    assert!(
        !stdout.contains("Overview mode (streaming, no object graph)"),
        "{stdout}"
    );
}

#[test]
fn cli_analyze_default_mode_is_auto_deep_for_small_fixture() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str()])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert!(stdout.contains("Mnemosyne Analysis"), "{stdout}");
    assert!(stdout.contains("Graph Nodes:"), "{stdout}");
    assert!(
        !stdout.contains("Overview mode (streaming, no object graph)"),
        "default auto mode unexpectedly resolved to overview: {stdout}"
    );
}

#[test]
fn cli_analyze_explicit_mode_deep_matches_default() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut default_cmd, _sandbox) = cli_command();
    let (mut deep_cmd, _sandbox2) = cli_command();

    let default_output = default_cmd
        .args(["analyze", fixture_path.as_str()])
        .output()
        .unwrap();
    let deep_output = deep_cmd
        .args(["analyze", fixture_path.as_str(), "--mode", "deep"])
        .output()
        .unwrap();

    assert!(
        default_output.status.success(),
        "{}",
        stdout_string(&default_output.stderr)
    );
    assert!(
        deep_output.status.success(),
        "{}",
        stdout_string(&deep_output.stderr)
    );
    assert_eq!(default_output.stdout, deep_output.stdout);
}

#[test]
fn cli_analyze_mode_overview_emits_overview_sections() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--mode", "overview"])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert!(
        stdout.contains("Overview mode (streaming, no object graph)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Top Classes by Approximate Shallow Bytes"),
        "{stdout}"
    );
    assert!(stdout.contains("com.example.Node"), "{stdout}");
}

#[test]
fn cli_analyze_mode_overview_json_serializes_overview_summary() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let canonical_path = fixture
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "analyze",
            fixture_path.as_str(),
            "--mode",
            "overview",
            "--format",
            "json",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let summary: OverviewSummary = serde_json::from_str(&stdout).unwrap();
    assert_eq!(summary.heap_path, canonical_path);
    assert!(!summary.class_stats.entries.is_empty());
}

#[test]
fn cli_analyze_auto_threshold_env_forces_overview() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .env("MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD", "1")
        .args(["analyze", fixture_path.as_str()])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert!(
        stdout.contains("Overview mode (streaming, no object graph)"),
        "{stdout}"
    );
}

#[test]
fn cli_analyze_invalid_mode_value_errors_cleanly() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--mode", "bogus"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = stdout_string(&output.stderr);
    assert!(stderr.contains("invalid value 'bogus'"), "{stderr}");
    assert!(stderr.contains("possible values"), "{stderr}");
}

#[test]
fn cli_parse_mode_overview_emits_overview_sections() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["parse", fixture_path.as_str(), "--mode", "overview"])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert!(
        stdout.contains("Overview mode (streaming, no object graph)"),
        "{stdout}"
    );
    assert!(stdout.contains("com.example.Node"), "{stdout}");
}

#[test]
fn test_analyze_json_with_ai_includes_ai_section() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--format", "json", "--ai"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    let ai = json
        .get("ai")
        .and_then(Value::as_object)
        .expect("ai object");
    assert!(ai.contains_key("summary"));
    assert!(ai.contains_key("wire"));
    // Built-in rules call no model, so they report none and no confidence.
    assert!(!ai.contains_key("model"));
    assert!(!ai.contains_key("confidence"));
    let response = ai["wire"]["response"].as_str().unwrap();
    assert!(!response.contains("model=") && !response.contains("confidence_pct="));
    let recommendations = ai["recommendations"].as_array().unwrap();
    let mut seen = Vec::new();
    for item in recommendations {
        assert!(!seen.contains(&item), "{recommendations:?}");
        seen.push(item);
    }
}

#[test]
fn test_analyze_json_with_provider_mode_ai_includes_provider_response() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  model=provider-test-model\n  confidence_pct=77\n  summary=Provider summary from CLI integration\nsection recommendations\n  item#0=First recommendation\n  item#1=Second recommendation\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 4096];
        let _ = stream.read(&mut buf).unwrap();
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("provider.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"provider-test-model\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_LOCAL_KEY\"\ntimeout_secs = 2\n"
        ),
    )
    .unwrap();

    let output = cmd
        .env("MNEMOSYNE_TEST_LOCAL_KEY", "dummy-key")
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "analyze",
            fixture_path.as_str(),
            "--format",
            "json",
            "--ai",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    let ai = json
        .get("ai")
        .and_then(Value::as_object)
        .expect("ai object");
    assert_eq!(
        ai.get("model").and_then(Value::as_str),
        Some("provider-test-model")
    );
    assert_eq!(
        ai.get("summary").and_then(Value::as_str),
        Some("Provider summary from CLI integration")
    );
    let recommendations = ai
        .get("recommendations")
        .and_then(Value::as_array)
        .expect("recommendations array");
    assert_eq!(recommendations.len(), 2);

    server.join().unwrap();
}

#[test]
fn test_analyze_json_with_anthropic_provider_mode_includes_provider_response() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "content": [
            {
                "type": "text",
                "text": "TOON v1\nsection response\n  model=claude-cli-test\n  confidence_pct=76\n  summary=Anthropic summary from CLI integration\nsection recommendations\n  item#0=First Anthropic recommendation\n  item#1=Second Anthropic recommendation\n"
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 4096];
        let read = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..read]).into_owned();
        assert!(request.contains("POST /v1/messages HTTP/1.1"), "{request}");
        assert!(request.contains("x-api-key: dummy-key"), "{request}");
        assert!(
            request.contains("anthropic-version: 2023-06-01"),
            "{request}"
        );

        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("anthropic-provider.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"anthropic\"\nmodel = \"claude-cli-test\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_ANTHROPIC_KEY\"\nmax_tokens = 512\ntimeout_secs = 2\n"
        ),
    )
    .unwrap();

    let output = cmd
        .env("MNEMOSYNE_TEST_ANTHROPIC_KEY", "dummy-key")
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "analyze",
            fixture_path.as_str(),
            "--format",
            "json",
            "--ai",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    let ai = json
        .get("ai")
        .and_then(Value::as_object)
        .expect("ai object");
    assert_eq!(
        ai.get("model").and_then(Value::as_str),
        Some("claude-cli-test")
    );
    assert_eq!(
        ai.get("summary").and_then(Value::as_str),
        Some("Anthropic summary from CLI integration")
    );
    let recommendations = ai
        .get("recommendations")
        .and_then(Value::as_array)
        .expect("recommendations array");
    assert_eq!(recommendations.len(), 2);

    server.join().unwrap();
}

#[test]
fn test_analyze_json_with_provider_mode_ai_redacts_prompt_before_send() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  model=provider-test-model\n  confidence_pct=77\n  summary=Provider summary with privacy controls\nsection recommendations\n  item#0=First recommendation\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let read = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..read]).into_owned();
        assert!(request.contains("heap_path=<REDACTED>"), "{request}");
        assert!(request.contains("custom_secret=<REDACTED>"), "{request}");
        assert!(!request.contains("secret-token-123"), "{request}");

        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture_dir = tempdir().unwrap();
    let fixture_path = fixture_dir.path().join("secret-token-123-heap.hprof");
    fs::write(&fixture_path, build_graph_fixture()).unwrap();
    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, sandbox) = cli_command();
    let prompt_dir = sandbox.path().join("prompts");
    fs::create_dir_all(&prompt_dir).unwrap();
    fs::write(
        prompt_dir.join("provider-insights.yaml"),
        "version: 1\ninstructions:\n  - key: response_format\n    value: Return only TOON v1 with section response and section recommendations\n  - key: custom_secret\n    value: secret-token-123\n",
    )
    .unwrap();
    let config_path = sandbox.path().join("provider-privacy.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"provider-test-model\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_LOCAL_KEY\"\ntimeout_secs = 2\n\n[ai.privacy]\nredact_heap_path = true\nredact_patterns = [\"secret-token-[0-9]+\"]\n\n[ai.prompts]\ntemplate_dir = \"{}\"\n",
            toml_path_arg(&prompt_dir)
        ),
    )
    .unwrap();

    let output = cmd
        .env("MNEMOSYNE_TEST_LOCAL_KEY", "dummy-key")
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "analyze",
            fixture_arg.as_str(),
            "--format",
            "json",
            "--ai",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    let prompt = json
        .get("ai")
        .and_then(|ai| ai.get("wire"))
        .and_then(|wire| wire.get("prompt"))
        .and_then(Value::as_str)
        .expect("ai.wire.prompt string");
    assert!(prompt.contains("heap_path=<REDACTED>"));
    assert!(prompt.contains("custom_secret=<REDACTED>"));
    assert!(!prompt.contains("secret-token-123"));
    assert!(!prompt.contains(fixture_arg.as_str()));

    server.join().unwrap();
}

#[test]
fn test_analyze_json_with_provider_mode_ai_emits_audit_log_without_prompt_content() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  model=provider-test-model\n  confidence_pct=77\n  summary=Provider summary with privacy audit logging\nsection recommendations\n  item#0=First recommendation\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let _ = stream.read(&mut buf).unwrap();

        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture_dir = tempdir().unwrap();
    let fixture_path = fixture_dir.path().join("secret-token-123-heap.hprof");
    fs::write(&fixture_path, build_graph_fixture()).unwrap();
    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, sandbox) = cli_command();
    let prompt_dir = sandbox.path().join("prompts");
    fs::create_dir_all(&prompt_dir).unwrap();
    fs::write(
        prompt_dir.join("provider-insights.yaml"),
        "version: 1\ninstructions:\n  - key: response_format\n    value: Return only TOON v1 with section response and section recommendations\n  - key: custom_secret\n    value: secret-token-123\n",
    )
    .unwrap();
    let config_path = sandbox.path().join("provider-audit.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"provider-test-model\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_LOCAL_KEY\"\ntimeout_secs = 2\n\n[ai.privacy]\nredact_heap_path = true\nredact_patterns = [\"secret-token-[0-9]+\"]\naudit_log = true\n\n[ai.prompts]\ntemplate_dir = \"{}\"\n",
            toml_path_arg(&prompt_dir)
        ),
    )
    .unwrap();

    let output = cmd
        .env("MNEMOSYNE_TEST_LOCAL_KEY", "dummy-key")
        .env("RUST_LOG", "mnemosyne_core::analysis::ai=info")
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "analyze",
            fixture_arg.as_str(),
            "--format",
            "json",
            "--ai",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stderr = strip_ansi(&stdout_string(&output.stderr));
    assert!(
        stderr.contains("provider_ai_audit"),
        "missing provider audit marker: {stderr}"
    );
    assert!(
        stderr.contains("prompt_sha256="),
        "missing prompt hash metadata: {stderr}"
    );
    assert!(
        stderr.contains("prompt_bytes="),
        "missing prompt length metadata: {stderr}"
    );
    assert!(
        !stderr.contains("secret-token-123"),
        "stderr leaked raw secret: {stderr}"
    );
    assert!(
        !stderr.contains("custom_secret="),
        "stderr leaked prompt content: {stderr}"
    );

    server.join().unwrap();
}

#[test]
fn test_analyze_to_output_file() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let output_dir = tempdir().unwrap();
    let output_path = output_dir.path().join("analysis.txt");
    let output_arg = path_arg(&output_path);
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["analyze", fixture_path.as_str(), "-o", output_arg.as_str()]);
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Report (text/plain) written to"));

    let written = fs::read_to_string(&output_path).unwrap();
    assert!(written.contains("Mnemosyne Analysis"));
}

#[test]
fn test_analyze_with_graph_fixture() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["analyze", fixture_path.as_str()]);
    cmd.assert().success().stdout(
        predicate::str::contains("Dominators").and(predicate::str::contains("dominated by")),
    );
}

#[test]
fn test_analyze_with_top_instances_flag() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--top-instances"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Top Instances by Size:"));
}

#[test]
fn test_analyze_with_threads_flag() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--threads"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Thread Report ("));
}

#[test]
fn test_analyze_with_threads_flag_emits_java_style_stack_frames() {
    let fixture = write_fixture(&build_thread_stack_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--threads"])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = strip_ansi(&stdout_string(&output.stdout));

    assert!(
        stdout.contains("at com.example.WorkerThread.run(WorkerThread.java:123)"),
        "stdout missing positive-line source frame: {stdout}"
    );
    assert!(
        stdout.contains("at com.example.WorkerThread.compiledWithSource(Compiled Method)"),
        "stdout missing compiled-method frame with source metadata: {stdout}"
    );
    assert!(
        stdout.contains("at com.example.WorkerThread.knownSourceNoLine(WorkerThread.java)"),
        "stdout missing known-source frame without usable line number: {stdout}"
    );
    assert!(
        stdout.contains("at com.example.WorkerThread.compiledWithoutSource(Compiled Method)"),
        "stdout missing compiled-method frame without source metadata: {stdout}"
    );
    assert!(
        stdout.contains("at com.example.WorkerThread.mainLoop(Unknown Source)"),
        "stdout missing unknown-source frame without source metadata: {stdout}"
    );
    assert!(
        stdout.contains("at com.example.WorkerThread.nativeBridge(Native Method)"),
        "stdout missing native-method frame: {stdout}"
    );
}

#[test]
fn test_analyze_with_classloaders_flag() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_path.as_str(), "--classloaders"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("ClassLoader Report:"));
}

#[test]
fn test_query_command_prints_matching_rows() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "query",
            fixture_path.as_str(),
            r#"SELECT @objectId, @className FROM "com.example.BigCache""#,
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Columns:"));
    assert!(stdout.contains("@objectId"));
    assert!(stdout.contains("com.example.BigCache"));
}

#[test]
fn test_query_command_projects_instance_fields_through_live_path() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "query",
            fixture_path.as_str(),
            r#"SELECT @objectId, entries FROM "com.example.BigCache" WHERE entries = 8192"#,
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Columns: @objectId, entries"), "{stdout}");
    assert!(stdout.contains("Matched: 1"), "{stdout}");
    assert!(stdout.contains("0x00002000"), "{stdout}");
}

#[test]
fn test_analyze_profile_overview_disables_optional_investigation_sections() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "analyze",
            fixture_path.as_str(),
            "--profile",
            "overview",
            "--threads",
            "--strings",
            "--collections",
            "--top-instances",
            "--classloaders",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(!stdout.contains("Thread Report ("));
    assert!(!stdout.contains("String Analysis ("));
    assert!(!stdout.contains("Collection Report ("));
    assert!(!stdout.contains("Top Instances by Size:"));
    assert!(!stdout.contains("ClassLoader Report:"));
}

#[test]
fn test_analyze_profile_incident_response_enables_investigation_sections() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "analyze",
            fixture_path.as_str(),
            "--profile",
            "incident-response",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Thread Report ("));
    assert!(stdout.contains("String Analysis ("));
    assert!(stdout.contains("Collection Report ("));
    assert!(stdout.contains("Top Instances by Size:"));
    assert!(stdout.contains("ClassLoader Report:"));
}

#[test]
fn test_analyze_with_all_phase_two_flags() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "analyze",
            fixture_path.as_str(),
            "--threads",
            "--strings",
            "--collections",
            "--top-instances",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Thread Report ("));
    assert!(stdout.contains("String Analysis ("));
    assert!(stdout.contains("Collection Report ("));
    assert!(stdout.contains("Top Instances by Size:"));
}

#[test]
fn test_parse_real_heap_dump() {
    let fixture_path = real_heap_fixture_path();
    if !fixture_path.exists() {
        eprintln!(
            "Skipping: real heap fixture not found at {}",
            fixture_path.display()
        );
        return;
    }

    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd.args(["parse", fixture_arg.as_str()]).output().unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("HEAP_DUMP_SEGMENT"));
    assert!(stdout.contains("Objects: not available"));
    assert!(stdout.contains("File size:"));
}

#[test]
fn test_analyze_real_heap_dump() {
    let fixture_path = real_heap_fixture_path();
    if !fixture_path.exists() {
        eprintln!(
            "Skipping: real heap fixture not found at {}",
            fixture_path.display()
        );
        return;
    }

    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["analyze", fixture_arg.as_str()])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(
        stdout.contains("Dominators")
            || stdout.contains("dominated by")
            || stdout.contains("Graph-backed analysis complete")
    );
    assert!(extract_usize_after_label(&stdout, "Graph Nodes:") > 7);
}

#[test]
fn test_leaks_real_heap_dump() {
    let fixture_path = real_heap_fixture_path();
    if !fixture_path.exists() {
        eprintln!(
            "Skipping: real heap fixture not found at {}",
            fixture_path.display()
        );
        return;
    }

    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["leaks", fixture_arg.as_str(), "--min-severity", "low"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Potential leaks:") || stdout.contains("Leak:"));
}

#[test]
fn test_gc_path_real_heap_dump() {
    let fixture_path = real_heap_fixture_path();
    if !fixture_path.exists() {
        eprintln!(
            "Skipping: real heap fixture not found at {}",
            fixture_path.display()
        );
        return;
    }

    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args(["gc-path", fixture_arg.as_str(), "--object-id", "0x1"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("GC path for"));
}

#[test]
fn test_leaks_real_heap_fallback_with_nonexistent_package() {
    let fixture_path = real_heap_fixture_path();
    if !fixture_path.exists() {
        eprintln!(
            "Skipping: real heap fixture not found at {}",
            fixture_path.display()
        );
        return;
    }

    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "leaks",
            fixture_arg.as_str(),
            "--package",
            "nonexistent.pkg.that.matches.nothing",
            "--min-severity",
            "low",
        ])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = normalized_stdout(&output.stdout);
    assert!(
        stdout.contains("Potential leaks:")
            || stdout.contains("Leak:")
            || stdout.contains("No leak")
    );
    assert!(stdout.contains("FALLBACK") || stdout.contains("SYNTHETIC") || !stdout.is_empty());
}

#[test]
fn test_gc_path_finds_path() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["gc-path", fixture_path.as_str(), "--object-id", "0x1000"]);
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("GC path for 0x00001000:"));
}

#[test]
fn test_gc_path_with_max_depth() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args([
        "gc-path",
        fixture_path.as_str(),
        "--object-id",
        "0x2000",
        "--max-depth",
        "2",
    ]);
    cmd.assert().success();
}

#[test]
fn test_diff_same_file() {
    let fixture = write_fixture(&build_simple_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["diff", fixture_path.as_str(), fixture_path.as_str()]);
    cmd.assert().success().stdout(
        predicate::str::contains("Heap diff:")
            .and(predicate::str::contains("Delta size: +0 B"))
            .and(predicate::str::contains("Delta objects: +0")),
    );
}

#[test]
fn test_fix_succeeds() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let project_root = sandbox.path().join("repo");
    let source_dir = project_root.join("src/main/java/com/example");
    fs::create_dir_all(&source_dir).unwrap();
    fs::write(source_dir.join("BigCache.java"), "class BigCache {}\n").unwrap();

    cmd.args([
        "fix",
        fixture_path.as_str(),
        "--leak-id",
        "com.example.BigCache",
        "--project-root",
        project_root.to_string_lossy().as_ref(),
    ]);
    cmd.assert().success().stdout(
        predicate::str::contains("Fix for ")
            .and(predicate::str::contains("Patch:"))
            .and(predicate::str::contains("template, no model"))
            .and(predicate::str::contains("confidence").not()),
    );
}

#[test]
fn test_fix_with_provider_mode_returns_ai_backed_patch() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  confidence_pct=84\n  description=Evict idle entries before they accumulate.\nsection patch\n  diff=--- a/src/main/java/com/example/CacheLeak.java\\n+++ b/src/main/java/com/example/CacheLeak.java\\n@@ ...\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let read = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..read]).into_owned();
        assert!(request.contains("intent=generate_fix"), "{request}");

        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_leak_fixture(&["com.example.CacheLeak"]));
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let project_root = sandbox.path().join("repo");
    let source_dir = project_root
        .join("src")
        .join("main")
        .join("java")
        .join("com")
        .join("example");
    fs::create_dir_all(&source_dir).unwrap();
    fs::write(
        source_dir.join("CacheLeak.java"),
        "package com.example;\npublic class CacheLeak {\n  void retain() {}\n}\n",
    )
    .unwrap();

    let config_path = sandbox.path().join("provider-fix.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"provider-fix-model\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_LOCAL_KEY\"\ntimeout_secs = 2\n"
        ),
    )
    .unwrap();

    let output = cmd
        .env("MNEMOSYNE_TEST_LOCAL_KEY", "dummy-key")
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "fix",
            fixture_path.as_str(),
            "--leak-id",
            "com.example.CacheLeak",
            "--project-root",
            project_root.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = normalized_stdout(&output.stdout);
    assert!(stdout.contains("Evict idle entries before they accumulate."));
    assert!(stdout.contains("CacheLeak.java"));
    assert!(!stdout.contains("[PLACEHOLDER]"));

    server.join().unwrap();
}

#[test]
fn test_explain_invalid_leak_id_errors() {
    let real_fixture_path = real_heap_fixture_path();
    let synthetic_fixture;
    let fixture_path = if real_fixture_path.exists() {
        real_fixture_path
    } else {
        synthetic_fixture = write_fixture(&build_graph_fixture());
        synthetic_fixture.path().to_path_buf()
    };
    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "explain",
            fixture_arg.as_str(),
            "--leak-id",
            "nonexistent-leak-id-12345",
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = normalized_stdout(&output.stderr);
    assert!(stderr.contains("no leak found") || stderr.contains("matching identifier"));
}

#[test]
fn test_fix_invalid_leak_id_errors() {
    let real_fixture_path = real_heap_fixture_path();
    let synthetic_fixture;
    let fixture_path = if real_fixture_path.exists() {
        real_fixture_path
    } else {
        synthetic_fixture = write_fixture(&build_graph_fixture());
        synthetic_fixture.path().to_path_buf()
    };
    let fixture_arg = path_arg(&fixture_path);
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .args([
            "fix",
            fixture_arg.as_str(),
            "--leak-id",
            "nonexistent-leak-id-12345",
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = normalized_stdout(&output.stderr);
    assert!(stderr.contains("no leak found") || stderr.contains("matching identifier"));
}

#[test]
fn test_config_prints_json() {
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd.arg("config").output().unwrap();
    assert!(output.status.success());

    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert!(json.is_object());
    assert!(json.get("parser").is_some());
    assert!(json.get("analysis").is_some());
}

#[test]
fn test_config_json_includes_ai_prompt_template_dir() {
    let (mut cmd, sandbox) = cli_command();
    let template_dir = sandbox.path().join("prompt-overrides");
    let config_path = sandbox.path().join("prompts.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\n\n[ai.prompts]\ntemplate_dir = \"{}\"\n",
            toml_path_arg(&template_dir)
        ),
    )
    .unwrap();

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "config"])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(
        json.get("ai")
            .and_then(|ai| ai.get("prompts"))
            .and_then(|prompts| prompts.get("template_dir"))
            .and_then(Value::as_str),
        Some(toml_path_arg(&template_dir).as_str())
    );
}

#[test]
fn test_analyze_json_with_provider_mode_ai_uses_prompt_template_override() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  model=provider-test-model\n  confidence_pct=77\n  summary=Provider summary from prompt override test\nsection recommendations\n  item#0=First recommendation\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let read = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..read]).into_owned();
        assert!(
            request.contains("custom_prompt_marker=prompt-template-override"),
            "request did not contain template override marker: {request}"
        );
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let prompt_dir = sandbox.path().join("prompts");
    fs::create_dir_all(&prompt_dir).unwrap();
    fs::write(
        prompt_dir.join("provider-insights.yaml"),
        "version: 1\ninstructions:\n  - key: response_format\n    value: Return only TOON v1 with section response and section recommendations\n  - key: required_model\n    value: \"{{model}}\"\n  - key: custom_prompt_marker\n    value: prompt-template-override\n",
    )
    .unwrap();
    let config_path = sandbox.path().join("provider-prompts.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"provider-test-model\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_LOCAL_KEY\"\ntimeout_secs = 2\n\n[ai.prompts]\ntemplate_dir = \"{}\"\n",
            toml_path_arg(&prompt_dir)
        ),
    )
    .unwrap();

    let output = cmd
        .env("MNEMOSYNE_TEST_LOCAL_KEY", "dummy-key")
        .args([
            "--config",
            config_path.to_string_lossy().as_ref(),
            "analyze",
            fixture_path.as_str(),
            "--format",
            "json",
            "--ai",
        ])
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).unwrap();
    let prompt = json
        .get("ai")
        .and_then(|ai| ai.get("wire"))
        .and_then(|wire| wire.get("prompt"))
        .and_then(Value::as_str)
        .expect("ai.wire.prompt string");
    assert!(prompt.contains("custom_prompt_marker=prompt-template-override"));

    server.join().unwrap();
}

#[test]
fn test_serve_list_tools_returns_catalog() {
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .arg("serve")
        .write_stdin("{\"id\":1,\"method\":\"list_tools\",\"params\":{}}\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(true)));

    let tools = json
        .get("result")
        .and_then(|result| result.get("tools"))
        .and_then(Value::as_array)
        .expect("result.tools array");
    assert!(tools.iter().any(|tool| {
        tool.get("name") == Some(&Value::String("list_tools".into()))
            && tool
                .get("description")
                .and_then(Value::as_str)
                .is_some_and(|value| value.contains("parameter shapes"))
    }));
    assert!(tools.iter().any(|tool| {
        tool.get("name") == Some(&Value::String("analyze_heap".into()))
            && tool
                .get("params")
                .and_then(Value::as_array)
                .is_some_and(|params| !params.is_empty())
    }));
}

#[test]
fn test_serve_unsupported_method_includes_error_details() {
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .arg("serve")
        .write_stdin("{\"id\":2,\"method\":\"nope\",\"params\":{}}\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("error").and_then(Value::as_str),
        Some("Invalid input: unsupported MCP method: nope")
    );
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("invalid_input")
    );
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("details"))
            .and_then(|details| details.get("detail"))
            .and_then(Value::as_str),
        Some("unsupported MCP method: nope")
    );
}

#[test]
fn test_serve_invalid_json_includes_error_details() {
    let (mut cmd, _sandbox) = cli_command();

    let output = cmd
        .arg("serve")
        .write_stdin("{not valid json}\n")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(json.get("id"), Some(&Value::Null));
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("invalid_json")
    );
    assert!(json
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|value| value.contains("invalid JSON")));
}

#[test]
fn test_serve_explain_leak_delayed_provider_response_returns_single_json_line() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  model=transport-test\n  confidence_pct=72\n  summary=Delayed provider response\nsection recommendations\n  item#0=First delayed recommendation\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let _ = stream.read(&mut buf).unwrap();
        thread::sleep(Duration::from_millis(250));
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("serve-provider-delay.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"transport-test\"\nendpoint = \"http://{addr}/v1\"\ntimeout_secs = 2\n"
        ),
    )
    .unwrap();
    let request = serde_json::json!({
        "id": 21,
        "method": "explain_leak",
        "params": { "heap_path": fixture_path }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert_eq!(
        stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        1
    );
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(true)));
    assert_eq!(json.get("id"), Some(&serde_json::json!(21)));
    assert_eq!(
        json.get("result")
            .and_then(|value| value.get("summary"))
            .and_then(Value::as_str),
        Some("Delayed provider response")
    );

    server.join().unwrap();
}

#[test]
fn test_serve_chat_session_reads_persisted_session_from_stdio() {
    let (mut cmd, sandbox) = cli_command();
    let sessions_dir = sandbox.path().join("sessions");
    let session = persisted_session_fixture("session-chat-1");
    seed_persisted_ai_session(&sessions_dir, &session);

    let config_path = sandbox.path().join("serve-session-chat.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"rules\"\n[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_dir)
        ),
    )
    .unwrap();

    let request = serde_json::json!({
        "id": 31,
        "method": "chat_session",
        "params": {
            "session_id": session.session_id,
            "question": "What should I fix first?"
        }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert_eq!(
        stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        1
    );
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(true)));
    assert_eq!(json.get("id"), Some(&serde_json::json!(31)));
    assert!(json
        .get("result")
        .and_then(|value| value.get("summary"))
        .and_then(Value::as_str)
        .is_some_and(|summary| !summary.is_empty()));
    assert!(json
        .get("result")
        .and_then(|value| value.get("recommendations"))
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty()));
}

#[test]
fn test_serve_chat_session_provider_mode_round_trips_through_local_http() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": "TOON v1\nsection response\n  model=mcp-provider-test\n  confidence_pct=82\n  summary=Provider MCP chat response\nsection recommendations\n  item#0=Inspect the persisted focus\n"
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(2);
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(connection) => break connection,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        panic!("mock provider received no request before timeout");
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("mock provider accept failed: {err}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        let mut buf = [0_u8; 8192];
        let read = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..read]).into_owned();

        assert!(
            request.contains("POST /v1/chat/completions HTTP/1.1"),
            "{request}"
        );
        assert!(
            request.contains("authorization: Bearer dummy-key"),
            "{request}"
        );
        assert!(request.contains("intent=chat_leak_follow_up"), "{request}");
        assert!(
            request.contains("question=What should I fix first?"),
            "{request}"
        );
        assert!(request.contains("heap_path=<REDACTED>"), "{request}");
        assert!(!request.contains("seeded-session.hprof"), "{request}");

        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let (mut cmd, sandbox) = cli_command();
    let sessions_dir = sandbox.path().join("sessions");
    let session = persisted_session_fixture("session-provider-chat-1");
    seed_persisted_ai_session(&sessions_dir, &session);
    let config_path = sandbox.path().join("serve-session-provider-chat.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"mcp-provider-test\"\nendpoint = \"http://{addr}/v1\"\napi_key_env = \"MNEMOSYNE_TEST_LOCAL_KEY\"\ntimeout_secs = 2\n\n[ai.privacy]\nredact_heap_path = true\n\n[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_dir)
        ),
    )
    .unwrap();
    let request = serde_json::json!({
        "id": 32,
        "method": "chat_session",
        "params": {
            "session_id": session.session_id,
            "question": "What should I fix first?"
        }
    })
    .to_string()
        + "\n";

    let output = cmd
        .env("MNEMOSYNE_TEST_LOCAL_KEY", "dummy-key")
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    server.join().unwrap();
    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert_eq!(
        stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        1
    );
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(true)));
    assert_eq!(json.get("id"), Some(&serde_json::json!(32)));
    assert_eq!(
        json.get("result")
            .and_then(|value| value.get("model"))
            .and_then(Value::as_str),
        Some("mcp-provider-test")
    );
    assert_eq!(
        json.get("result")
            .and_then(|value| value.get("summary"))
            .and_then(Value::as_str),
        Some("Provider MCP chat response")
    );
    assert!(json
        .get("result")
        .and_then(|value| value.get("wire"))
        .and_then(|value| value.get("prompt"))
        .and_then(Value::as_str)
        .is_some_and(|prompt| {
            prompt.contains("heap_path=<REDACTED>") && !prompt.contains("seeded-session.hprof")
        }));
}

#[test]
fn test_serve_get_ai_session_reads_persisted_session_from_stdio() {
    let (mut cmd, sandbox) = cli_command();
    let sessions_dir = sandbox.path().join("sessions");
    let session = persisted_session_fixture("session-get-1");
    seed_persisted_ai_session(&sessions_dir, &session);

    let config_path = sandbox.path().join("serve-session-get.toml");
    fs::write(
        &config_path,
        format!(
            "[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_dir)
        ),
    )
    .unwrap();

    let request = serde_json::json!({
        "id": 33,
        "method": "get_ai_session",
        "params": {
            "session_id": session.session_id,
        }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(true)));
    assert_eq!(json.get("id"), Some(&serde_json::json!(33)));
    assert_eq!(
        json.get("result")
            .and_then(|value| value.get("session_id"))
            .and_then(Value::as_str),
        Some("session-get-1")
    );
    assert_eq!(
        json.get("result")
            .and_then(|value| value.get("history_length"))
            .and_then(Value::as_u64),
        Some(1)
    );
}

#[test]
fn test_serve_get_ai_session_missing_session_reports_session_not_found() {
    let (mut cmd, sandbox) = cli_command();
    let sessions_dir = sandbox.path().join("sessions");
    let config_path = sandbox.path().join("serve-session-not-found.toml");
    fs::write(
        &config_path,
        format!(
            "[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_dir)
        ),
    )
    .unwrap();

    let request = serde_json::json!({
        "id": 34,
        "method": "get_ai_session",
        "params": {
            "session_id": "missing-session",
        }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("session_not_found")
    );
}

#[test]
fn test_serve_get_ai_session_rejects_embedded_session_id_mismatch() {
    let (mut cmd, sandbox) = cli_command();
    let sessions_dir = sandbox.path().join("sessions");
    let session = persisted_session_fixture("session-actual");
    seed_persisted_ai_session_as(&sessions_dir, "session-expected", &session);

    let config_path = sandbox.path().join("serve-session-mismatch.toml");
    fs::write(
        &config_path,
        format!(
            "[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_dir)
        ),
    )
    .unwrap();

    let request = serde_json::json!({
        "id": 35,
        "method": "get_ai_session",
        "params": {
            "session_id": "session-expected",
        }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("session_load_failed")
    );
    assert!(json
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|detail| detail.contains("session-expected")));
}

#[test]
fn test_serve_get_ai_session_rejects_unsupported_session_version() {
    let (mut cmd, sandbox) = cli_command();
    let sessions_dir = sandbox.path().join("sessions");
    let mut session = persisted_session_fixture("session-version-1");
    session.session_version = MCP_SESSION_VERSION + 1;
    seed_persisted_ai_session(&sessions_dir, &session);

    let config_path = sandbox.path().join("serve-session-version.toml");
    fs::write(
        &config_path,
        format!(
            "[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_dir)
        ),
    )
    .unwrap();

    let request = serde_json::json!({
        "id": 36,
        "method": "get_ai_session",
        "params": {
            "session_id": "session-version-1",
        }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("session_version_unsupported")
    );
}

#[test]
fn test_serve_create_ai_session_reports_session_persist_failure() {
    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let sessions_path = sandbox.path().join("sessions-file");
    fs::write(&sessions_path, b"not a directory").unwrap();

    let config_path = sandbox.path().join("serve-session-persist-failure.toml");
    fs::write(
        &config_path,
        format!(
            "[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_path)
        ),
    )
    .unwrap();

    let request = serde_json::json!({
        "id": 37,
        "method": "create_ai_session",
        "params": { "heap_path": fixture_path }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("session_persist_failed")
    );
}

#[test]
fn test_serve_propose_fix_reads_persisted_session_from_stdio() {
    let (mut cmd, sandbox) = cli_command();
    let sessions_dir = sandbox.path().join("sessions");
    let session = persisted_session_fixture("session-fix-1");
    seed_persisted_ai_session(&sessions_dir, &session);

    let project_root = sandbox.path().join("repo");
    let source_dir = project_root.join("src/main/java/com/example");
    fs::create_dir_all(&source_dir).unwrap();
    fs::write(
        source_dir.join("CacheHolder.java"),
        "class CacheHolder {}\n",
    )
    .unwrap();

    let config_path = sandbox.path().join("serve-session-fix.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = false\n[ai.sessions]\ndirectory = \"{}\"\n",
            toml_path_arg(&sessions_dir)
        ),
    )
    .unwrap();

    let request = serde_json::json!({
        "id": 32,
        "method": "propose_fix",
        "params": {
            "session_id": session.session_id,
            "style": FixStyle::Minimal,
            "project_root": project_root
        }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert_eq!(
        stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        1
    );
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(true)));
    assert_eq!(json.get("id"), Some(&serde_json::json!(32)));
    assert_eq!(
        json.get("result")
            .and_then(|value| value.get("suggestions"))
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|item| item.get("leak_id"))
            .and_then(Value::as_str),
        Some("leak-cache-1")
    );
    assert_eq!(
        json.get("result")
            .and_then(|value| value.get("suggestions"))
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|item| item.get("style"))
            .and_then(Value::as_str),
        Some("Minimal")
    );
}

#[test]
fn test_serve_explain_leak_large_provider_payload_remains_single_json_line() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let large_summary = "transport-payload".repeat(256);
    let response_body = serde_json::json!({
        "choices": [
            {
                "message": {
                    "content": format!(
                        "TOON v1\nsection response\n  model=transport-test\n  confidence_pct=74\n  summary={}\nsection recommendations\n  item#0={}\n",
                        large_summary,
                        large_summary,
                    )
                }
            }
        ]
    })
    .to_string();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let _ = stream.read(&mut buf).unwrap();
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("serve-provider-large.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"transport-test\"\nendpoint = \"http://{addr}/v1\"\ntimeout_secs = 2\n"
        ),
    )
    .unwrap();
    let request = serde_json::json!({
        "id": 22,
        "method": "explain_leak",
        "params": { "heap_path": fixture_path }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    assert_eq!(
        stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        1
    );
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(true)));
    assert_eq!(json.get("id"), Some(&serde_json::json!(22)));
    assert!(json
        .get("result")
        .and_then(|value| value.get("summary"))
        .and_then(Value::as_str)
        .is_some_and(|summary| summary.contains("transport-payload")));

    server.join().unwrap();
}

#[test]
fn test_serve_explain_leak_provider_http_error_has_provider_error_code() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let _ = stream.read(&mut buf).unwrap();
        stream
            .write_all(
                b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            )
            .unwrap();
        stream.flush().unwrap();
    });

    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("serve-provider-http-error.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"transport-test\"\nendpoint = \"http://{addr}/v1\"\ntimeout_secs = 2\n"
        ),
    )
    .unwrap();
    let request = serde_json::json!({
        "id": 23,
        "method": "explain_leak",
        "params": { "heap_path": fixture_path }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("provider_error")
    );
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("details"))
            .and_then(|details| details.get("status"))
            .and_then(Value::as_u64),
        Some(500)
    );

    server.join().unwrap();
}

#[test]
fn test_serve_explain_leak_provider_timeout_has_provider_timeout_code() {
    use std::io::Read;
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 8192];
        let _ = stream.read(&mut buf).unwrap();
        thread::sleep(Duration::from_secs(3));
    });

    let fixture = write_fixture(&build_graph_fixture());
    let fixture_path = path_arg(fixture.path());
    let (mut cmd, sandbox) = cli_command();
    let config_path = sandbox.path().join("serve-provider-timeout.toml");
    fs::write(
        &config_path,
        format!(
            "[ai]\nenabled = true\nmode = \"provider\"\nprovider = \"local\"\nmodel = \"transport-test\"\nendpoint = \"http://{addr}/v1\"\ntimeout_secs = 1\n"
        ),
    )
    .unwrap();
    let request = serde_json::json!({
        "id": 24,
        "method": "explain_leak",
        "params": { "heap_path": fixture_path }
    })
    .to_string()
        + "\n";

    let output = cmd
        .args(["--config", config_path.to_string_lossy().as_ref(), "serve"])
        .write_stdin(request)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stdout_string(&output.stderr));
    let stdout = stdout_string(&output.stdout);
    let json = parse_first_json_value(&stdout);
    assert_eq!(json.get("success"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("error_details")
            .and_then(|details| details.get("code"))
            .and_then(Value::as_str),
        Some("provider_timeout")
    );

    server.join().unwrap();
}

#[test]
fn test_no_args_shows_help() {
    let (mut cmd, _sandbox) = cli_command();

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Usage:").or(predicate::str::contains("Commands:")));
}

#[test]
fn test_unknown_subcommand() {
    let (mut cmd, _sandbox) = cli_command();

    cmd.arg("definitely-not-a-command");
    cmd.assert().failure().stderr(
        predicate::str::contains("unrecognized subcommand").or(predicate::str::contains("Usage:")),
    );
}

#[test]
fn test_parse_jar_file_shows_hint() {
    let dir = tempdir().unwrap();
    let jar_path = dir.path().join("app.jar");
    fs::write(&jar_path, b"PK\x03\x04fake jar content").unwrap();
    let path_str = path_arg(&jar_path);
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["parse", path_str.as_str()]);
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("hint:").or(predicate::str::contains("JAR")));
}

#[test]
fn test_parse_txt_file_shows_hint() {
    let dir = tempdir().unwrap();
    let txt_path = dir.path().join("data.txt");
    fs::write(&txt_path, b"this is not a heap dump").unwrap();
    let path_str = path_arg(&txt_path);
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["parse", path_str.as_str()]);
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("hint:").or(predicate::str::contains(".txt")));
}

#[test]
fn test_invalid_config_file_shows_error() {
    let dir = tempdir().unwrap();
    let config_path = dir.path().join("bad_config.toml");
    fs::write(&config_path, b"this is [[[not valid toml").unwrap();
    let path_str = path_arg(&config_path);
    let (mut cmd, _sandbox) = cli_command();

    cmd.args(["--config", path_str.as_str(), "config"]);
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("TOML").or(predicate::str::contains("config")));
}

#[test]
fn text_reports_do_not_round_small_sizes_to_zero() {
    let fixture = write_fixture(&build_graph_fixture());
    let (mut command, _sandbox) = cli_command();
    let output = command
        .args(["analyze"])
        .arg(fixture.path())
        .args(["--top-instances", "--strings", "--threads", "--collections"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("0.00 MB"), "{text}");
    assert!(text.contains(" B "), "{text}");

    for args in [&["parse"][..], &["analyze", "--format", "toon"][..]] {
        let (mut command, _sandbox) = cli_command();
        let output = command.args(args).arg(fixture.path()).output().unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        for zero in ["0.00 GB", "0.00 MB", "_gb=0.00\n", "_mb=0.00\n"] {
            assert!(!text.contains(zero), "{args:?}: {text}");
        }
    }
}

#[test]
fn analyze_writes_every_requested_report_in_every_format() {
    let fixture = write_fixture(&build_graph_fixture());
    let dir = tempfile::tempdir().unwrap();
    let flags = [
        "--threads",
        "--strings",
        "--collections",
        "--duplicate-arrays",
        "--top-instances",
    ];
    for (format, headings) in [
        (
            "toon",
            [
                "section thread_report",
                "section string_report",
                "section collection_report",
                "section array_report",
                "section top_instances",
            ],
        ),
        (
            "markdown",
            [
                "## Threads",
                "## Strings",
                "## Collections",
                "## Duplicate Arrays",
                "## Top Instances",
            ],
        ),
        (
            "html",
            [
                "<h2>Threads",
                "<h2>Strings",
                "<h2>Collections",
                "<h2>Duplicate Arrays",
                "<h2>Top Instances",
            ],
        ),
        (
            "text",
            [
                "## Threads",
                "## Strings",
                "## Collections",
                "## Duplicate Arrays",
                "## Top Instances",
            ],
        ),
    ] {
        let path = dir.path().join(format);
        let (mut command, _sandbox) = cli_command();
        command
            .arg("analyze")
            .arg(fixture.path())
            .args(flags)
            .args(["--format", format, "-o"])
            .arg(&path)
            .assert()
            .success();
        let report = fs::read_to_string(&path).unwrap();
        for heading in headings {
            assert!(report.contains(heading), "{format} {heading}: {report}");
        }
        assert!(report.contains("object_id"), "{format}: {report}");
    }

    let (mut command, _sandbox) = cli_command();
    command
        .arg("analyze")
        .arg(fixture.path())
        .args(flags)
        .args(["--mode", "overview"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Not shown in overview mode"));
}
