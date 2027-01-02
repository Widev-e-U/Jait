//! Actions by a thread or saved agent that need fresh, individual approval.
//! Command recognition supplements the execution boundary. It cannot prove
//! that arbitrary code is offline.
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Actor {
    pub(crate) persona: Option<String>,
    pub(crate) thread: Option<String>,
}

impl Actor {
    /// Match the Node digest for explicit destinations. The authenticated
    /// owner is also part of the approval table's primary key.
    pub(super) fn approval_key(
        &self,
        ctx: &super::consent_executor::ToolExecutionContext,
        name: &str,
        input: &Value,
    ) -> Option<String> {
        use super::consent_executor::ExecutionOrigin;
        use sha2::{Digest, Sha256};
        let origin = match ctx.origin {
            ExecutionOrigin::Agent => "agent",
            ExecutionOrigin::User => "api",
            ExecutionOrigin::Mcp => "mcp-client",
            _ => return None,
        };
        // The channel's final target is not part of the tool arguments.
        // Keep those requests individual until a resolved target is supplied.
        if ctx.user_id.is_empty()
            || ctx.session_id.is_empty()
            || ctx.session_id.starts_with("channel:")
            || (self.persona.is_none() && self.thread.is_none())
            || matches!(
                name,
                "settings.update" | "browser.eval" | "channel.send" | "channel.remind"
            )
        {
            return None;
        }
        let payload = serde_json::json!([
            ctx.session_id,
            self.persona,
            self.thread,
            ctx.project_root.to_str()?,
            origin,
            name,
            input,
            null
        ]);
        let encoded =
            crate::contracts::bounded_json::JsonGraph::from_value(&payload).stringify()?;
        // Never allow two distinct Rust inputs to share an approval through
        // JavaScript number rounding. A one-time review still works.
        if serde_json::from_str::<Value>(&encoded).ok()? != payload {
            return None;
        }
        Some(format!("outgoing:{name}:{:x}", Sha256::digest(encoded)))
    }
}

pub(super) fn outgoing(name: &str, input: &Value, external: bool) -> bool {
    if external || crate::tools::email_tools::is_change(name) {
        return true;
    }
    match name {
        "channel.send" | "channel.remind" | "messenger.send" | "messenger.open"
        | "browser.eval" | "browser.type" | "browser.press" | "browser.select" => true,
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
        | "ssh.run" | "ssh.session.run" | "machine.exec" => {
            input["command"].as_str().is_some_and(outgoing_command)
        }
        _ => false,
    }
}

fn read_only_github_graphql(mut args: &str) -> bool {
    // Keep this limited to literal arguments, as in the TypeScript gateway.
    static FLAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"^[ \t]+(?:(--paginate|--slurp|--silent|--include|-i)|(-[fFqX]|--(?:raw-field|field|jq|method))(?:[ \t]+|=)([a-zA-Z0-9_.,=:/+-]*)(?:'([^'\\]*)'|"([^"!$`\\]*)")?)"#,
        ).unwrap()
    });
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[a-zA-Z_][a-zA-Z0-9_]*$").unwrap());
    static PLACEHOLDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{(?:owner|repo|branch)\}").unwrap());
    static QUERY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[ \t\r\n,]*(?:#[^\r\n]*[\r\n][ \t\r\n,]*)*(?:query\b|\{)").unwrap()
    });
    static NON_QUERY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:mutation|subscription)\b").unwrap());

    if args.chars().any(|c| {
        matches!(c, '‘' | '’' | '“' | '”') || c.is_control() && !matches!(c, '\t' | '\r' | '\n')
    }) {
        return false;
    }
    let mut query = None;
    while !args.is_empty() {
        let Some(flag) = FLAG.captures(args) else {
            return false;
        };
        args = &args[flag.get(0).unwrap().end()..];
        if flag.get(1).is_some() {
            continue;
        }
        let option = &flag[2];
        let quoted = flag.get(4).or_else(|| flag.get(5));
        let mut value = flag[3].to_owned();
        if let Some(quoted) = quoted {
            value.push_str(quoted.as_str());
        }
        match option {
            "-q" | "--jq" => continue,
            "-X" | "--method" if value == "POST" => continue,
            "-X" | "--method" => return false,
            _ => {}
        }
        let Some((key, field)) = value.split_once('=') else {
            return false;
        };
        let typed = matches!(option, "-F" | "--field");
        if !KEY.is_match(key) || key == "operationName" || (typed && field.starts_with('@')) {
            return false;
        }
        if key == "query" {
            if query.is_some() || (typed && PLACEHOLDER.is_match(field)) {
                return false;
            }
            query = Some(field.to_owned());
        }
    }
    query.is_some_and(|query| QUERY.is_match(&query) && !NON_QUERY.is_match(&query))
}

