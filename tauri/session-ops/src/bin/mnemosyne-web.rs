//! Local server mode: the built UI and the desktop host's commands over HTTP, so
//! the real UI runs in a browser against one dump.
//!
//! It listens on 127.0.0.1 only. Every request needs the run's random token and
//! a `Host`/`Origin` of our own, and no CORS header is ever sent.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mnemosyne_desktop_session::{dispatch, host, EventSink, HeapSession};
use serde_json::{json, Value};
use uuid::Uuid;

const USAGE: &str = "usage: mnemosyne-web <dump.hprof> [--port N] [--ui DIR]";
const MAX_HEADER_BYTES: u64 = 64 * 1024;
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;
const HOST_META: &str = r#"<meta name="mnemosyne-host" content="local">"#;

struct Server {
    session: HeapSession,
    dump: PathBuf,
    ui: PathBuf,
    port: u16,
    token: String,
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("mnemosyne-web: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let (mut dump, mut port, mut ui) = (None, 0u16, PathBuf::from("ui/dist"));
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--port") => {
                port = args
                    .next()
                    .and_then(|value| value.to_str()?.parse().ok())
                    .ok_or(USAGE)?;
            }
            Some("--ui") => ui = args.next().ok_or(USAGE)?.into(),
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if dump.is_none() => dump = Some(PathBuf::from(arg)),
            _ => return Err(USAGE.to_string()),
        }
    }
    let dump = dump.ok_or(USAGE)?;
    let dump = dump
        .canonicalize()
        .map_err(|error| format!("cannot open the dump {}: {error}", dump.display()))?;
    let ui = ui
        .canonicalize()
        .ok()
        .filter(|ui| ui.join("index.html").is_file())
        .ok_or_else(|| {
            format!(
                "no built UI in {} (build it with `bun run build` in ui/, or pass --ui)",
                ui.display()
            )
        })?;
    // A relative path from the UI then means a file beside the dump, both when
    // it is checked and when it is opened.
    let dump_dir = dump.parent().ok_or("the dump has no directory")?;
    std::env::set_current_dir(dump_dir).map_err(|error| error.to_string())?;

    let token = Uuid::new_v4().simple().to_string();
    let mut session = HeapSession::new();
    // Snapshots and workflows saved on this machine may belong to other dumps,
    // so this run keeps its own.
    let store = std::env::temp_dir().join(format!("mnemosyne-web-{}", Uuid::new_v4().simple()));
    session.snapshot_root = store.join("snapshots");
    session.workflow_root = store.join("workflows");

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .map_err(|error| format!("cannot listen on 127.0.0.1:{port}: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    println!("http://127.0.0.1:{port}/?token={token}");
    io::stdout().flush().map_err(|error| error.to_string())?;

    let server = Arc::new(Server {
        session,
        dump,
        ui,
        port,
        token,
    });
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let server = Arc::clone(&server);
        std::thread::spawn(move || {
            // A browser that goes away is not an error worth reporting.
            let _ = handle(&server, stream);
        });
    }
    Ok(())
}

fn handle(server: &Server, stream: TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let Some(request) = read_request(&stream)? else {
        return respond(&stream, "400 Bad Request", "text/plain", "", b"bad request");
    };

    let authority = format!("127.0.0.1:{}", server.port);
    let own_origin = format!("http://{authority}");
    if request.header("host") != Some(authority.as_str())
        || request
            .header("origin")
            .is_some_and(|origin| origin != own_origin)
    {
        return respond(&stream, "403 Forbidden", "text/plain", "", b"forbidden");
    }

    // Commands take the token in a header, which another site cannot set. A
    // page load has only the printed URL, and its assets only the cookie.
    let cookie_name = format!("mnemosyne_token_{}", server.port);
    let command = request.path.strip_prefix("/invoke/");
    let from_url = pair(&request.query, '&', "token");
    let given = if command.is_some() {
        request.header("x-mnemosyne-token")
    } else {
        from_url.or_else(|| pair(request.header("cookie")?, ';', &cookie_name))
    };
    if !given.is_some_and(|given| same_secret(given, &server.token)) {
        return respond(
            &stream,
            "401 Unauthorized",
            "text/plain",
            "",
            b"missing or wrong token",
        );
    }

    match (request.method.as_str(), command) {
        ("POST", Some(command)) => invoke(server, stream, command, &request.body),
        ("GET", None) => {
            let cookie = if from_url.is_some() {
                format!(
                    "Set-Cookie: {cookie_name}={}; Path=/; HttpOnly; SameSite=Strict\r\n",
                    server.token
                )
            } else {
                String::new()
            };
            serve_ui(server, &stream, &request.path, &cookie)
        }
        _ => respond(
            &stream,
            "405 Method Not Allowed",
            "text/plain",
            "",
            b"method not allowed",
        ),
    }
}

fn read_request(stream: &TcpStream) -> io::Result<Option<Request>> {
    let mut reader = BufReader::new(stream);
    let mut head = (&mut reader).take(MAX_HEADER_BYTES);
    let mut line = String::new();
    head.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Ok(None);
    };
    let (method, target) = (method.to_string(), target.to_string());
    let mut headers = Vec::new();
    loop {
        line.clear();
        if head.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        let Some((key, value)) = header.split_once(':') else {
            return Ok(None);
        };
        headers.push((key.to_string(), value.trim().to_string()));
    }
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let mut request = Request {
        method,
        path: path.to_string(),
        query: query.to_string(),
        headers,
        body: Vec::new(),
    };
    let length = match request.header("content-length") {
        Some(value) => match value.parse::<u64>() {
            Ok(length) if length <= MAX_BODY_BYTES => length,
            _ => return Ok(None),
        },
        None => 0,
    };
    reader.take(length).read_to_end(&mut request.body)?;
    Ok((request.body.len() as u64 == length).then_some(request))
}

