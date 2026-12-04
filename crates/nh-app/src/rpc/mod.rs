//! Control channel to the download component (JSON-RPC over WebSocket, local only).
//!
//! One background task owns the socket. Callers send requests through a
//! channel and receive the matching result; push notifications are forwarded
//! to the app so it can refresh the list immediately.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, warn};

/// A push message from the component. `method` is internal and never shown.
#[derive(Debug, Clone)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

/// Why a call did not return a value.  A refusal is an answer and must not be
/// treated as a stuck process; silence is what the app recovers from.
#[derive(Debug)]
pub enum CallFailure {
    Refused(anyhow::Error),
    Silent,
}

/// Build a JSON-RPC request with the session secret as the first parameter.
pub fn request(id: u64, method: &str, secret: &str, params: Vec<Value>) -> Value {
    let mut all = vec![json!(format!("token:{secret}"))];
    all.extend(params);
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": all,
    })
}

struct Command {
    id: u64,
    method: String,
    params: Vec<Value>,
    reply: oneshot::Sender<Result<Value>>,
}

/// A cheap handle to the background socket task.
#[derive(Clone)]
pub struct RpcClient {
    tx: mpsc::Sender<Command>,
    next_id: Arc<AtomicU64>,
}

impl RpcClient {
    /// Connect to a local control endpoint. The caller retries on failure.
    pub async fn connect(
        port: u16,
        secret: String,
        notifications: mpsc::UnboundedSender<Notification>,
    ) -> Result<Self> {
        let url = format!("ws://127.0.0.1:{port}/jsonrpc");
        let socket = tokio::time::timeout(
            Duration::from_secs(3),
            tokio_tungstenite::connect_async(url.as_str()),
        )
        .await
        .map_err(|_| anyhow!("timed out opening the control channel"))?
        .context("opening the control channel")?
        .0;

        let (tx, rx) = mpsc::channel(32);
        tokio::spawn(run_socket(socket, secret, rx, notifications));
        Ok(Self {
            tx,
            next_id: Arc::new(AtomicU64::new(1)),
        })
    }

    /// Send one request with a caller-chosen deadline. Polling and watchdog
    /// calls use a short one so a blocked process is noticed quickly.
    pub async fn call_timeout(
        &self,
        method: &str,
        params: Vec<Value>,
        timeout: Duration,
    ) -> Result<Value> {
        match self.call_checked(method, params, timeout).await {
            Ok(value) => Ok(value),
            Err(CallFailure::Refused(error)) => Err(error),
            Err(CallFailure::Silent) => Err(anyhow!("the control channel did not answer in time")),
        }
    }

    /// Like [`Self::call_timeout`], but tells a refusal apart from silence.
    /// User actions need that difference: a refusal is an answer and leaves
    /// the process alone, while silence means it must be stopped and restarted.
    pub async fn call_checked(
        &self,
        method: &str,
        params: Vec<Value>,
        timeout: Duration,
    ) -> std::result::Result<Value, CallFailure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = oneshot::channel();
        if self
            .tx
            .send(Command {
                id,
                method: method.to_owned(),
                params,
                reply,
            })
            .await
            .is_err()
        {
            return Err(CallFailure::Silent);
        }
        match tokio::time::timeout(timeout, answer).await {
            Err(_) => Err(CallFailure::Silent),
            Ok(Err(_)) => Err(CallFailure::Silent),
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(error))) => Err(CallFailure::Refused(error)),
        }
    }
}

async fn run_socket(
    mut socket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    secret: String,
    mut commands: mpsc::Receiver<Command>,
    notifications: mpsc::UnboundedSender<Notification>,
) {
    let mut pending: HashMap<u64, oneshot::Sender<Result<Value>>> = HashMap::new();

    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { break };
                // A caller that timed out dropped its receiver; don't keep
                // the reply slot for an answer nobody will read.
                pending.retain(|_, reply| !reply.is_closed());
                let body = request(command.id, &command.method, &secret, command.params);
                if let Err(error) = socket.send(Message::Text(body.to_string().into())).await {
                    let _ = command.reply.send(Err(anyhow!("sending a request failed: {error}")));
                    break;
                }
                pending.insert(command.id, command.reply);
            }
            message = socket.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => handle_text(&text, &mut pending, &notifications),
                    Some(Ok(Message::Ping(payload))) => {
                        if let Err(error) = socket.send(Message::Pong(payload)).await {
                            debug!(%error, "replying to a control channel ping failed");
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(error)) => {
                        warn!(%error, "control channel read failed");
                        break;
                    }
                }
            }
        }
    }

    for (_, reply) in pending {
        let _ = reply.send(Err(anyhow!("the control channel closed")));
    }
    warn!("control channel closed");
}