fn outgoing_command(mut command: &str) -> bool {
    static GITHUB_GRAPHQL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^gh[ \t]+api[ \t]+graphql\b").unwrap());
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
    let trimmed = command.trim();
    if let Some(graphql) = GITHUB_GRAPHQL.find(trimmed) {
        let args = &trimmed[graphql.end()..];
        if args.starts_with([' ', '\t']) && args.trim() != "--help" {
            if !read_only_github_graphql(args) {
                return true;
            }
            // Still check for other recognized publishing commands in the text.
            command = args;
        }
    }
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
    fn approval_matches_node_and_binds_the_actor_caller_and_exact_action() {
        use crate::security::consent_executor::{
            ExecutionOrigin, RuntimeMode, ToolExecutionContext,
        };
        let ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            project_root: "/project".into(),
            origin: ExecutionOrigin::Agent,
            action_id: "call".into(),
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let actor = Actor {
            persona: Some("captain".into()),
            thread: None,
        };
        let args = json!({"to":"alex@example.test","body":"Ready"});
        let key = actor.approval_key(&ctx, "email_send", &args);
        assert!(
            actor
                .approval_key(&ctx, "email_send", &json!({"id":9_007_199_254_740_993_u64}))
                .is_none()
        );
        // Node createHash("sha256") over the JSON.stringify payload.
        assert_eq!(
            key.as_deref(),
            Some(
                "outgoing:email_send:6f091ba25e4cd51dff1b5fa40379eca79d08cc5758ba69838a0494f4bb953ee3"
            )
        );
        for other in [
            Actor {
                persona: Some("crew".into()),
                ..actor.clone()
            },
            Actor {
                thread: Some("worker".into()),
                ..actor.clone()
            },
            Actor::default(),
        ] {
            assert_ne!(key, other.approval_key(&ctx, "email_send", &args));
        }
        for other in [
            ToolExecutionContext {
                project_root: "/other".into(),
                ..ctx.clone()
            },
            ToolExecutionContext {
                session_id: "other".into(),
                ..ctx.clone()
            },
            ToolExecutionContext {
                origin: ExecutionOrigin::Mcp,
                ..ctx.clone()
            },
            ToolExecutionContext {
                origin: ExecutionOrigin::User,
                ..ctx.clone()
            },
        ] {
            assert_ne!(key, actor.approval_key(&other, "email_send", &args));
        }
        for changed in [
            json!({"to":"blair@example.test","body":"Ready"}),
            json!({"to":"alex@example.test","body":"Sent"}),
        ] {
            assert_ne!(key, actor.approval_key(&ctx, "email_send", &changed));
        }
        for origin in [
            ExecutionOrigin::Workflow,
            ExecutionOrigin::Scheduler,
            ExecutionOrigin::AcpTerminal,
        ] {
            assert!(
                actor
                    .approval_key(
                        &ToolExecutionContext {
                            origin,
                            ..ctx.clone()
                        },
                        "email_send",
                        &args
                    )
                    .is_none()
            );
        }
        for name in [
            "browser.eval",
            "settings.update",
            "channel.send",
            "channel.remind",
        ] {
            assert!(actor.approval_key(&ctx, name, &args).is_none());
        }
    }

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

    #[test]
    fn only_literal_github_graphql_queries_skip_individual_consent() {
        let query = "gh api graphql -f query='query($owner:String!,$number:Int!) {organization(login:$owner){projectV2(number:$number){items(first:100){nodes{id}}}}}' -f owner=example -F number=1";
        for read in [
            query.to_owned(),
            format!("{query} --jq 'def items: .data | .organization.projectV2.items;\nitems'"),
            "gh api graphql --method=POST --raw-field='query={ viewer { login } }'".to_owned(),
        ] {
            assert!(
                !outgoing("jait.terminal", &json!({"command":read}), false),
                "{read}"
            );
        }
        for review in [
            "gh api graphql -f query='mutation { placeholder }'".to_owned(),
            "gh api graphql -f query='query { viewer { login } } mutation { placeholder }'"
                .to_owned(),
            format!("{query} -f query='mutation {{ placeholder }}'"),
            format!("{query} --input request.json"),
            "gh api graphql -F query=@request.graphql".to_owned(),
            "gh api graphql -f \"query=$BOARD_QUERY\"".to_owned(),
            format!("{query} && git push origin main"),
        ] {
            assert!(
                outgoing("jait.terminal", &json!({"command":review}), false),
                "{review}"
            );
        }
    }
}
