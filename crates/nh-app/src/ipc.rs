//! Local handover endpoint for the browser helper.
//!
//! The helper runs as the same user, finds the app through a per-user pipe,
//! and presents a token that only the user's account can read. No port, no
//! network listener, no secret in a command line.

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

use crate::app::{AddRequest, Command};

const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
struct HostMessage {
    token: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    referrer: Option<String>,
    #[serde(default, rename = "userAgent", alias = "user_agent")]
    user_agent: Option<String>,
    #[serde(default)]
    cookies: Option<String>,
    #[serde(default)]
    headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    category: Option<String>,
}

#[derive(Debug, Serialize)]
struct HostReply {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

impl HostReply {
    fn ok() -> Self {
        Self {
            ok: true,
            reason: None,
        }
    }

    fn failed(reason: &str) -> Self {
        Self {
            ok: false,
            reason: Some(reason.to_owned()),
        }
    }
}

#[cfg(windows)]
pub fn start(commands: UnboundedSender<Command>, token: String) {
    use tokio::net::windows::named_pipe::ServerOptions;

    let name = format!(r"\\.\pipe\{}", crate::platform::host_pipe_name());
    tokio::spawn(async move {
        loop {
            let server = match ServerOptions::new().create(&name) {
                Ok(server) => server,
                Err(error) => {
                    tracing::warn!(%error, "browser handover endpoint is unavailable");
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    continue;
                }
            };
            if let Err(error) = server.connect().await {
                tracing::debug!(%error, "browser handover connection was not accepted");
                continue;
            }
            tokio::spawn(handle_connection(server, commands.clone(), token.clone()));
        }
    });
}

#[cfg(not(windows))]
pub fn start(_commands: UnboundedSender<Command>, _token: String) {}

#[cfg(windows)]
async fn handle_connection(
    server: tokio::net::windows::named_pipe::NamedPipeServer,
    commands: UnboundedSender<Command>,
    token: String,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let (read, mut write) = tokio::io::split(server);
    let mut reader = BufReader::new(read);
    let mut line = String::new();
    let reply = match tokio::time::timeout(
        std::time::Duration::from_secs(10),
        reader.read_line(&mut line),
    )
    .await
    {
        Ok(Ok(0)) | Ok(Err(_)) => return,
        Err(_) => HostReply::failed("timeout"),
        Ok(Ok(_)) if line.len() > MAX_MESSAGE => HostReply::failed("too-large"),
        Ok(Ok(_)) => match serde_json::from_str::<HostMessage>(&line) {
            Ok(message) if message.token == token && message.kind == "activate" => {
                if commands.send(Command::Activate).is_ok() {
                    HostReply::ok()
                } else {
                    HostReply::failed("unavailable")
                }
            }
            Ok(message) if message.token == token && message.kind == "hello" => {
                if commands.send(Command::BrowserHello).is_ok() {
                    HostReply::ok()
                } else {
                    HostReply::failed("unavailable")
                }
            }
            Ok(message) if message.token == token && message.kind == "add" => {
                let request = AddRequest {
                    url: message.url,
                    category: message.category,
                    filename: message.filename,
                    referrer: message.referrer,
                    user_agent: message.user_agent,
                    cookies: message.cookies,
                    headers: message
                        .headers
                        .into_iter()
                        .filter(|(name, _)| !name.eq_ignore_ascii_case("cookie"))
                        .collect(),
                };
                let (reply, answer) = tokio::sync::oneshot::channel();
                if commands
                    .send(Command::Add {
                        request,
                        reply: Some(reply),
                    })
                    .is_err()
                {
                    HostReply::failed("unavailable")
                } else {
                    match tokio::time::timeout(std::time::Duration::from_secs(20), answer).await {
                        Ok(Ok(Ok(()))) => HostReply::ok(),
                        _ => HostReply::failed("unavailable"),
                    }
                }
            }
            Ok(message) if message.token != token => HostReply::failed("unauthorized"),
            Ok(_) => HostReply::failed("unsupported"),
            Err(_) => HostReply::failed("bad-message"),
        },
    };
    let body = serde_json::to_string(&reply).unwrap_or_else(|_| "{\"ok\":false}".to_owned());
    let _ = write.write_all(body.as_bytes()).await;
    let _ = write.write_all(b"\n").await;
    let _ = write.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_small_and_plain() {
        assert_eq!(
            serde_json::to_string(&HostReply::ok()).unwrap(),
            "{\"ok\":true}"
        );
        assert!(serde_json::to_string(&HostReply::failed("unavailable"))
            .unwrap()
            .contains("unavailable"));
    }

    #[test]
    fn browser_messages_accept_camel_case_fields() {
        let message: HostMessage = serde_json::from_str(
            r#"{"token":"t","type":"add","url":"https://e/x","userAgent":"UA","headers":{"A":"b"}}"#,
        )
        .expect("message should parse");
        assert_eq!(message.user_agent.as_deref(), Some("UA"));
        assert_eq!(message.headers.get("A").map(String::as_str), Some("b"));
    }
}