fn handle_text(
    text: &str,
    pending: &mut HashMap<u64, oneshot::Sender<Result<Value>>>,
    notifications: &mpsc::UnboundedSender<Notification>,
) {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        warn!("control channel sent an unreadable message");
        return;
    };

    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        if let Some(reply) = pending.remove(&id) {
            let _ = reply.send(result_from_response(&value));
        }
        return;
    }

    let method = value.get("method").and_then(Value::as_str);
    if let Some(method) = method {
        let notification = Notification {
            method: method.to_owned(),
            params: value.get("params").cloned().unwrap_or(Value::Null),
        };
        let _ = notifications.send(notification);
    }
}

fn result_from_response(value: &Value) -> Result<Value> {
    if let Some(error) = value.get("error") {
        let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("request failed");
        bail!("download component error {code}: {message}");
    }
    Ok(value.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_is_the_first_param() {
        let req = request(1, "aria2.tellActive", "abc", vec![]);
        assert_eq!(req["params"][0], "token:abc");
        assert_eq!(req["method"], "aria2.tellActive");
        assert_eq!(req["id"], 1);
    }

    #[test]
    fn responses_unwrap_results_and_preserve_errors() {
        let ok = json!({ "id": 1, "result": { "version": "1.37.0" } });
        assert_eq!(result_from_response(&ok).unwrap()["version"], "1.37.0");

        let error = json!({ "id": 1, "error": { "code": 1, "message": "Unauthorized" } });
        let text = result_from_response(&error).unwrap_err().to_string();
        assert!(text.contains("Unauthorized"));
    }

    #[tokio::test]
    async fn a_server_that_never_answers_is_reported_as_silent() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("fake control socket");
        let port = listener.local_addr().expect("fake port").port();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("fake connection");
            let mut socket = tokio_tungstenite::accept_async(stream)
                .await
                .expect("fake handshake");
            // Keep the socket open and read every request, but never answer.
            while let Some(Ok(_)) = socket.next().await {}
        });

        let (notifications, _received) = mpsc::unbounded_channel();
        let client = RpcClient::connect(port, "secret".to_owned(), notifications)
            .await
            .expect("connect");
        match client
            .call_checked("aria2.getVersion", Vec::new(), Duration::from_millis(100))
            .await
        {
            Err(CallFailure::Silent) => {}
            other => panic!("expected silence, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_server_refusal_is_not_mistaken_for_silence() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("fake control socket");
        let port = listener.local_addr().expect("fake port").port();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("fake connection");
            let mut socket = tokio_tungstenite::accept_async(stream)
                .await
                .expect("fake handshake");
            let request = socket.next().await.expect("request").expect("read");
            let Message::Text(text) = request else {
                panic!("expected a text request");
            };
            let value: Value = serde_json::from_str(&text).expect("request json");
            let reply = json!({
                "jsonrpc": "2.0",
                "id": value.get("id").cloned().unwrap_or(json!(1)),
                "error": { "code": 1, "message": "Unauthorized" }
            });
            socket
                .send(Message::Text(reply.to_string().into()))
                .await
                .expect("reply");
        });

        let (notifications, _received) = mpsc::unbounded_channel();
        let client = RpcClient::connect(port, "secret".to_owned(), notifications)
            .await
            .expect("connect");
        match client
            .call_checked("aria2.pause", Vec::new(), Duration::from_secs(1))
            .await
        {
            Err(CallFailure::Refused(error)) => {
                assert!(error.to_string().contains("Unauthorized"));
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
}
