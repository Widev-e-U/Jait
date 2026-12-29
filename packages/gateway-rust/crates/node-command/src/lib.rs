//! Node command arguments, gateway URL validation and interactive sign-in.
//! Connection state and pairing decisions stay with the gateway.

pub mod console;

use jait_gateway_core::text::js_trim;
use std::{ffi::OsString, io};
use url::{Host, Url};

pub const USAGE: &str =
    "Usage: jait-gateway node [gateway-url] [--name <name>] [--pair | --browser-approval]

Connect this computer to a Jait gateway. The first connection asks you to sign in.
Run the command again to reconnect. Press Ctrl+C to stop.

  --name <name>  Name shown on the gateway (defaults to this computer's hostname)
  --pair              Sign in again to replace this gateway's saved credential
  --browser-approval  Request approval from a signed-in user in the browser

  JAIT_PRIMARY_GATEWAY  Set a gateway URL for unattended runs
  JAIT_PRIMARY_TOKEN    Pair with an existing gateway access token
  JAIT_NODE_NAME        Set the node name when --name is omitted
  JAIT_STATE_DIR        Override the local node state directory";

#[derive(Default)]
pub struct Options {
    pub gateway: Option<String>,
    pub name: Option<String>,
    pub pair: bool,
    pub browser_approval: bool,
}

impl Options {
    pub fn parse(args: impl Iterator<Item = OsString>) -> io::Result<Option<Self>> {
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
                "--browser-approval" => options.browser_approval = true,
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
        if options.browser_approval && options.pair {
            return Err(invalid());
        }
        Ok(Some(options))
    }
}

pub fn gateway_url(value: &str) -> io::Result<Url> {
    let invalid =
        || io::Error::other("Enter a gateway URL without credentials, a query, or a fragment.");
    let value = js_trim(value);
    if value.is_empty() || value.contains(['?', '#', '\\']) || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    let authority = value
        .split_once("://")
        .map_or(value, |(_, address)| address)
        .split('/')
        .next()
        .unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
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

pub fn is_credential(value: &str) -> bool {
    value.strip_prefix("jait-node-").is_some_and(|id| {
        !id.is_empty()
            && id.len() <= 512
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_arguments_keep_the_pairing_modes_exclusive() {
        let parse = |args: &[&str]| Options::parse(args.iter().map(OsString::from));
        let options = parse(&["example.test", "--name", " office ", "--browser-approval"])
            .unwrap()
            .unwrap();
        assert_eq!(options.gateway.as_deref(), Some("example.test"));
        assert_eq!(options.name.as_deref(), Some("office"));
        assert!(options.browser_approval && !options.pair);
        assert!(parse(&["--help"]).unwrap().is_none());
        assert!(parse(&["--pair", "--browser-approval"]).is_err());
        assert!(parse(&["--name", "\u{feff} "]).is_err());
        assert!(parse(&["--name", "a\nb"]).is_err());
        assert!(parse(&["--name", "--pair"]).is_err());
        assert!(parse(&["one.test", "two.test"]).is_err());
    }

    #[test]
    fn node_credential_requires_a_bounded_identifier() {
        assert!(is_credential("jait-node-test_1-A"));
        assert!(is_credential(&format!("jait-node-{}", "x".repeat(512))));
        assert!(!is_credential(&format!("jait-node-{}", "x".repeat(513))));
        for invalid in [
            "jait-node-",
            "jait-node-x y",
            "jait-node-x/y",
            "x",
            "jait-node-ü",
        ] {
            assert!(!is_credential(invalid));
        }
    }

    #[test]
    fn normalize_gateway_and_keep_the_original_trust_boundary() {
        for (input, expected) in [
            ("example.test/sub/path/", "wss://example.test/sub/path/ws"),
            ("HTTPS://Example.Test:443/ws/", "wss://example.test/ws"),
            ("http://127.0.0.2:8909", "ws://127.0.0.2:8909/ws"),
            ("ws://[::1]:3133/foo/", "ws://[::1]:3133/foo/ws"),
            ("wss://example.test/a%20b/ws", "wss://example.test/a%20b/ws"),
            ("example.test/team@work", "wss://example.test/team@work/ws"),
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
            "https://@example.test",
            "@example.test",
            "https:///example.test",
            "/example.test",
            "wss://example.test/?token=hidden",
            "wss://example.test#frag",
            "a\\b",
            "https://example.test/a\nb",
        ] {
            assert!(gateway_url(invalid).is_err());
        }
    }
}
