use grok_dbg::{CommandSpec, Image, Reply, Server, ServerConfig, bridge};
use schemars::JsonSchema;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

#[derive(JsonSchema)]
struct Empty {}

struct Fixture {
    server: Server,
    stop: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
    host: Option<std::thread::JoinHandle<()>>,
}

impl Fixture {
    fn new() -> Self {
        let (client, mut host) = bridge(
            vec![
                CommandSpec::new::<Empty>("machine_status", "Read state", true),
                CommandSpec::new::<Empty>("display_capture", "Capture image", true),
            ],
            || {},
        );
        let server = Server::start(
            ServerConfig {
                socket: Some("127.0.0.1:0".parse().unwrap()),
                mcp: Some("127.0.0.1:0".parse().unwrap()),
            },
            client,
        )
        .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let stopped = stop.clone();
        let count = calls.clone();
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                if let Some(request) = host.try_recv() {
                    request.dispatch(|command| {
                        count.fetch_add(1, Ordering::SeqCst);
                        Ok(Reply {
                            data: json!({"paused": true}),
                            image: (command.name == "display_capture")
                                .then(|| Image::png(b"image-bytes")),
                        })
                    });
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
        Self {
            server,
            stop,
            calls,
            host: Some(thread),
        }
    }

    fn socket(&self) -> BufReader<TcpStream> {
        let stream = TcpStream::connect(self.server.socket.unwrap()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        BufReader::new(stream)
    }

    fn url(&self) -> String {
        format!("http://{}/mcp", self.server.mcp.unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.host.take().unwrap().join().unwrap();
    }
}

fn socket_call(stream: &mut BufReader<TcpStream>, id: u64, name: &str) -> Value {
    writeln!(
        stream.get_mut(),
        "{}",
        json!({
            "version":1,"id":id,"command":{"name":name,"arguments":{}}
        })
    )
    .unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn socket_discovery_and_dispatch_work_without_credentials() {
    let fixture = Fixture::new();
    let mut stream = fixture.socket();
    let commands = socket_call(&mut stream, 1, "commands");
    assert_eq!(commands["result"]["data"][0]["name"], "machine_status");
    let reply = socket_call(&mut stream, 2, "machine_status");
    assert_eq!(reply["id"], 2);
    assert_eq!(reply["result"]["data"]["paused"], true);
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    let unknown = socket_call(&mut stream, 3, "missing");
    assert_eq!(unknown["error"]["code"], "unknown_command");
}

#[tokio::test]
async fn mcp_discovery_and_images_work_without_credentials_and_preserve_origin_validation() {
    let fixture = Fixture::new();
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let call = |method: &str, params: Value| {
        http.post(fixture.url())
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-11-25")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
    };
    let origin = call("tools/list", json!({}))
        .header("Origin", "https://untrusted.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(origin.status(), 403);
    let initialized: Value = call("initialize", json!({
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"grok-dbg-test","version":"1"}
    })).send().await.unwrap().json().await.unwrap();
    assert!(
        initialized["result"]["capabilities"]["tools"].is_object(),
        "{initialized}"
    );
    let tools: Value = call("tools/list", json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        tools["result"]["tools"][0]["name"], "machine_status",
        "{tools}"
    );
    let status: Value = call(
        "tools/call",
        json!({"name":"machine_status","arguments":{}}),
    )
    .send()
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(
        status["result"]["structuredContent"]["paused"], true,
        "{status}"
    );
    let capture: Value = call(
        "tools/call",
        json!({"name":"display_capture","arguments":{}}),
    )
    .send()
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(
        capture["result"]["content"][1]["type"], "image",
        "{capture}"
    );
    assert_eq!(capture["result"]["content"][1]["mimeType"], "image/png");
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn startup_rejects_nonlocal_bind_and_reports_occupied_ports() {
    let (client, _) = bridge(vec![], || {});
    assert!(
        Server::start(
            ServerConfig {
                socket: Some("0.0.0.0:0".parse().unwrap()),
                mcp: None,
            },
            client.clone()
        )
        .is_err()
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(
        Server::start(
            ServerConfig {
                socket: Some(listener.local_addr().unwrap()),
                mcp: None,
            },
            client
        )
        .is_err()
    );
}

#[test]
fn dropping_server_closes_listeners_and_live_connections() {
    let fixture = Fixture::new();
    let address: SocketAddr = fixture.server.socket.unwrap();
    let mut stream = fixture.socket();
    socket_call(&mut stream, 1, "machine_status");
    drop(fixture);
    assert!(TcpStream::connect(address).is_err());
    let mut line = String::new();
    assert_eq!(stream.read_line(&mut line).unwrap(), 0);
}

#[test]
fn malformed_and_oversized_messages_never_reach_the_host() {
    let fixture = Fixture::new();
    let mut stream = fixture.socket();
    writeln!(stream.get_mut(), "{{").unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).unwrap();
    let error: Value = serde_json::from_str(&line).unwrap();
    assert!(error["id"].is_null());
    assert_eq!(error["error"]["code"], "invalid_arguments");
    stream
        .get_mut()
        .write_all(&vec![b'x'; grok_dbg::MAX_MESSAGE_BYTES + 1])
        .unwrap();
    line.clear();
    match stream.read_line(&mut line) {
        Ok(length) => assert_eq!(length, 0),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset),
    }
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
}
