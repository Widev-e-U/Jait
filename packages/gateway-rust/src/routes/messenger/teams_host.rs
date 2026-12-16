//! Host commands for the externally managed Teams bridge. Arguments from
//! requests never become shell source. No command output is used in errors.
use super::{ProcessCancellation, Value};
use crate::execution::process_runner::{ProcessPool, ProcessRequest};
use std::{collections::HashMap, num::NonZeroU16, time::Duration};

fn configured(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn script(command: &str, old: &str, new: &str) -> Option<String> {
    command.strip_suffix(old).map(|p| format!("{p}{new}"))
}

enum Removal {
    Stdin(String),
    Legacy(String),
}

fn removal(get: impl Fn(&str) -> Option<String>) -> Option<Removal> {
    let apply = get("JAIT_TEAMS_APPLY_CMD").or_else(|| {
        script(
            &get("JAIT_TEAMS_REAUTH_CMD")?,
            "teams-reauth.sh",
            "teams-apply-token.sh",
        )
    });
    let standard = apply
        .as_deref()
        .and_then(|cmd| script(cmd, "teams-apply-token.sh", "teams-remove-login.sh"))
        .or_else(|| get("JAIT_TEAMS_REMOVE_CMD"));
    standard
        .map(Removal::Stdin)
        .or_else(|| get("JAIT_TEAMS_REMOVE_ACCOUNT_CMD").map(Removal::Legacy))
}

pub(super) fn valid_login_id(id: &str) -> bool {
    id.strip_prefix("8:orgid:")
        .is_some_and(|id| id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'))
}

pub(super) fn account_id(query: Option<&str>) -> Option<String> {
    let mut args = url::form_urlencoded::parse(query?.as_bytes());
    let (key, id) = args.next()?;
    (key == "id"
        && args.next().is_none()
        && !id.is_empty()
        && id.encode_utf16().count() <= 100
        && !id.chars().any(char::is_control))
    .then(|| id.into_owned())
}

async fn execute(
    cmd: &str,
    stdin: Option<Vec<u8>>,
    fields: &[(&str, &str)],
    deadline: Duration,
) -> Result<Vec<u8>, ()> {
    let mut environment = HashMap::new();
    for key in [
        "PATH",
        "HOME",
        "LANG",
        "LC_ALL",
        "USER",
        "SSH_AUTH_SOCK",
        "JAIT_TEAMS_DB",
        "JAIT_TEAMS_MXID",
    ] {
        if let Ok(value) = std::env::var(key) {
            environment.insert(key.to_owned(), value);
        }
    }
    for (key, value) in fields {
        environment.insert((*key).to_owned(), (*value).to_owned());
    }
    let request = ProcessRequest {
        argv: vec!["/bin/sh".into(), "-c".into(), cmd.to_owned()],
        cwd: std::env::current_dir().map_err(|_| ())?,
        environment,
        input: stdin,
        timeout: deadline,
        output_limit: 1024 * 1024,
    };
    // Probe and removal admission are owned by the service. A cancelled
    // request closes only this child supervisor.
    let result = ProcessPool::new(NonZeroU16::MIN)
        .run_captured(request, ProcessCancellation::default())
        .await
        .map_err(|_| ())?;
    if result.exit_code != Some(0) || result.timed_out || result.cancelled || result.truncated {
        return Err(());
    }
    Ok(result.stdout)
}

pub(super) async fn probe(command: &str) -> Result<Vec<u8>, ()> {
    execute(command, None, &[], Duration::from_secs(10)).await
}

pub(super) async fn reauth(
    command: &str,
    tenant: Option<&(String, String)>,
    email: Option<&str>,
    deadline: Duration,
) -> Result<(), &'static str> {
    const FAILED: &str = "The Teams bridge did not confirm sign-in.";
    let mut fields = Vec::new();
    if let Some((account, id)) = tenant {
        fields.push(("JAIT_TEAMS_ACCOUNT_ID", account.as_str()));
        fields.push(("JAIT_TEAMS_TENANT_ID", id.as_str()));
    }
    if let Some(hint) = email {
        fields.push(("JAIT_TEAMS_SIGN_IN_EMAIL", hint));
    }
    let stdout = execute(command, None, &fields, deadline)
        .await
        .map_err(|_| FAILED)?;
    let report = stdout
        .rsplit(|c| *c == b'\n')
        .find(|line| !line.iter().all(u8::is_ascii_whitespace))
        .and_then(|line| serde_json::from_slice::<Value>(line).ok())
        .ok_or(FAILED)?;
    if !matches!(report["state"].as_str(), Some("connected" | "ready" | "ok"))
        || tenant.is_some_and(|(account, id)| {
            report["accountId"].as_str() != Some(account.as_str())
                || report["tenantId"].as_str() != Some(id.as_str())
        })
    {
        return Err(FAILED);
    }
    Ok(())
}
pub(super) async fn remove(id: &str) -> Result<(), &'static str> {
    let command = removal(configured).ok_or("Teams account removal is not configured.")?;
    run_removal(command, id).await
}

