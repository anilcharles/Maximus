//! Lets AI tools use the editor, through the Model Context Protocol (MCP).
//!
//! A small web server on another thread takes the calls, and the main thread answers them between
//! two frames. So a call sees the editor as a person does, and what it changes can be undone.
//! tools.rs has what can be called.

use std::{
    collections::HashSet,
    convert::Infallible,
    fmt::Write as _,
    fs,
    io::{ErrorKind, Write as _},
    net::{Ipv4Addr, TcpListener},
    path::Path,
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{
    Request, Response, StatusCode, body::Bytes, body::Incoming, header, server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        Tool,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use tokio::sync::oneshot;

use crate::{preferences::Preferences, tools};

/// Where the server listens if nothing else is chosen. Any free number would do.
const PORT: u16 = 47823;
/// How long a call waits for the editor, which lets a person finish typing or moving something.
const PATIENCE: Duration = Duration::from_secs(60);

type Body = BoxBody<Bytes, Infallible>;

/// What the settings show and change. The main loop starts and stops the server to match.
pub struct AiTools {
    pub on: bool,
    pub port: u16,
    /// Goes up to start the server again.
    pub attempt: u32,
    /// The next start makes a new key, so that tools with the old one can't connect any more.
    pub new_key: bool,
    pub state: State,
}

pub enum State {
    Off,
    On { address: String, key: String },
    Failed(String),
}

/// The agents in the editor that have connected, by their numbers.
#[derive(Clone, Default)]
pub struct Connected(Arc<Mutex<HashSet<u32>>>);

impl Connected {
    pub fn has(&self, agent: u32) -> bool {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.contains(&agent)
    }

    /// Remembers who asks. Returns true if it is a new one.
    fn note(&self, request: &Request<Incoming>) -> bool {
        let query = request.uri().query().unwrap_or_default();
        let number = query
            .strip_prefix("agent=")
            .and_then(|text| text.parse().ok());
        number.is_some_and(|number| {
            let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            known.insert(number)
        })
    }
}

impl AiTools {
    pub fn new(preferences: &Preferences) -> Self {
        Self {
            on: preferences.ai_tools,
            port: preferences.ai_port.unwrap_or(PORT),
            attempt: 0,
            new_key: false,
            state: State::Off,
        }
    }

    pub fn unusual_port(&self) -> Option<u16> {
        (self.port != PORT).then_some(self.port)
    }

    /// Describes the server that is needed now, or `None` if it should be off.
    pub fn wanted(&self) -> Option<(u16, u32)> {
        self.on.then_some((self.port, self.attempt))
    }
}

/// The command that connects Claude Code.
pub fn claude_command(address: &str, key: &str) -> String {
    format!(
        "claude mcp add --scope user --transport http maximus {address} \
         --header \"Authorization: Bearer {key}\""
    )
}

/// What most other tools have in their settings file.
pub fn settings_text(address: &str, key: &str) -> String {
    let settings = serde_json::json!({
        "mcpServers": {
            "maximus": {
                "type": "http",
                "url": address,
                "headers": { "Authorization": format!("Bearer {key}") },
            }
        }
    });
    format!("{settings:#}")
}

/// What a tool answers: text, and pictures as PNG files.
pub struct Answer {
    pub text: String,
    pub pictures: Vec<Vec<u8>>,
    /// The answer isn't known yet. The same call has to be made again after this time.
    pub again: Option<Duration>,
}

/// A tool that was called, and waits for an answer.
pub struct Call {
    pub tool: String,
    pub arguments: JsonObject,
    started: oneshot::Sender<()>,
    answer: oneshot::Sender<Result<Answer, String>>,
}

impl Call {
    /// Runs it, unless nobody waits for it any more.
    pub fn run(self, run: impl FnOnce(&str, JsonObject) -> Result<Answer, String>) {
        if self.started.send(()).is_ok() {
            let _ = self.answer.send(run(&self.tool, self.arguments));
        }
    }
}

/// Listens until it is dropped.
pub struct Server {
    pub address: String,
    pub key: String,
    pub agents: Connected,
    calls: mpsc::Receiver<Call>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// `wake` is called from another thread when there is something to answer.
    pub fn start(
        port: u16,
        key: String,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        // Only this computer can reach it.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|error| {
            if error.kind() == ErrorKind::AddrInUse {
                format!(
                    "Port {port} is used by another program, maybe a second Maximus. Close it, or \
                     choose another port."
                )
            } else {
                format!("Could not listen at port {port}: {error}")
            }
        })?;
        let failed = |error: std::io::Error| format!("Could not start the server: {error}");
        listener.set_nonblocking(true).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(failed)?;
        let (sender, calls) = mpsc::channel();
        let editor = Remote {
            calls: sender,
            wake: Arc::new(wake),
        };
        let (stop, stopped) = oneshot::channel();
        let expected = format!("Bearer {key}");
        let agents = Connected::default();
        let known = agents.clone();
        let thread = std::thread::Builder::new()
            .name("mcp".into())
            .spawn(move || {
                runtime.spawn(listen(listener, editor, expected.into(), known));
                // Dropping the runtime ends every connection.
                let _ = runtime.block_on(stopped);
            })
            .map_err(failed)?;
        Ok(Self {
            address: format!("http://127.0.0.1:{port}/mcp"),
            key,
            agents,
            calls,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn next_call(&self) -> Option<Call> {
        self.calls.try_recv().ok()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.take();
        // So that the port is free again.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn listen(listener: TcpListener, editor: Remote, expected: Arc<str>, agents: Connected) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(error) => return log::error!("the MCP server can't listen: {error}"),
    };
    // Each call stands alone, so nothing is kept between them. A web page always says where it
    // comes from, and none may call.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .enforce_origin_validation();
    let wake = editor.wake.clone();
    let sessions = Arc::new(LocalSessionManager::default());
    let service = StreamableHttpService::new(move || Ok(editor.clone()), sessions, config);
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                log::warn!("a connection to the MCP server failed: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let (service, expected) = (service.clone(), expected.clone());
        let (agents, wake) = (agents.clone(), wake.clone());
        let answer = service_fn(move |request: Request<Incoming>| {
            let (service, expected) = (service.clone(), expected.clone());
            let (agents, wake) = (agents.clone(), wake.clone());
            async move {
                Ok::<_, Infallible>(match refusal(&request, &expected) {
                    Some(refusal) => refusal,
                    None => {
                        if agents.note(&request) {
                            wake();
                        }
                        service.handle(request).await
                    }
                })
            }
        });
        tokio::spawn(async move {
            let connection = http1::Builder::new().serve_connection(TokioIo::new(stream), answer);
            if let Err(error) = connection.await {
                log::debug!("a connection to the MCP server ended: {error}");
            }
        });
    }
}

/// The answer to a request at the wrong place or without the key.
fn refusal(request: &Request<Incoming>, expected: &str) -> Option<Response<Body>> {
    let given = request.headers().get(header::AUTHORIZATION);
    let (status, text) = if request.uri().path() != "/mcp" {
        (StatusCode::NOT_FOUND, "There is only /mcp here.")
    } else if !given.is_some_and(|given| same(given.as_bytes(), expected.as_bytes())) {
        (
            StatusCode::UNAUTHORIZED,
            "The key is missing or wrong. Copy it in Maximus: File > Settings > AI Tools.",
        )
    } else {
        return None;
    };
    let mut response = Response::new(Full::new(Bytes::from(text)).boxed());
    *response.status_mut() = status;
    Some(response)
}

/// Compares in a time that doesn't tell how much was right.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

/// The editor, as seen from the server's thread.
#[derive(Clone)]
struct Remote {
    calls: mpsc::Sender<Call>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Remote {
    async fn call(&self, tool: String, arguments: JsonObject) -> Result<Answer, String> {
        let (started, has_started) = oneshot::channel();
        let (answer, answered) = oneshot::channel();
        let call = Call {
            tool,
            arguments,
            started,
            answer,
        };
        let closed = |_| "Maximus was closed, or no longer lets this tool connect.".to_string();
        self.calls.send(call).map_err(|_| closed(()))?;
        (self.wake)();
        match tokio::time::timeout(PATIENCE, has_started).await {
            Ok(started) => started.map_err(|_| closed(()))?,
            Err(_) => {
                return Err(
                    "The editor is busy, so nothing was done. The person may be typing or \
                            moving something. Try again."
                        .into(),
                );
            }
        }
        answered.await.map_err(|_| closed(()))?
    }
}

impl ServerHandler for Remote {
    fn get_info(&self) -> ServerConfig {
        let name = Implementation::new("maximus", env!("CARGO_PKG_VERSION")).with_title("Maximus");
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(name)
            .with_instructions(tools::INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools::list()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools::list().into_iter().find(|tool| tool.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.into_owned();
        if self.get_tool(&name).is_none() {
            let text = format!("unknown tool: {name}");
            return Err(ErrorData::invalid_params(text, None));
        }
        let arguments = request.arguments.unwrap_or_default();
        let start = Instant::now();
        let answer = loop {
            let answer = self.call(name.clone(), arguments.clone()).await;
            // The editor goes on in the meantime.
            match &answer {
                Ok(Answer {
                    again: Some(wait), ..
                }) if start.elapsed() < PATIENCE => {
                    tokio::time::sleep(*wait).await;
                }
                Ok(Answer { again: Some(_), .. }) => {
                    break Err("This takes too long, maybe because another call is at it.".into());
                }
                _ => break answer,
            }
        };
        Ok(match answer {
            Ok(answer) => {
                use base64::Engine;
                let encode = |picture| base64::engine::general_purpose::STANDARD.encode(picture);
                let pictures = answer.pictures.into_iter().map(encode);
                let pictures = pictures.map(|data| ContentBlock::image(data, "image/png"));
                let text = ContentBlock::text(answer.text);
                CallToolResult::success(pictures.chain([text]).collect())
            }
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
        }
        .into())
    }
}

/// The key that tools need to connect. It is kept in a file of its own, which only this user can
/// read, so that they can still connect after a restart.
pub fn key(file: Option<&Path>, new: bool) -> Result<String, String> {
    let known = file.filter(|_| !new).and_then(|file| {
        let text = fs::read_to_string(file).ok()?;
        let text = text.trim();
        let whole = text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        whole.then(|| text.to_string())
    });
    if let Some(known) = known {
        return Ok(known);
    }
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|error| format!("Could not make a key: {error}"))?;
    let key = bytes.iter().fold(String::new(), |mut key, byte| {
        let _ = write!(key, "{byte:02x}");
        key
    });
    if let Some(file) = file {
        save_key(file, &key).map_err(|error| format!("Could not save the key: {error}"))?;
    }
    Ok(key)
}

fn save_key(file: &Path, key: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    // A file that is there already would keep its old permissions.
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    writeln!(options.open(file)?, "{key}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, net::TcpStream, time::Instant};

    fn server() -> Server {
        Server::start(0, "secret".into(), || {}).unwrap()
    }

    /// Sends a request to the server and returns the whole answer.
    fn send(address: &str, headers: &str, body: &str) -> String {
        send_to("/mcp", address, headers, body)
    }

    fn send_to(path: &str, address: &str, headers: &str, body: &str) -> String {
        let host = address.strip_prefix("http://").unwrap();
        let host = host.strip_suffix("/mcp").unwrap();
        let mut stream = TcpStream::connect(host).unwrap();
        let length = body.len();
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             Content-Length: {length}\r\n{headers}\r\n{body}"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    const KEY: &str = "Authorization: Bearer secret\r\n";
    const LIST: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    #[test]
    fn only_tools_with_the_key_can_connect() {
        let server = server();
        let list = |headers: &str| send(&server.address, headers, LIST);
        assert!(list("").starts_with("HTTP/1.1 401"));
        assert!(list("Authorization: Bearer secre\r\n").starts_with("HTTP/1.1 401"));
        let page = format!("{KEY}Origin: http://localhost:3000\r\n");
        assert!(list(&page).starts_with("HTTP/1.1 403"));
        let answer = list(KEY);
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("take_picture"));
    }

    #[test]
    fn agents_are_known_once_they_connect() {
        let server = server();
        let from = |headers| send_to("/mcp?agent=3", &server.address, headers, LIST);
        from("");
        assert!(!server.agents.has(3));
        assert!(from(KEY).starts_with("HTTP/1.1 200"));
        assert!(server.agents.has(3) && !server.agents.has(4));
    }

    #[test]
    fn a_call_is_answered_by_the_editor() {
        let server = server();
        let address = server.address.clone();
        let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":
            {"name":"undo","arguments":{"steps":2}}}"#;
        let client = std::thread::spawn(move || send(&address, KEY, call));
        let start = Instant::now();
        let call = loop {
            if let Some(call) = server.next_call() {
                break call;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        };
        call.run(|tool, given| {
            assert_eq!((tool, &given["steps"]), ("undo", &2.into()));
            Err("nothing to undo".into())
        });
        let answer = client.join().unwrap();
        assert!(answer.contains("nothing to undo") && answer.contains(r#""isError":true"#));
    }

    #[test]
    fn the_port_is_free_again_after_the_server() {
        let first = server();
        let port = first.address.trim_end_matches("/mcp").rsplit(':').next();
        let port = port.unwrap().parse().unwrap();
        let second = Server::start(port, String::new(), || {});
        assert!(second.err().unwrap().contains("another program"));
        drop(first);
        assert!(Server::start(port, String::new(), || {}).is_ok());
    }

    #[test]
    fn a_key_is_kept_until_a_new_one_is_wanted() {
        let folder = std::env::temp_dir().join(format!("maximus-key-{}", std::process::id()));
        let file = folder.join("key");
        let first = key(Some(&file), false).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(key(Some(&file), false).unwrap(), first);
        assert_ne!(key(Some(&file), true).unwrap(), first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
