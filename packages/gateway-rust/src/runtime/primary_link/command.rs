//! Standalone pairing for a device. No HTTP listener, application database or
//! provider selection is needed here. A bootstrap token is used just once.
mod console;
mod state;

use super::{
    INITIAL_RECONNECT_DELAY_MS, MAX_RECONNECT_DELAY_MS, PrimaryLink, Socket, next_reconnect_delay,
    paired_token, state_directory, write_private,
};
use crate::text::js_trim;
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, io, time::Duration};
use url::{Host, Url};

const USAGE: &str = "Usage: jait-gateway node [gateway-url] [--name <name>] [--pair]

Connect this computer to a Jait gateway. The first connection asks you to sign in.
Run the command again to reconnect. Press Ctrl+C to stop.

  --name <name>  Name shown on the gateway (defaults to this computer's hostname)
  --pair         Sign in again to replace this gateway's saved credential

  JAIT_PRIMARY_GATEWAY  Set a gateway URL for unattended runs
  JAIT_PRIMARY_TOKEN    Pair with an existing gateway access token
  JAIT_NODE_NAME        Set the node name when --name is omitted
  JAIT_STATE_DIR        Override the local node state directory";

#[derive(Default)]
struct Options {
    gateway: Option<String>,
    name: Option<String>,
    pair: bool,
}

impl Options {
    fn parse(args: impl Iterator<Item = OsString>) -> io::Result<Option<Self>> {
        let invalid = || {
            io::Error::other("Invalid node arguments. Run 'jait-gateway node --help' for usage.")
        };
        let mut options = Self::default();
        let mut args = args.map(|arg| arg.into_string().map_err(|_| invalid()));
        while let Some(arg) = args.next() {
            let arg = arg?;
            match arg.as_str() {
                "-h" | "--help" => return Ok(None),
                "--pair" => options.pair = true,
                "--name" => {
                    let name = args.next().ok_or_else(invalid)??;
                    let name = js_trim(&name);
                    if name.is_empty()
                        || name.starts_with('-')
                        || name.chars().any(char::is_control)
                    {
                        return Err(invalid());
                    }
                    options.name = Some(name.to_string());
                }
                other if !other.starts_with('-') && options.gateway.is_none() => {
                    options.gateway = Some(other.to_string());
                }
                _ => return Err(invalid()),
            }
        }
        Ok(Some(options))
    }
}

fn gateway_url(value: &str) -> io::Result<Url> {
    let invalid =
        || io::Error::other("Enter a gateway URL without credentials, a query, or a fragment.");
    let value = js_trim(value);
    if value.is_empty() || value.contains(['?', '#', '\\']) || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    let mut url = if value.contains("://") {
        Url::parse(value)
    } else {
        Url::parse(&format!("https://{value}"))
    }
    .map_err(|_| invalid())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid());
    }
    let local = match url.host().ok_or_else(invalid)? {
        Host::Domain(host) => host == "localhost",
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    };
    let scheme = match url.scheme() {
        "wss" | "https" => "wss",
        "ws" | "http" if local => "ws",
        _ => {
            return Err(io::Error::other(
                "Use an HTTPS or WSS gateway URL. HTTP and WS are allowed only on loopback.",
            ));
        }
    };
    url.set_scheme(scheme).map_err(|_| invalid())?;
    let path = url.path().trim_end_matches('/');
    let path = if path.ends_with("/ws") {
        path.to_string()
    } else {
        format!("{path}/ws")
    };
    url.set_path(&path);
    Ok(url)
}

