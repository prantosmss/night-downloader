//! Tiny helper the browser extension talks to (browser "native messaging").
//! Protocol: each native message is a 4-byte little-endian length followed by
//! JSON. The helper forwards one add request to the running app over a local
//! pipe, starting the app first when needed.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

const MAX_MESSAGE: usize = 1 << 20;
const APP_NAME: &str = "night-downloader.exe";

fn read_message<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too large",
        ));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

fn write_message<W: Write>(w: &mut W, body: &[u8]) -> io::Result<()> {
    w.write_all(&(body.len() as u32).to_le_bytes())?;
    w.write_all(body)?;
    w.flush()
}

fn token_path() -> PathBuf {
    data_dir().join("host-token.txt")
}

fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Night Downloader")
}

fn pipe_name_for(local: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in local.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(r"\\.\pipe\night-downloader-{hash:016x}")
}

fn pipe_name() -> String {
    pipe_name_for(
        &std::env::var_os("LOCALAPPDATA")
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

fn app_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidate = dir.join(APP_NAME);
    candidate.is_file().then_some(candidate)
}

/// A browser handoff should not open the full app. Starting the app for an
/// add request therefore keeps the main window hidden; the popup appears when
/// the request reaches the running copy.
fn starts_hidden(payload: &Value) -> bool {
    payload.get("type").and_then(Value::as_str) == Some("add")
}

fn start_app(hidden: bool) -> io::Result<()> {
    let Some(path) = app_path() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the main app is not installed next to the helper",
        ));
    };
    let mut command = Command::new(path);
    if hidden {
        command.env("NIGHT_QUICK_START", "1");
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.spawn().map(|_| ())
}

fn forward(payload: &Value) -> Value {
    let pipe = pipe_name();
    let mut started = false;
    for attempt in 0..50 {
        let token = match std::fs::read_to_string(token_path()) {
            Ok(token) => token.trim().to_owned(),
            Err(_) => String::new(),
        };
        if !token.is_empty() {
            if let Ok(reply) = send_once(&pipe, payload, &token) {
                return reply;
            }
        }
        if !started {
            if start_app(starts_hidden(payload)).is_err() {
                return json!({ "ok": false, "reason": "unavailable" });
            }
            started = true;
        }
        if attempt < 49 {
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    json!({ "ok": false, "reason": "unavailable" })
}

fn send_once(pipe: &str, payload: &Value, token: &str) -> io::Result<Value> {
    let mut body = payload.clone();
    if let Some(object) = body.as_object_mut() {
        object.insert("token".to_owned(), json!(token));
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe)?;
    file.write_all(serde_json::to_string(&body)?.as_bytes())?;
    file.write_all(b"\n")?;
    file.flush()?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let reply: Value = serde_json::from_str(&line)?;
    Ok(reply)
}

/// What the browser asked for, or `None` when the message is not something we
/// handle. An add request without a link is not forwarded either.
fn request_kind(payload: &Value) -> Option<&'static str> {
    match payload.get("type").and_then(Value::as_str) {
        Some("activate") => Some("activate"),
        Some("hello") => Some("hello"),
        Some("add") => {
            let has_url = payload
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|url| !url.is_empty());
            has_url.then_some("add")
        }
        _ => None,
    }
}

fn handle_with<F>(payload: Value, forwarder: F) -> Value
where
    F: FnOnce(&Value) -> Value,
{
    if request_kind(&payload).is_none() {
        return json!({ "ok": false, "reason": "unsupported" });
    }
    let reply = forwarder(&payload);
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        json!({ "ok": true })
    } else {
        json!({ "ok": false, "reason": "unavailable" })
    }
}

fn handle(payload: Value) -> Value {
    handle_with(payload, forward)
}

fn main() -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    while let Some(message) = read_message(&mut stdin)? {
        let reply = match serde_json::from_slice::<Value>(&message) {
            Ok(payload) => handle(payload),
            Err(_) => json!({ "ok": false, "reason": "bad-message" }),
        };
        write_message(&mut stdout, reply.to_string().as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn messages_round_trip() {
        let mut out = Vec::new();
        write_message(&mut out, b"{\"a\":1}").unwrap();
        let got = read_message(&mut Cursor::new(out)).unwrap().unwrap();
        assert_eq!(got, b"{\"a\":1}");
    }

    #[test]
    fn oversized_messages_are_rejected() {
        let mut data = ((MAX_MESSAGE as u32) + 1).to_le_bytes().to_vec();
        data.extend_from_slice(b"x");
        assert!(read_message(&mut Cursor::new(data)).is_err());
    }

    #[test]
    fn pipe_name_is_stable_and_local() {
        let name = pipe_name_for(r"C:\Users\a\AppData\Local");
        assert_eq!(name, pipe_name_for(r"C:\Users\a\AppData\Local"));
        assert_ne!(name, pipe_name_for(r"C:\Users\b\AppData\Local"));
        assert!(name.starts_with(r"\\.\pipe\night-downloader-"));
    }

    #[test]
    fn only_add_requests_with_a_url_are_forwarded() {
        assert_eq!(handle(json!({ "type": "ping" }))["ok"], false);
        assert_eq!(handle(json!({ "type": "add", "url": "" }))["ok"], false);
    }

    #[test]
    fn simple_messages_are_forwarded_without_a_link() {
        assert_eq!(
            request_kind(&json!({ "type": "activate" })),
            Some("activate")
        );
        assert_eq!(request_kind(&json!({ "type": "hello" })), Some("hello"));
        assert_eq!(request_kind(&json!({ "type": "add" })), None);
        assert_eq!(
            request_kind(&json!({ "type": "add", "url": "https://e/x" })),
            Some("add")
        );
    }

    #[test]
    fn only_add_requests_start_the_app_hidden() {
        assert!(starts_hidden(
            &json!({ "type": "add", "url": "https://e/x" })
        ));
        assert!(!starts_hidden(&json!({ "type": "activate" })));
        assert!(!starts_hidden(&json!({ "type": "hello" })));
    }

    #[test]
    fn the_reply_never_leaks_what_the_app_or_the_link_said() {
        let reply = handle_with(
            json!({ "type": "activate" }),
            |_| json!({ "ok": false, "reason": "engine said no: --rpc-secret" }),
        );
        assert_eq!(reply, json!({ "ok": false, "reason": "unavailable" }));

        let reply = handle_with(json!({ "type": "add", "url": "https://e/x" }), |payload| {
            assert_eq!(payload["url"], "https://e/x");
            json!({ "ok": true })
        });
        assert_eq!(reply, json!({ "ok": true }));
    }
}
