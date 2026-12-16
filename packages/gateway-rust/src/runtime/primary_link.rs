//! The configured primary owns remote admission and filesystem grants. This
//! environment-configured link stays read-only. The explicit node command
//! pairs with one authenticated primary without starting an HTTP listener.
mod command;
#[cfg(target_os = "linux")]
mod commands;
#[cfg(target_os = "linux")]
mod files;
#[cfg(unix)]
mod terminals;
use super::{
    application::local_filesystem_environment, blocking::BlockingLane,
    git_mount::read_device_inventory,
};
use crate::{
    app_config::AppConfig,
    execution::process_runner::ProcessPool,
    routes::filesystem::{BrowseEnvironment, absolute, local_browse, local_roots},
    services::primary_link::{
        INITIAL_RECONNECT_DELAY_MS, Inbound, MAX_RECONNECT_DELAY_MS, ResponseKind, browse_response,
        credential_path, detect_platform, error_response, generate_node_id, hello_payload,
        next_reconnect_delay, node_id_path, node_name, paired_token, parse_inbound,
        register_node_payload, result_response, roots_response, to_ws_url,
    },
    state_directory::state_directory,
};
pub use command::node;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    num::NonZeroU16,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use url::Url;
use uuid::Uuid;

const IO_TIMEOUT: Duration = Duration::from_secs(8);
const IDLE_BEFORE_PING: Duration = Duration::from_secs(30);
const MAX_INBOUND_BYTES: usize = 64 * 1024;
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct PrimaryLink {
    endpoint: Url,
    pairing_path: PathBuf,
    configured_token: String,
    id: String,
    hello: Value,
    registration: Value,
    environment: BrowseEnvironment,
    filesystem_lane: BlockingLane,
    git_processes: ProcessPool,
}

impl PrimaryLink {
    pub fn from_config(config: AppConfig) -> io::Result<Option<Self>> {
        if config.primary_gateway.is_empty() {
            return if config.node_only {
                Err(io::Error::other(
                    "JAIT_NODE_ONLY requires JAIT_PRIMARY_GATEWAY",
                ))
            } else {
                Ok(None)
            };
        }
        let endpoint = primary_endpoint(&config.primary_gateway)?;
        let environment = local_filesystem_environment(&std::env::current_dir()?);
        let state = state_directory(
            &environment.home,
            std::env::var("JAIT_STATE_DIR").ok().as_deref(),
        )
        .map_err(io::Error::other)?;
        let id = persisted_node_id(&node_id_path(&state)).map_err(|_| {
            io::Error::other("Could not load or persist primary link node identity")
        })?;
        let name = node_name(Some(&config.node_name), &environment.hostname);
        let platform = detect_platform(&environment.platform);
        let mut hello = hello_payload(&id, &name, platform, &[]);
        hello["capabilities"]["surfaces"] = json!(["filesystem"]);
        hello["capabilities"]["tools"] = json!([]);
        let mut registration = register_node_payload(&id, &name, platform, &[]);
        registration["confirmRegistration"] = json!(true);
        Ok(Some(Self {
            endpoint,
            pairing_path: credential_path(&state, &config.primary_gateway),
            configured_token: config.primary_token,
            id,
            hello: json!({"type":"node.hello","payload":hello}),
            registration: json!({"type":"fs.register-node","payload":registration}),
            environment,
            filesystem_lane: BlockingLane::new(NonZeroU16::MIN),
            git_processes: ProcessPool::new(NonZeroU16::MIN),
        }))
    }

    /// The entrypoint owns this future. Dropping it closes the current socket
    /// and cancels any in-flight reconnect or send. Each socket is used in order.
    pub async fn run(self) -> ! {
        let mut backoff = INITIAL_RECONNECT_DELAY_MS;
        loop {
            if let Ok(mut socket) = self.connect().await
                && self.register(&mut socket, None).await.is_ok()
            {
                backoff = INITIAL_RECONNECT_DELAY_MS;
                eprintln!("{}", json!({"event":"primary-link.registered"}));
                self.serve_socket(&mut socket, false).await;
                eprintln!("{}", json!({"event":"primary-link.disconnected"}));
            } else {
                eprintln!("{}", json!({"event":"primary-link.unavailable"}));
            }
            tokio::time::sleep(Duration::from_millis(backoff)).await;
            backoff = next_reconnect_delay(backoff, MAX_RECONNECT_DELAY_MS);
        }
    }

