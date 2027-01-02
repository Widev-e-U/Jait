//! Standalone pairing for a device. No HTTP listener, application database or
//! provider selection is needed here. A bootstrap token is used just once.
mod browser_approval;
mod state;

use super::{
    INITIAL_RECONNECT_DELAY_MS, MAX_RECONNECT_DELAY_MS, PrimaryLink, Socket, next_reconnect_delay,
    paired_token, state_directory, write_private,
};
pub(super) use jait_gateway_node_command::is_credential;
use jait_gateway_node_command::{Options, USAGE, console, gateway_url};
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, io, time::Duration};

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
    if options.browser_approval && !token.is_empty() {
        return Err(io::Error::other(
            "Clear JAIT_PRIMARY_TOKEN before requesting browser approval.",
        ));
    }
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
    let saved = state::connection(&path)?;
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
    // Validate the serialized size before pairing. A long name must not
    // replace a usable saved connection with one the next run cannot read.
    let connection = state::encode(&Connection {
        gateway: endpoint.into(),
        node_name: name,
    })?;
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
        if link.endpoint.scheme() == "wss" {
            link.hello["payload"]["capabilities"]["tools"]
                .as_array_mut()
                .expect("node tools")
                .push(serde_json::json!("terminal.machine-service"));
        }
    }
    let mut token = if options.browser_approval {
        browser_approval::request(&link).await?
    } else {
        selected_token(&link, &options, &configured, token).await?
    };
    let mut socket = connect(&link, &mut token).await?;
    if options.browser_approval {
        link.save_credential(&token)
            .await
            .map_err(|_| io::Error::other("Could not save this node's approved credential."))?;
    }
    write_private(&path, &connection)?;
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