async fn run_removal(command: Removal, id: &str) -> Result<(), &'static str> {
    const FAILED: &str = "Removing the Teams account failed.";
    let stdout = match command {
        Removal::Stdin(cmd) if valid_login_id(id) => {
            execute(
                &cmd,
                Some(id.as_bytes().to_vec()),
                &[],
                Duration::from_secs(90),
            )
            .await
        }
        Removal::Legacy(cmd)
            if !id.is_empty()
                && id.len() <= 100
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c)) =>
        {
            execute(
                &cmd,
                None,
                &[("JAIT_TEAMS_ACCOUNT_ID", id)],
                Duration::from_secs(10),
            )
            .await
        }
        _ => return Err("Invalid Teams login ID."),
    }
    .map_err(|_| FAILED)?;
    if stdout
        .rsplit(|c| *c == b'\n')
        .find(|line| !line.iter().all(u8::is_ascii_whitespace))
        .and_then(|line| serde_json::from_slice::<Value>(line).ok())
        .is_some_and(|value| value["state"] == "error")
    {
        return Err(FAILED);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_scripts_and_parameter_shape_follow_the_bridge_contract() {
        let cmd = removal(|name| match name {
            "JAIT_TEAMS_REAUTH_CMD" => Some("ssh bridge /srv/teams-reauth.sh".into()),
            "JAIT_TEAMS_REMOVE_CMD" => Some("other".into()),
            _ => None,
        });
        assert!(
            matches!(cmd,Some(Removal::Stdin(s)) if s=="ssh bridge /srv/teams-remove-login.sh")
        );
        assert!(
            matches!(removal(|key|(key=="JAIT_TEAMS_REMOVE_CMD").then(||"script".into())),Some(Removal::Stdin(s)) if s=="script")
        );
        assert!(removal(|_| None).is_none());
        for raw in [
            "",
            "id=",
            "id=a&id=b",
            "id=a&other=value",
            "token=x",
            "id=a%00",
        ] {
            assert!(account_id(Some(raw)).is_none())
        }
        assert_eq!(account_id(Some("id=8%3Aorgid%3Ax")).unwrap(), "8:orgid:x");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn operator_removal_uses_stdin_and_a_failed_report_stays_private() {
        let id = "8:orgid:00000000-0000-4000-8000-000000000001";
        let script = Removal::Stdin(format!(
            r#"test "$(cat)" = '{id}' && test -z "$JAIT_TEAMS_ACCOUNT_ID""#
        ));
        run_removal(script, id).await.unwrap();
        assert!(
            run_removal(Removal::Stdin("true".into()), "invalid")
                .await
                .is_err()
        );
        let reply=run_removal(Removal::Stdin(r#"cat >/dev/null; echo before; echo '{"state":"error","detail":"sensitive-detail"}'"#.into()),id).await;
        assert_eq!(reply, Err("Removing the Teams account failed."));
        assert!(
            run_removal(Removal::Legacy("exit 1".into()), "acct-1")
                .await
                .is_err()
        );
    }
}
