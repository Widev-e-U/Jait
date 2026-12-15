//! Actions by a thread or saved agent that need fresh, individual approval.
//! Command recognition supplements the execution boundary. It cannot prove
//! that arbitrary code is offline.
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub(super) fn outgoing(name: &str, input: &Value, external: bool) -> bool {
    if external {
        return true;
    }
    match name {
        "email_send" | "email_draft" | "email_tag" | "email_delete" | "channel.send"
        | "channel.remind" | "messenger.send" | "messenger.open" | "browser.eval"
        | "browser.type" | "browser.press" | "browser.select" => true,
        "web" | "web.fetch" => {
            !input["body"].is_null()
                || match &input["method"] {
                    Value::Null => false,
                    Value::String(method) => {
                        !method.eq_ignore_ascii_case("get") && !method.eq_ignore_ascii_case("head")
                    }
                    _ => true,
                }
        }
        "jait.terminal" | "terminal.run" | "terminal.stream" | "execute" | "os.exec"
        | "ssh.run" | "ssh.session.run" => input["command"].as_str().is_some_and(outgoing_command),
        _ => false,
    }
}

fn outgoing_command(command: &str) -> bool {
    static PUBLISH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\bgit\b[^;&|\n]*\s(?:push|send-email)\b|\b(?:npm|pnpm|yarn|cargo)\s+publish\b|\b(?:scp|sftp|rsync|sendmail)\b|\bgh\s+(?:pr|issue|release|repo)\s+(?:create|edit|comment|close|merge|delete|upload|review|reopen)\b"
    ).unwrap()
    });
    static HTTP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:curl|wget|gh\s+api)\b").unwrap());
    static FLAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"\s(?:-[a-zA-Z]*[dFTX]|--(?:data\S*|json|form\S*|upload-file|post-\S+|field|raw-field|request|method))"
    ).unwrap()
    });
    static READ_METHOD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:[= ]+)?(?:GET|HEAD)\b").unwrap());
    PUBLISH.is_match(command)
        || command.split([';', '&', '|', '\n']).any(|segment| {
            let Some(tool) = HTTP.find(segment) else {
                return false;
            };
            let args = &segment[tool.end()..];
            FLAG.find_iter(args).any(|flag| {
                let switch = flag.as_str().trim_start();
                let method = switch.ends_with('X') || matches!(switch, "--request" | "--method");
                !method || !READ_METHOD.is_match(&args[flag.end()..])
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn distinguishes_outside_writes_from_reads_and_internal_messages() {
        for (name, args) in [
            ("web", json!({"method":"POST"})),
            ("web.fetch", json!({"method":"delete"})),
            ("web", json!({"body":""})),
            ("web.fetch", json!({"method":false})),
            ("messenger.send", json!({})),
            ("channel.send", json!({})),
            ("browser.eval", json!({})),
            ("email_send", json!({})),
            ("browser.type", json!({})),
            ("browser.press", json!({})),
        ] {
            assert!(outgoing(name, &args, false), "{name}");
        }
        for (name, args) in [
            ("web.fetch", json!({"method":"head"})),
            ("web", json!({"query":"docs"})),
            ("team.chat", json!({"action":"send"})),
            ("email_read", json!({})),
            ("project.message", json!({})),
            ("user.notify", json!({})),
        ] {
            assert!(!outgoing(name, &args, false), "{name}");
            assert!(outgoing(name, &args, true), "{name}");
        }
    }

    #[test]
    fn common_publication_commands_require_individual_consent() {
        for command in [
            "git push origin main",
            "git -C work send-email patch",
            "cargo publish",
            "gh pr comment 23",
            "npm publish",
            "scp report destination",
            "rsync docs remote",
            "curl -X POST example.test",
            "curl -sS -d @file example.test",
            "curl -XGET example.test --json '{}'",
            "wget --post-file data example.test",
            "gh api --method=PATCH repos",
            "gh api -F field=value",
            "pwd && curl --data-binary @file",
        ] {
            assert!(
                outgoing("terminal.run", &json!({"command":command}), false),
                "{command}"
            );
        }
        for command in [
            "git status",
            "git show | grep push",
            "gh pr view 23",
            "curl -I example.test",
            "curl -X GET example.test",
            "gh api --method=HEAD repos",
            "curl example.test | echo -d",
        ] {
            assert!(
                !outgoing("jait.terminal", &json!({"command":command}), false),
                "{command}"
            );
        }
    }
}
