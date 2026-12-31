//! OSC 7501 Program Status and authenticated OSC 7577 Program Resume helpers.

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Format an OSC 7501 Program Status escape sequence for outer terminal multiplexers.
pub fn format_osc7501_status(state: &str, message: Option<&str>) -> String {
    let clean_state: String = state
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    let mut parts = vec![format!("state={clean_state}"), "app=jait".to_owned()];
    if let Some(msg) = message {
        let clean_msg: String = msg
            .chars()
            .filter(|c| !c.is_control() && *c != ';' && *c != ':')
            .take(160)
            .collect();
        if !clean_msg.is_empty() {
            parts.push(format!("message={clean_msg}"));
        }
    }
    format!("\x1b]7501;{}\x1b\\", parts.join(";"))
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && !token.chars().any(char::is_control)
}

fn sign_osc7577(body: &str, token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    hasher.update(b":");
    hasher.update(token.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Format a cryptographically signed OSC 7577 Program Resume sequence.
pub fn format_osc7577_resume(
    pid: u32,
    time_sec: u64,
    argv: &[&str],
    cwd: Option<&str>,
    token: &str,
) -> Option<String> {
    if !valid_token(token) || pid == 0 || time_sec == 0 || argv.is_empty() || argv.len() > 64 {
        return None;
    }
    if argv.iter().any(|arg| arg.chars().any(char::is_control)) {
        return None;
    }
    let encoded_argv: Vec<String> = argv.iter().map(|arg| BASE64.encode(arg.as_bytes())).collect();
    let mut parts = vec![
        format!("pid={pid}"),
        format!("time={time_sec}"),
        format!("argv={}", encoded_argv.join(",")),
    ];
    if let Some(dir) = cwd
        && Path::new(dir).is_absolute()
        && !dir.chars().any(char::is_control)
    {
        parts.push(format!("cwd={}", BASE64.encode(dir.as_bytes())));
    }
    let body = parts.join(":");
    let mac = sign_osc7577(&body, token);
    let seq = format!("\x1b]7577;{body}:mac={mac}\x1b\\");
    (seq.len() <= 8192).then_some(seq)
}

/// Format a signed OSC 7577 clear sequence emitted on clean exit.
pub fn format_osc7577_clear(pid: u32, time_sec: u64, token: &str) -> Option<String> {
    if !valid_token(token) || pid == 0 || time_sec == 0 {
        return None;
    }
    let body = format!("pid={pid}:time={time_sec}:clear=1");
    let mac = sign_osc7577(&body, token);
    Some(format!("\x1b]7577;{body}:mac={mac}\x1b\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc7577_matches_published_clear_and_resume_vectors() {
        let token = "dummy-token-replace-me";
        assert_eq!(
            format_osc7577_clear(74877, 1795543200, token).as_deref(),
            Some(
                "\x1b]7577;pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93\x1b\\"
            )
        );
        assert_eq!(
            format_osc7577_resume(
                74877,
                1795543200,
                &["lazygit"],
                Some("/home/user/src/project"),
                token
            )
            .as_deref(),
            Some(
                "\x1b]7577;pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1\x1b\\"
            )
        );
    }
}
