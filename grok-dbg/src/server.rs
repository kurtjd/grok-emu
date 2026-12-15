use crate::{Client, Command, DebugError, MAX_MESSAGE_BYTES};
use axum::Router;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities,
        ServerConfig as McpServerConfig, Tool, ToolAnnotations,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io,
    net::{SocketAddr, TcpListener},
    sync::Arc,
    thread::JoinHandle,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::Semaphore,
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

pub struct ServerConfig {
    pub socket: Option<SocketAddr>,
    pub mcp: Option<SocketAddr>,
}

pub struct Server {
    pub socket: Option<SocketAddr>,
    pub mcp: Option<SocketAddr>,
    cancel: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Bind synchronously so startup failures can be reported by the frontend.
    pub fn start(config: ServerConfig, client: Client) -> io::Result<Self> {
        if config.socket.is_none() && config.mcp.is_none() {
            return Err(io::Error::other("Enable at least one debug transport"));
        }
        let mut names = std::collections::HashSet::new();
        for command in client.commands() {
            if command.name.is_empty()
                || command.name.len() > 128
                || !command
                    .name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
                || command.name == "commands"
                || !names.insert(&command.name)
                || command.input_schema["type"] != "object"
            {
                return Err(io::Error::other(format!(
                    "Invalid or duplicate debug command specification: {}",
                    command.name
                )));
            }
        }
        let bind = |address: SocketAddr| -> io::Result<TcpListener> {
            if !address.ip().is_loopback() {
                return Err(io::Error::other(
                    "Debug servers may only bind to loopback addresses",
                ));
            }
            let listener = TcpListener::bind(address)?;
            listener.set_nonblocking(true)?;
            Ok(listener)
        };
        let socket = config.socket.map(bind).transpose()?;
        let mcp = config.mcp.map(bind).transpose()?;
        let socket_address = socket.as_ref().map(TcpListener::local_addr).transpose()?;
        let mcp_address = mcp.as_ref().map(TcpListener::local_addr).transpose()?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let cancel = CancellationToken::new();
        let shutdown = cancel.clone();
        let wake = client.wake.clone();
        let thread = std::thread::Builder::new()
            .name("grok-dbg".into())
            .spawn(move || {
                let result = runtime.block_on(serve(socket, mcp, client, shutdown));
                if let Err(error) = result {
                    eprintln!("Debug server stopped: {error}");
                }
                wake();
            })?;
        Ok(Self {
            socket: socket_address,
            mcp: mcp_address,
            cancel,
            thread: Some(thread),
        })
    }

    pub fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            eprintln!("Debug server thread panicked");
        }
    }
}

async fn serve(
    socket: Option<TcpListener>,
    mcp: Option<TcpListener>,
    client: Client,
    cancel: CancellationToken,
) -> io::Result<()> {
    let mcp_client = client.clone();
    let tcp = async {
        match socket {
            Some(listener) => socket_server(listener, client.clone(), cancel.clone()).await,
            None => std::future::pending().await,
        }
    };
    let http = async {
        let Some(listener) = mcp else {
            return std::future::pending().await;
        };
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_max_request_body_bytes(MAX_MESSAGE_BYTES)
            .with_cancellation_token(cancel.child_token())
            .enforce_origin_validation();
        let service = StreamableHttpService::new(
            move || Ok(McpHandler(mcp_client.clone())),
            Arc::new(LocalSessionManager::default()),
            config,
        );
        let router = Router::new().nest_service("/mcp", service);
        axum::serve(tokio::net::TcpListener::from_std(listener)?, router).await
    };
    tokio::select! {
        _ = cancel.cancelled() => Ok(()),
        result = tcp => result,
        result = http => result,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SocketRequest {
    version: u32,
    id: u64,
    command: Command,
}

async fn socket_server(
    listener: TcpListener,
    client: Client,
    cancel: CancellationToken,
) -> io::Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let permits = Arc::new(Semaphore::new(16));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            result = connections.join_next(), if !connections.is_empty() => {
                if let Some(Err(error)) = result {
                    eprintln!("Debug socket task failed: {error}");
                }
            }
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    eprintln!("Debug socket connection limit reached");
                    continue;
                };
                let client = client.clone();
                connections.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = socket_connection(stream, &client).await {
                        eprintln!("Debug socket connection closed: {error}");
                    }
                });
            }
        }
    }
}

async fn socket_connection(stream: tokio::net::TcpStream, client: &Client) -> io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    loop {
        let mut bytes = Vec::new();
        let mut bounded = (&mut reader).take((MAX_MESSAGE_BYTES + 1) as u64);
        let read = tokio::time::timeout(
            Duration::from_secs(60),
            bounded.read_until(b'\n', &mut bytes),
        )
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Socket read timed out"))??;
        if read == 0 {
            return Ok(());
        }
        if bytes.len() > MAX_MESSAGE_BYTES || bytes.last() != Some(&b'\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid or oversized debug message",
            ));
        }
        let response = match serde_json::from_slice::<SocketRequest>(&bytes) {
            Err(error) => {
                json!({"version": 1, "id": null, "error": DebugError::invalid(error.to_string())})
            }
            Ok(request) => {
                let result = if request.version != 1 {
                    Err(DebugError::new(
                        "unsupported_version",
                        "Expected debug protocol version 1",
                    ))
                } else if request.command.name == "commands" {
                    Ok(crate::Reply::json(json!(client.commands())))
                } else {
                    client.call(request.command).await
                };
                match result {
                    Ok(reply) => json!({"version": 1, "id": request.id, "result": reply}),
                    Err(error) => json!({"version": 1, "id": request.id, "error": error}),
                }
            }
        };
        let mut bytes = serde_json::to_vec(&response)?;
        bytes.push(b'\n');
        tokio::time::timeout(Duration::from_secs(10), write.write_all(&bytes))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Socket write timed out"))??;
    }
}

#[derive(Clone)]
struct McpHandler(Client);

impl McpHandler {
    fn tools(&self) -> Vec<Tool> {
        self.0
            .commands()
            .iter()
            .map(|command| {
                let schema = command
                    .input_schema
                    .as_object()
                    .expect("schemars generates object schemas")
                    .clone();
                let mut tool = Tool::new(command.name.clone(), command.description.clone(), schema);
                tool.annotations = Some(
                    ToolAnnotations::new()
                        .read_only(command.read_only)
                        .open_world(false),
                );
                tool
            })
            .collect()
    }
}

impl ServerHandler for McpHandler {
    fn get_info(&self) -> McpServerConfig {
        McpServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("grok-dbg", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Use the advertised command schemas. State is owned by the frontend and shared with its local debugger. Honor each command's pause requirements and asynchronous completion semantics.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools().into_iter().find(|tool| tool.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let command = Command {
            name: request.name.into_owned(),
            arguments: Value::Object(request.arguments.unwrap_or_default()),
        };
        let result = tokio::select! {
            _ = context.ct.cancelled() => Err(DebugError::new("cancelled", "The request was cancelled")),
            result = self.0.call(command) => result,
        };
        let result = match result {
            Ok(reply) => {
                let mut result = CallToolResult::structured(reply.data);
                if let Some(image) = reply.image {
                    result
                        .content
                        .push(ContentBlock::image(image.data, image.mime_type));
                }
                result
            }
            Err(error) => CallToolResult::structured_error(json!({"error": error})),
        };
        Ok(result.into())
    }
}
