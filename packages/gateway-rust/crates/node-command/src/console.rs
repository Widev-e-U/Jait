//! Prompt on an interactive terminal only. Do not send a password or token
//! through a command-line argument, a redirected request, or an error report.
use serde_json::json;
use std::{
    io::{self, BufRead, IsTerminal, Read, Write},
    time::Duration,
};
use url::Url;

fn interactive() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

// The runtime's blocking pool waits for every task on exit. A prompt instead
// uses one dedicated reader, so signal cancellation can finish without a line.
async fn prompt(label: &'static str, secret: bool) -> io::Result<String> {
    #[cfg(unix)]
    let _restore = if secret {
        Some(Restore::capture()?)
    } else {
        None
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("jait-node-prompt".into())
        .spawn(move || {
            let _ = tx.send(if secret {
                rpassword::prompt_password(label)
            } else {
                read_line(label)
            });
        })?;
    let value = rx
        .await
        .map_err(|_| io::Error::other("Input cancelled."))??;
    if value.is_empty() || value.len() > 4096 {
        return Err(io::Error::other(
            "Enter a non-empty value of at most 4096 bytes.",
        ));
    }
    Ok(value)
}

fn read_line(label: &str) -> io::Result<String> {
    eprint!("{label}");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().take(4097).read_line(&mut line)?;
    if line.len() > 4096 {
        return Err(io::Error::other("Input is too long."));
    }
    Ok(line.trim().to_owned())
}

// rpassword restores the terminal when it returns. Also restore it if a
// shutdown signal cancels the future while the password is still being read.
#[cfg(unix)]
struct Restore(std::fs::File, libc::termios);

#[cfg(unix)]
impl Restore {
    fn capture() -> io::Result<Self> {
        use std::{mem::MaybeUninit, os::fd::AsRawFd};
        let tty = std::fs::File::open("/dev/tty")?;
        let mut settings = MaybeUninit::uninit();
        // SAFETY: the descriptor is live and tcgetattr initializes settings on success.
        unsafe {
            if libc::tcgetattr(tty.as_raw_fd(), settings.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(tty, settings.assume_init()))
        }
    }
}

#[cfg(unix)]
impl Drop for Restore {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: the snapshot and descriptor come from the same live tty.
        unsafe {
            libc::tcsetattr(self.0.as_raw_fd(), libc::TCSANOW, &self.1);
        }
    }
}

pub async fn gateway() -> io::Result<String> {
    if !interactive() {
        return Err(io::Error::other(
            "Pass a gateway URL to 'jait-gateway node' or set JAIT_PRIMARY_GATEWAY.",
        ));
    }
    prompt("Gateway URL: ", false).await
}

pub async fn sign_in(gateway: &Url) -> io::Result<String> {
    if !interactive() {
        return Err(io::Error::other(
            "Pair this node in an interactive terminal or set JAIT_PRIMARY_TOKEN with an explicit gateway URL.",
        ));
    }
    // A saved endpoint may be used for a later --pair. Show its actual
    // normalized origin before accepting any credentials.
    eprintln!("Sign in to {}", gateway.origin().ascii_serialization());
    let username = prompt("Gateway username: ", false).await?;
    let password = prompt("Gateway password: ", true).await?;
    login(gateway, username, password).await
}

async fn login(gateway: &Url, username: String, password: String) -> io::Result<String> {
    let unavailable = |_| {
        io::Error::other(
            "Could not reach the gateway sign-in endpoint. Check the URL and try again.",
        )
    };
    let malformed =
        || io::Error::other("The gateway sign-in response did not contain a valid access token.");
    let mut endpoint = gateway.clone();
    endpoint
        .set_scheme(if gateway.scheme() == "wss" {
            "https"
        } else {
            "http"
        })
        .map_err(|_| malformed())?;
    let base = gateway.path().strip_suffix("/ws").ok_or_else(malformed)?;
    endpoint.set_path(&format!("{base}/api/auth/login"));
    let client = gateway_client().map_err(unavailable)?;
    let mut response = client
        .post(endpoint)
        .json(&json!({"username": username, "password": password}))
        .send()
        .await
        .map_err(unavailable)?;
    if !response.status().is_success() {
        return Err(io::Error::other(
            "Gateway sign-in was denied. Check your username, password and gateway URL.",
        ));
    }
    if !has_json_content_type(response.headers()) {
        return Err(malformed());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unavailable)? {
        if body.len() + chunk.len() > 64 * 1024 {
            return Err(malformed());
        }
        body.extend_from_slice(&chunk);
    }
    access_token(&body).ok_or_else(malformed)
}

pub fn gateway_client() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()
}

pub fn has_json_content_type(headers: &reqwest::header::HeaderMap) -> bool {
    let values = headers.get_all(reqwest::header::CONTENT_TYPE);
    let mut values = values.iter();
    let media_type = values
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next());
    values.next().is_none()
        && media_type.is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
}

fn access_token(body: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct SignInResponse {
        access_token: String,
    }

    // A derived struct also accepts a sequence. Sign-in requires a JSON object.
    if body.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let SignInResponse { access_token } = serde_json::from_slice(body).ok()?;
    (!access_token.is_empty()
        && access_token.len() <= 16 * 1024
        && access_token.bytes().all(|c| c.is_ascii_graphic()))
    .then_some(access_token)
}

#[cfg(test)]
mod tests {
    use super::{access_token, has_json_content_type};
    use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};

    #[test]
    fn node_sign_in_requires_one_json_content_type() {
        let mut headers = HeaderMap::new();
        assert!(!has_json_content_type(&headers));
        for value in [
            "text/plain",
            "application/jsonp",
            "application/json, text/plain",
        ] {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static(value));
            assert!(!has_json_content_type(&headers));
        }
        for value in ["application/json", "Application/JSON; charset=utf-8"] {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static(value));
            assert!(has_json_content_type(&headers));
        }
        headers.append(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        assert!(!has_json_content_type(&headers));
    }

    #[test]
    fn node_sign_in_requires_one_valid_access_token() {
        for invalid in [
            br#"{"access_token":"first","access_token":"second"}"#.as_slice(),
            br#"{"access_token":"same","access_token":"same"}"#,
            br#"{"access_token":"first","access_\u0074oken":"second"}"#,
            br#"["fixture-token"]"#,
            br#"{"metadata":"token"}"#,
            br#"{"access_token":42}"#,
            br#"{"access_token":""}"#,
            br#"{"access_token":"has space"}"#,
        ] {
            assert_eq!(access_token(invalid), None);
        }
        let oversized = serde_json::json!({"access_token": "a".repeat(16 * 1024 + 1)});
        assert_eq!(access_token(oversized.to_string().as_bytes()), None);
        assert_eq!(
            access_token(br#" {"metadata":{"ready":true},"access_token":"fixture-token"}"#)
                .as_deref(),
            Some("fixture-token")
        );
    }
}
