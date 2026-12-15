//! Transport-independent emulator commands and a frontend-owned request bridge.
//!
//! The server never owns or borrows an emulator. Drain [`Host`] on its owning
//! thread, including while paused, and use the same handlers as the local UI.

mod server;

pub use server::{Server, ServerConfig};

use base64::{Engine, engine::general_purpose::STANDARD};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

pub const MAX_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: bool,
}

impl CommandSpec {
    pub fn new<A: JsonSchema>(name: &str, description: &str, read_only: bool) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema: schemars::schema_for!(A).to_value(),
            read_only,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub name: String,
    #[serde(default = "empty_arguments")]
    pub arguments: Value,
}

fn empty_arguments() -> Value {
    serde_json::json!({})
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DebugError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl DebugError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_arguments", message)
    }
}

impl std::fmt::Display for DebugError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for DebugError {}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Image {
    pub mime_type: String,
    pub data: String,
}

impl Image {
    pub fn png(bytes: &[u8]) -> Self {
        Self {
            mime_type: "image/png".into(),
            data: STANDARD.encode(bytes),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reply {
    pub data: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
}

impl Reply {
    pub fn json(data: Value) -> Self {
        Self { data, image: None }
    }
}

pub type CommandResult = Result<Reply, DebugError>;

pub struct PendingCommand {
    pub command: Command,
    deadline: Instant,
    response: oneshot::Sender<CommandResult>,
}

impl PendingCommand {
    /// Check immediately before dispatch; expired requests must not mutate state.
    pub fn is_cancelled(&self) -> bool {
        self.response.is_closed() || Instant::now() >= self.deadline
    }

    pub fn respond(self, result: CommandResult) {
        // A caller can disconnect after the command has already taken effect.
        let _ = self.response.send(result);
    }

    pub fn dispatch(self, handler: impl FnOnce(Command) -> CommandResult) {
        if self.is_cancelled() {
            return;
        }
        let result = handler(self.command);
        let _ = self.response.send(result);
    }
}

pub struct Host {
    receiver: mpsc::Receiver<PendingCommand>,
}

impl Host {
    pub fn try_recv(&mut self) -> Option<PendingCommand> {
        while let Ok(request) = self.receiver.try_recv() {
            if !request.is_cancelled() {
                return Some(request);
            }
        }
        None
    }
}

#[derive(Clone)]
pub struct Client {
    sender: mpsc::Sender<PendingCommand>,
    commands: Arc<[CommandSpec]>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

pub fn bridge(
    commands: Vec<CommandSpec>,
    wake: impl Fn() + Send + Sync + 'static,
) -> (Client, Host) {
    let (sender, receiver) = mpsc::channel(32);
    (
        Client {
            sender,
            commands: commands.into(),
            wake: Arc::new(wake),
        },
        Host { receiver },
    )
}

impl Client {
    pub fn commands(&self) -> &[CommandSpec] {
        &self.commands
    }

    pub async fn call(&self, command: Command) -> CommandResult {
        if !self.commands.iter().any(|spec| spec.name == command.name) {
            return Err(DebugError::new("unknown_command", command.name));
        }
        if !command.arguments.is_object() {
            return Err(DebugError::invalid("arguments must be a JSON object"));
        }
        let (response, receive) = oneshot::channel();
        self.sender
            .try_send(PendingCommand {
                command,
                deadline: Instant::now() + REQUEST_TIMEOUT,
                response,
            })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => {
                    DebugError::new("busy", "The emulator command queue is full")
                }
                mpsc::error::TrySendError::Closed(_) => {
                    DebugError::new("unavailable", "The emulator has shut down")
                }
            })?;
        (self.wake)();
        match tokio::time::timeout(REQUEST_TIMEOUT, receive).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(DebugError::new("unavailable", "The emulator has shut down")),
            Err(_) => Err(DebugError::new(
                "timeout",
                "The frontend did not respond; inspect state before retrying a mutation",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(JsonSchema)]
    struct NoArgs {}

    #[tokio::test]
    async fn bridge_wakes_host_and_returns_its_result() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = wakes.clone();
        let (client, mut host) = bridge(
            vec![CommandSpec::new::<NoArgs>("status", "Read state", true)],
            move || {
                count.fetch_add(1, Ordering::SeqCst);
            },
        );
        let call = tokio::spawn(async move {
            client
                .call(Command {
                    name: "status".into(),
                    arguments: json!({}),
                })
                .await
        });
        tokio::task::yield_now().await;
        let request = host.try_recv().unwrap();
        assert_eq!(request.command.name, "status");
        request.respond(Ok(Reply::json(json!({"paused": true}))));
        assert_eq!(call.await.unwrap().unwrap().data, json!({"paused": true}));
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn cancelled_requests_are_not_dispatched() {
        let (client, mut host) = bridge(
            vec![CommandSpec::new::<NoArgs>("reset", "Reset", false)],
            || {},
        );
        let call = tokio::spawn(async move {
            client
                .call(Command {
                    name: "reset".into(),
                    arguments: json!({}),
                })
                .await
        });
        tokio::task::yield_now().await;
        call.abort();
        let _ = call.await;
        assert!(host.try_recv().is_none());
    }
}