/// The value of `name` in `a=1&b=2` or `a=1; b=2`.
fn pair<'a>(text: &'a str, separator: char, name: &str) -> Option<&'a str> {
    text.split(separator)
        .filter_map(|part| part.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// Compare without stopping at the first difference.
fn same_secret(given: &str, secret: &str) -> bool {
    given.len() == secret.len()
        && given
            .bytes()
            .zip(secret.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

fn respond(
    mut stream: &TcpStream,
    status: &str,
    content_type: &str,
    extra_headers: &str,
    body: &[u8],
) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\nConnection: close\r\n{extra_headers}\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

fn serve_ui(server: &Server, stream: &TcpStream, path: &str, cookie: &str) -> io::Result<()> {
    let relative = Path::new(path.trim_start_matches('/'));
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return respond(stream, "404 Not Found", "text/plain", "", b"not found");
    }
    let file = server.ui.join(relative);
    // Every path without a file extension is a page of the single-page app.
    let file = if file.is_file() {
        file
    } else if relative.extension().is_none() {
        server.ui.join("index.html")
    } else {
        return respond(stream, "404 Not Found", "text/plain", "", b"not found");
    };
    let mut body = std::fs::read(&file)?;
    let content_type = match file.extension().and_then(|extension| extension.to_str()) {
        Some("html") => {
            let html = String::from_utf8_lossy(&body);
            body = html
                .replacen("<head>", &format!("<head>{HOST_META}"), 1)
                .into_bytes();
            "text/html; charset=utf-8"
        }
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    respond(stream, "200 OK", content_type, cookie, &body)
}

/// Run a command and answer with JSON lines: any number of `{"progress":…}`,
/// then `{"ok":…}` or `{"error":…}`.
fn invoke(server: &Server, stream: TcpStream, command: &str, body: &[u8]) -> io::Result<()> {
    let args: Value = match serde_json::from_slice(body) {
        Ok(args) => args,
        Err(_) => return respond(&stream, "400 Bad Request", "text/plain", "", b"bad JSON"),
    };
    let stream = Arc::new(Mutex::new(stream));
    write_line(
        &stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r",
    )?;

    let events: EventSink = {
        let stream = Arc::clone(&stream);
        Arc::new(move |progress| {
            write_line(&stream, &json!({ "progress": progress }).to_string()).map_err(|_| ())
        })
    };
    let answer = match run_command(server, command, &args, &events) {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "error": error }),
    };
    write_line(&stream, &answer.to_string())
}

fn write_line(stream: &Mutex<TcpStream>, line: &str) -> io::Result<()> {
    let mut stream = stream
        .lock()
        .map_err(|_| io::Error::other("stream lock poisoned"))?;
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

fn run_command(
    server: &Server,
    command: &str,
    args: &Value,
    events: &EventSink,
) -> Result<Value, String> {
    let picked = match command {
        // The browser has no file dialog: both give the dump named at start.
        "take_startup_heap_file" => {
            host::take_startup_heap_file(&server.session, Some(server.dump.clone()))
        }
        "pick_heap_file" => host::register_source(&server.session, server.dump.clone()),
        _ => {
            let dump_dir = server.dump.parent().ok_or("the dump has no directory")?;
            check_paths(args, dump_dir)?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())?;
            return runtime.block_on(dispatch(command, args, &server.session, events));
        }
    };
    serde_json::to_value(picked?).map_err(|error| error.to_string())
}

/// Every path argument, at any depth, must be an existing file or directory
/// under the dump's directory.
fn check_paths(args: &Value, dump_dir: &Path) -> Result<(), String> {
    match args {
        Value::Object(fields) => fields.iter().try_for_each(|(key, value)| {
            let name = key.replace('_', "").to_ascii_lowercase();
            match value.as_str() {
                Some(path)
                    if !path.is_empty()
                        && (name.ends_with("heappath") || name == "projectroot") =>
                {
                    let inside = dump_dir
                        .join(path)
                        .canonicalize()
                        .is_ok_and(|resolved| resolved.starts_with(dump_dir));
                    inside.then_some(()).ok_or_else(|| {
                        format!("`{key}` is not under the directory of the dump given at start")
                    })
                }
                _ => check_paths(value, dump_dir),
            }
        }),
        Value::Array(items) => items
            .iter()
            .try_for_each(|item| check_paths(item, dump_dir)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_outside_the_dump_directory_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap().join("dumps");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.hprof"), b"").unwrap();
        std::fs::write(root.path().join("b.hprof"), b"").unwrap();

        assert!(check_paths(&json!({ "heapPath": "a.hprof" }), &dir).is_ok());
        for args in [
            json!({ "heapPath": "../b.hprof" }),
            json!({ "beforeHeapPath": root.path().join("b.hprof") }),
            json!({ "input": { "heap_path": "../b.hprof" } }),
            json!({ "projectRoot": "/" }),
        ] {
            assert!(check_paths(&args, &dir).is_err(), "{args}");
        }
    }

    #[test]
    fn secrets_match_only_when_equal() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abd", "abc"));
        assert!(!same_secret("ab", "abc"));
    }
}