    async fn connect(&self) -> Result<Socket, ()> {
        let stored = tokio::fs::read_to_string(&self.pairing_path).await.ok();
        let token = paired_token(stored.as_deref(), &self.id, Some(&self.configured_token))
            .filter(|value| !value.is_empty())
            .ok_or(())?;
        self.open_socket(&token, false).await
    }

    async fn open_socket(&self, token: &str, bearer: bool) -> Result<Socket, ()> {
        use tokio_tungstenite::tungstenite::{
            client::IntoClientRequest,
            http::{HeaderValue, header::AUTHORIZATION},
        };
        let mut endpoint = self.endpoint.clone();
        if !bearer {
            endpoint.query_pairs_mut().append_pair("token", token);
        }
        let mut request = endpoint.as_str().into_client_request().map_err(|_| ())?;
        if bearer {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| ())?;
            value.set_sensitive(true);
            request.headers_mut().insert(AUTHORIZATION, value);
        }
        // The explicit CLI accepts up to 1 MiB of terminal input, including
        // the worst-case JSON escaping and envelope. Other links stay small.
        let limit = if bearer && cfg!(unix) {
            6 * 1024 * 1024 + MAX_INBOUND_BYTES
        } else {
            MAX_INBOUND_BYTES
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(limit))
            .max_frame_size(Some(limit));
        // Socket errors can include the request URL. Only log static events.
        timeout(
            IO_TIMEOUT,
            connect_async_with_config(request, Some(config), true),
        )
        .await
        .map_err(|_| ())?
        .map(|(socket, _)| socket)
        .map_err(|_| ())
    }

    async fn register(
        &self,
        socket: &mut Socket,
        command_token: Option<&str>,
    ) -> Result<Option<String>, ()> {
        timeout(IO_TIMEOUT, async {
            // The explicit CLI must see authenticated admission before disclosing
            // any machine identity. Legacy links can send hello immediately.
            if command_token.is_some() {
                let ready = registration_message(socket).await?;
                if ready["type"] != "session.created" || ready["payload"]["authenticated"] != true {
                    return Err(());
                }
            }
            send(socket, &self.hello).await?;
            send(socket, &self.registration).await?;
            let mut issued = None;
            loop {
                let message = registration_message(socket).await?;
                let payload = &message["payload"];
                match message["type"].as_str() {
                    Some("node.credential") => {
                        let token = payload["credential"].as_str().ok_or(())?;
                        if payload["nodeId"] != self.id
                            || !command::is_credential(token)
                            || issued.is_some()
                        {
                            return Err(());
                        }
                        issued = Some(token.to_owned());
                    }
                    Some("node.registration") => {
                        if payload["id"] != self.id || payload["ok"] != true {
                            return Err(());
                        }
                        break;
                    }
                    Some("error") => return Err(()),
                    _ => {}
                }
            }
            // Never replace a working credential on a failed registration or
            // save the user access token, even if the primary responds early.
            if let Some(token) = command_token
                && issued.is_none()
            {
                if !command::is_credential(token) {
                    return Err(());
                }
                return Ok(None);
            }
            if let Some(token) = &issued {
                self.save_credential(token).await?;
            }
            Ok(issued)
        })
        .await
        .map_err(|_| ())?
    }

    async fn save_credential(&self, token: &str) -> Result<(), ()> {
        let path = self.pairing_path.clone();
        let contents = json!({"nodeId":self.id,"credential":token}).to_string();
        self.filesystem_lane
            .run(move || write_private(&path, &contents))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())
    }

    async fn serve_socket(&self, socket: &mut Socket, _explicit: bool) {
        #[cfg(unix)]
        let mut device = _explicit.then(|| terminals::Terminals::new(&self.id));
        #[cfg(target_os = "linux")]
        let mut commands = commands::Commands::new();
        let mut deadline = tokio::time::Instant::now() + IDLE_BEFORE_PING;
        let mut waiting = false;
        loop {
            let frame = tokio::time::timeout_at(deadline, socket.next());
            #[cfg(unix)]
            let frame = if let Some(terminals) = device.as_mut() {
                #[cfg(target_os = "linux")]
                let command = commands.next();
                #[cfg(not(target_os = "linux"))]
                let command = std::future::pending::<Option<Value>>();
                tokio::select! {
                    incoming = frame => incoming,
                    completed=command=>{
                        let Some(message)=completed else {break;};
                        if send(socket,&message).await.is_err(){break;}
                        continue;
                    }
                    event = terminals.output.recv() => {
                        let Some(event) = event else { break };
                        if let Some(message) = terminals.event(event).await
                            && send(socket, &message).await.is_err() { break; }
                        continue;
                    }
                }
            } else {
                frame.await
            };
            #[cfg(not(unix))]
            let frame = frame.await;
            let frame = match frame {
                Ok(Some(Ok(frame))) => frame,
                Err(_) if !waiting => {
                    if !matches!(
                        timeout(IO_TIMEOUT, socket.send(Message::Ping(Vec::new().into()))).await,
                        Ok(Ok(()))
                    ) {
                        break;
                    }
                    waiting = true;
                    deadline = tokio::time::Instant::now() + IO_TIMEOUT;
                    continue;
                }
                _ => break,
            };
            waiting = false;
            deadline = tokio::time::Instant::now() + IDLE_BEFORE_PING;
            match frame {
                Message::Text(text) => {
                    let Ok(message) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if text.len() > MAX_INBOUND_BYTES
                        && !matches!(
                            message["type"].as_str(),
                            Some("terminal.op-request" | "tool.op-request" | "fs.op-request")
                        )
                    {
                        break;
                    }
                    #[cfg(unix)]
                    if device.is_some()
                        && message["type"] == "nodes.permissions"
                        && message["payload"]["nodes"].as_array().is_some_and(|nodes| {
                            nodes.iter().any(|node| {
                                node["id"] == self.id && node["permissions"]["terminal"] == false
                            })
                        })
                    {
                        // Closing the old receiver first drops stale output
                        // and stops every shell before newly granted work.
                        #[cfg(target_os = "linux")]
                        {
                            commands = commands::Commands::new();
                        }
                        drop(device.take());
                        device = Some(terminals::Terminals::new(&self.id));
                        continue;
                    }
                    #[cfg(target_os = "linux")]
                    if _explicit && message["type"] == "tool.op-cancel" {
                        if let Some(id) = message["payload"]["requestId"].as_str() {
                            commands.cancel(id);
                        }
                        continue;
                    }
                    let reply = match parse_inbound(&message) {
                        #[cfg(unix)]
                        Inbound::TerminalOpRequest {
                            request_id,
                            op,
                            params,
                        } => match &device {
                            Some(terminals) => terminals.reply(request_id, &op, params).await,
                            None => None,
                        },
                        #[cfg(target_os = "linux")]
                        Inbound::ToolOpRequest {
                            request_id: Some(request),
                            tool,
                            args,
                            project_root,
                            background_id,
                        } if _explicit
                            && request
                                .as_str()
                                .is_some_and(|s| !s.is_empty() && s.len() <= 256) =>
                        {
                            let id = request.as_str().expect("checked request");
                            if matches!(tool.as_str(), "terminal.run" | "execute" | "jait.terminal")
                            {
                                commands
                                    .start(self, id, args, project_root, background_id)
                                    .await
                            } else if tool == "os.query" && background_id.is_none() {
                                Some(commands::os_query(id))
                            } else if !files::TOOLS.contains(&tool.as_str())
                                || background_id.is_some()
                            {
                                Some(error_response(
                                    ResponseKind::ToolOp,
                                    Some(request),
                                    "Unsupported device tool",
                                ))
                            } else {
                                Some(
                                    self.files(
                                        ResponseKind::ToolOp,
                                        request,
                                        tool,
                                        args,
                                        project_root,
                                    )
                                    .await,
                                )
                            }
                        }
                        #[cfg(target_os = "linux")]
                        Inbound::FsOpRequest {
                            request_id: Some(request),
                            op,
                            args,
                        } if _explicit
                            && !matches!(op.as_str(), "exists" | "git-inventory")
                            && request
                                .as_str()
                                .is_some_and(|s| !s.is_empty() && s.len() <= 256) =>
                        {
                            // Discovery has its own read-only path. File contents
                            // and mutations require an explicit project boundary.
                            let root = args
                                .get("projectRoot")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            Some(
                                self.files(ResponseKind::FsOp, request, op, args, root)
                                    .await,
                            )
                        }
                        inbound => self.reply(inbound).await,
                    };
                    if let Some(reply) = reply
                        && send(socket, &reply).await.is_err()
                    {
                        break;
                    }
                }
                Message::Ping(_) => {
                    if !matches!(timeout(IO_TIMEOUT, socket.flush()).await, Ok(Ok(()))) {
                        break;
                    }
                }
                Message::Close(_) => {
                    let _ = timeout(IO_TIMEOUT, socket.flush()).await;
                    break;
                }
                _ => {}
            }
        }
    }

    async fn reply(&self, inbound: Inbound) -> Option<Value> {
        match inbound {
            Inbound::FsRootsRequest {
                request_id: Some(request_id),
            } => Some(roots_response(
                Some(request_id),
                local_roots(&self.environment),
            )),
            Inbound::FsBrowseRequest {
                request_id: Some(request_id),
                path,
            } => {
                let environment = self.environment.clone();
                let result = timeout(
                    IO_TIMEOUT,
                    self.filesystem_lane.run(move || {
                        let path = if path == "~" {
                            Value::Null
                        } else {
                            Value::String(path)
                        };
                        local_browse(&environment, &path)
                    }),
                )
                .await;
                let request_id = Some(request_id);
                Some(match result {
                    Ok(Ok(Ok(result))) => browse_response(request_id, result),
                    Ok(Ok(Err((_, error)))) => {
                        error_response(ResponseKind::FsBrowse, request_id, &error)
                    }
                    _ => error_response(
                        ResponseKind::FsBrowse,
                        request_id,
                        "Filesystem browse unavailable",
                    ),
                })
            }
            Inbound::FsOpRequest {
                request_id: Some(request_id),
                op,
                args,
            } if op == "exists" => {
                let request_id = Some(request_id);
                let Some(path) = args
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|path| !path.is_empty() && !path.contains('\0'))
                else {
                    return Some(error_response(
                        ResponseKind::FsOp,
                        request_id,
                        "Invalid existence path",
                    ));
                };
                let path = absolute(&self.environment.cwd, path);
                let result =
                    timeout(IO_TIMEOUT, self.filesystem_lane.run(move || path.exists())).await;
                Some(match result {
                    Ok(Ok(exists)) => {
                        result_response(ResponseKind::FsOp, request_id, json!(exists))
                    }
                    _ => error_response(
                        ResponseKind::FsOp,
                        request_id,
                        "Filesystem existence check unavailable",
                    ),
                })
            }
            Inbound::FsOpRequest {
                request_id: Some(request_id),
                op,
                args,
            } if op == "git-inventory" => {
                let request_id = Some(request_id);
                let result = match args.get("path").and_then(Value::as_str) {
                    Some(path) if Path::new(path).is_absolute() && !path.contains('\0') => {
                        read_device_inventory(&self.git_processes, PathBuf::from(path)).await
                    }
                    _ => Err("Invalid device repository path"),
                };
                Some(match result {
                    Ok(inventory) => result_response(ResponseKind::FsOp, request_id, inventory),
                    Err(error) => error_response(ResponseKind::FsOp, request_id, error),
                })
            }
            _ => None,
        }
    }
}