pub(super) fn is_credential(value: &str) -> bool {
    value.strip_prefix("jait-node-").is_some_and(|id| {
        !id.is_empty()
            && id.len() <= 512
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    gateway: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    node_name: Option<String>,
}

async fn selected_token(
    link: &PrimaryLink,
    options: &Options,
    configured: &str,
    token: String,
) -> io::Result<String> {
    let stored = state::read(&link.pairing_path)?;
    if !options.pair
        && let Some(credential) =
            paired_token(stored.as_deref(), &link.id, None).filter(|s| is_credential(s))
    {
        return Ok(credential);
    }
    if !token.is_empty() {
        if configured.is_empty() && options.gateway.is_none() {
            return Err(io::Error::other(
                "Pass a gateway URL explicitly when using JAIT_PRIMARY_TOKEN.",
            ));
        }
        if !configured.is_empty() && gateway_url(configured)? != link.endpoint {
            return Err(io::Error::other(
                "The gateway URL differs from JAIT_PRIMARY_GATEWAY. Clear JAIT_PRIMARY_TOKEN before pairing another gateway.",
            ));
        }
        return Ok(token);
    }
    console::sign_in(&link.endpoint).await
}

async fn connect(link: &PrimaryLink, token: &mut String) -> io::Result<Socket> {
    let mut socket = link.open_socket(token, true).await.map_err(|_| {
        io::Error::other("Could not connect to the gateway. Check the URL and try again.")
    })?;
    if let Some(credential) = link.register(&mut socket, Some(token)).await
        .map_err(|_| io::Error::other("Could not pair this node. Check gateway access and local state, then run 'jait-gateway node --pair'."))? {
        *token = credential;
    }
    Ok(socket)
}

pub async fn node(args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let Some(options) = Options::parse(args)? else {
        println!("{USAGE}");
        return Ok(());
    };
    let mut config = crate::app_config::load();
    let configured = std::mem::take(&mut config.primary_gateway);
    let token = std::mem::take(&mut config.primary_token);
    let environment = super::local_filesystem_environment(&std::env::current_dir()?);
    let dir = state_directory(
        &environment.home,
        std::env::var("JAIT_STATE_DIR").ok().as_deref(),
    )
    .map_err(io::Error::other)?;
    let explicit = options
        .gateway
        .as_deref()
        .or_else(|| (!configured.is_empty()).then_some(&configured));
    let explicit = explicit.map(gateway_url).transpose()?;
    state::prepare(&dir)?;
    let path = dir.join("node-connection.json");
    let saved = state::read(&path)?.and_then(|raw| serde_json::from_str::<Connection>(&raw).ok());
    let endpoint = match explicit {
        Some(endpoint) => endpoint,
        None if !token.is_empty() && saved.is_none() => {
            return Err(io::Error::other(
                "Pass a gateway URL explicitly when using JAIT_PRIMARY_TOKEN.",
            ));
        }
        None => match &saved {
            Some(data) => gateway_url(&data.gateway)?,
            None => gateway_url(&console::gateway().await?)?,
        },
    };
    let name = options
        .name
        .clone()
        .or_else(|| (!config.node_name.is_empty()).then(|| std::mem::take(&mut config.node_name)))
        .or_else(|| {
            saved
                .filter(|saved| saved.gateway == endpoint.as_str())
                .and_then(|c| c.node_name)
        });
    config.node_name = name.clone().unwrap_or_default();
    config.primary_gateway = endpoint.to_string();
    let mut link =
        PrimaryLink::from_config(config)?.ok_or_else(|| io::Error::other("Missing gateway URL"))?;
    if cfg!(unix) {
        link.hello["payload"]["capabilities"]["surfaces"] =
            serde_json::json!(["filesystem", "terminal"]);
        link.hello["payload"]["capabilities"]["interactiveTerminal"] = serde_json::json!(true);
    }
    link.registration["payload"]["confirmRegistration"] = serde_json::json!(true);
    #[cfg(target_os = "linux")]
    {
        link.hello["payload"]["capabilities"]["tools"] =
            serde_json::json!(crate::services::primary_link::NODE_TOOLS);
    }
    let mut token = selected_token(&link, &options, &configured, token).await?;
    let mut socket = connect(&link, &mut token).await?;
    let connection = Connection {
        gateway: endpoint.into(),
        node_name: name,
    };
    write_private(&path, &serde_json::to_string(&connection)?)?;
    println!(
        "Jait node connected. Open Settings → Nodes on your gateway to grant capabilities. Press Ctrl+C to stop."
    );
    loop {
        link.serve_socket(&mut socket, true).await;
        drop(socket);
        eprintln!("Jait node disconnected. Retrying with the paired credential.");
        let mut delay = INITIAL_RECONNECT_DELAY_MS;
        socket = loop {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            if let Ok(next) = connect(&link, &mut token).await {
                eprintln!("Jait node reconnected.");
                break next;
            }
            delay = next_reconnect_delay(delay, MAX_RECONNECT_DELAY_MS);
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_gateway_and_keep_the_original_trust_boundary() {
        for (input, expected) in [
            ("example.test/sub/path/", "wss://example.test/sub/path/ws"),
            ("HTTPS://Example.Test:443/ws/", "wss://example.test/ws"),
            ("http://127.0.0.2:8909", "ws://127.0.0.2:8909/ws"),
            ("ws://[::1]:3133/foo/", "ws://[::1]:3133/foo/ws"),
            ("wss://example.test/a%20b/ws", "wss://example.test/a%20b/ws"),
        ] {
            assert_eq!(gateway_url(input).unwrap().as_str(), expected);
        }
        for invalid in [
            "",
            "ftp://example.test",
            "ws://localhost.example",
            "http://192.0.2.1",
            "http://[::2]",
            "https://guest:x@example.test",
            "wss://example.test/?token=hidden",
            "wss://example.test#frag",
            "a\\b",
            "https://example.test/a\nb",
        ] {
            assert!(gateway_url(invalid).is_err());
        }
    }
}