async fn registration_message(socket: &mut Socket) -> Result<Value, ()> {
    while let Some(frame) = socket.next().await {
        match frame.map_err(|_| ())? {
            Message::Text(text) => return serde_json::from_str(&text).map_err(|_| ()),
            Message::Ping(_) => socket.flush().await.map_err(|_| ())?,
            Message::Close(_) => break,
            _ => {}
        }
    }
    Err(())
}

async fn send(socket: &mut Socket, message: &Value) -> Result<(), ()> {
    timeout(
        IO_TIMEOUT,
        socket.send(Message::Text(message.to_string().into())),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())
}

fn primary_endpoint(configured: &str) -> io::Result<Url> {
    let invalid = || {
        io::Error::other(
            "JAIT_PRIMARY_GATEWAY must be a WebSocket endpoint without credentials, query, or fragment",
        )
    };
    if let Some((scheme, _)) = configured.split_once("://")
        && !["ws", "wss", "http", "https"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    {
        return Err(invalid());
    }
    let mut endpoint = Url::parse(&to_ws_url(configured, None)).map_err(|_| invalid())?;
    if endpoint.host().is_none()
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
    {
        return Err(invalid());
    }
    if endpoint.path() == "/" {
        endpoint.set_path("/ws");
    }
    Ok(endpoint)
}

fn persisted_node_id(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(contents) if !crate::text::js_trim(&contents).is_empty() => {
            return Ok(crate::text::js_trim(&contents).to_owned());
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let id = generate_node_id(&Uuid::new_v4().to_string());
    write_private(path, &id)?;
    Ok(id)
}

fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    let parent = path.parent().expect("state file has a parent");
    let mut directory = fs::DirBuilder::new();
    directory.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.create(parent)?;
    let pending = parent.join(format!(".primary-link-{}", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&pending)?;
    let result = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&pending, path));
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}
