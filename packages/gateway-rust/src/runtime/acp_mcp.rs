//! Turn-scoped access to the gateway's scoped tools from a local ACP child.
use crate::{
    execution::process_runner::ProcessCancellation, services::input_requests::QuestionResume,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, OnceLock},
};

pub(crate) const TOKEN_PREFIX: &str = "jait-acp-";

pub(crate) fn admits_tool(tool: &str, terminal: bool) -> bool {
    tool == "user.ask" || (terminal && tool == "terminal.run")
}

pub(crate) fn scripted_tool(tool: &str, terminal: bool, attachments: bool, loops: bool) -> bool {
    ((terminal || loops) && tool == "terminal.execution")
        || (loops && crate::tools::loop_tools::is_loop_tool(tool))
        || (attachments
            && matches!(
                tool,
                super::chat_attachments::LIST
                    | super::chat_attachments::READ
                    | super::chat_attachments::SAVE
            ))
}

pub(crate) fn session_tool(tool: &str, terminal: bool, attachments: bool, loops: bool) -> bool {
    admits_tool(tool, terminal)
        || ((terminal || attachments || loops) && tool == crate::tools::code_mode::NAME)
        || scripted_tool(tool, terminal, attachments, loops)
}

/// Parity with the TS gateway: every provider session — native Muse,
/// account ACP, or the `--operator-acp` host adapter alike — may use the
/// chat terminal in an ordinary turn (still consent-gated per command at
/// execution). Which provider/adapter it is never shrinks the catalog.
/// Only user-selected restricted modes that apply identically to every
/// provider exclude it: the internal question branch, persona chats,
/// ask-only mode, and handoffs.
fn terminal_allowed(branch: bool, scope: &QuestionResume) -> bool {
    !branch
        && scope.selection.persona.id().is_none()
        && !scope.selection.ask_mode
        && scope.selection.handoff.is_none()
}

pub(crate) fn scope_descriptor(
    tool: &mut crate::routes::mcp_server::McpToolDescriptor,
    terminal: bool,
) {
    if tool.name == "terminal.run" {
        tool.description = "Request approval to run a single-line foreground command in the current project. The command stops when the turn ends.".into();
        tool.parameters = json!({
            "type": "object",
            "properties": {"command": {"type": "string", "minLength": 1,
                "description": "A single line without surrounding whitespace or control characters."}},
            "required": ["command"],
            "additionalProperties": false
        });
    } else if tool.name == "terminal.execution" && !terminal {
        tool.description = "Inspect a tracked terminal command owned by this chat.".into();
        tool.parameters["properties"]["action"]["enum"] = json!(["inspect"]);
        tool.risk = "read".into();
    }
}

pub(crate) fn valid_command(args: &Value) -> bool {
    args.as_object().is_some_and(|fields| fields.len() == 1)
        && args["command"].as_str().is_some_and(|cmd| {
            !cmd.trim().is_empty() && cmd.trim() == cmd && !cmd.contains(char::is_control)
        })
}

#[derive(Clone, Default)]
pub(crate) struct Grants(Arc<GrantState>);

#[derive(Default)]
struct GrantState {
    settings_key: Option<Arc<String>>,
    endpoint: OnceLock<SocketAddr>,
    active: Mutex<HashMap<String, Grant>>,
}

#[derive(Clone)]
pub(crate) struct Grant {
    pub owner: String,
    pub session: String,
    pub scope: QuestionResume,
    pub terminal: bool,
    pub attachments: bool,
    pub settings: bool,
    pub active: bool,
    pub revoked: ProcessCancellation,
}

impl Grant {
    /// Full project catalog for this turn. Provider/adapter identity
    /// (operator ACP, channel origin, projectless session) never shrinks
    /// it; only the mode gates folded into `attachments` (question branch,
    /// ask-only, handoff) and persona chats do, as in TS.
    pub(crate) fn project_tools(&self) -> bool {
        self.attachments
            && self.scope.selection.persona.id().is_none()
            && !self.scope.project_root.trim().is_empty()
    }
}

pub(crate) struct Lease {
    grants: Grants,
    token: String,
    settings_signature: Option<String>,
    endpoint: SocketAddr,
    revoked: Mutex<ProcessCancellation>,
}

impl Grants {
    pub(crate) fn with_settings_key(key: Arc<String>) -> Self {
        Self(Arc::new(GrantState {
            settings_key: Some(key),
            ..Default::default()
        }))
    }
    pub(crate) fn set_endpoint(&self, mut addr: SocketAddr) {
        if addr.ip().is_unspecified() {
            addr.set_ip(match addr.ip() {
                IpAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
                IpAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
            });
        }
        let _ = self.0.endpoint.set(addr);
    }

    pub(crate) fn issue(
        &self,
        owner: String,
        session: String,
        scope: QuestionResume,
        question_branch: bool,
    ) -> Option<Lease> {
        let endpoint = *self.0.endpoint.get()?;
        let token = format!("{TOKEN_PREFIX}{}", uuid::Uuid::new_v4());
        let revoked = ProcessCancellation::default();
        let settings_signature = self
            .0
            .settings_key
            .as_ref()
            .filter(|_| {
                !question_branch
                    && !scope.selection.ask_mode
                    && scope.selection.handoff.is_none()
            })
            .and_then(|key| {
                crate::security::mcp_settings_access::sign(
                    key,
                    &owner,
                    &session,
                    &scope.project_root,
                )
            });
        self.0.active.lock().unwrap().insert(
            token.clone(),
            Grant {
                settings: settings_signature.is_some(),
                owner,
                session: session.clone(),
                attachments: !question_branch
                    && !scope.selection.ask_mode
                    && scope.selection.handoff.is_none(),
                terminal: terminal_allowed(question_branch, &scope),
                scope,
                active: true,
                revoked: revoked.clone(),
            },
        );
        Some(Lease {
            grants: self.clone(),
            settings_signature,
            token,
            endpoint,
            revoked: Mutex::new(revoked),
        })
    }

    pub(crate) fn lookup(&self, token: &str) -> Option<Grant> {
        self.0
            .active
            .lock()
            .unwrap()
            .get(token)
            .filter(|grant| grant.active)
            .cloned()
    }
}

impl Lease {
    /// Disarm the grant while an ACP session is parked idle between turns:
    /// cancels any in-flight MCP calls from the ending turn and rejects new
    /// calls until [`Self::resume_turn`] arms the next turn.
    pub(crate) fn pause_turn(&self) {
        self.revoked.lock().unwrap().cancel();
        if let Some(grant) = self.grants.0.active.lock().unwrap().get_mut(&self.token) {
            grant.active = false;
            grant.revoked.cancel();
        }
    }

    /// Re-arm the grant for the next turn on a reused ACP session with a fresh
    /// cancellation token and updated turn scope.
    pub(crate) fn resume_turn(&self, scope: QuestionResume, question_branch: bool) {
        let next = ProcessCancellation::default();
        *self.revoked.lock().unwrap() = next.clone();
        if let Some(grant) = self.grants.0.active.lock().unwrap().get_mut(&self.token) {
            grant.attachments =
                !question_branch && !scope.selection.ask_mode && scope.selection.handoff.is_none();
            grant.terminal = terminal_allowed(question_branch, &scope);
            grant.scope = scope;
            grant.revoked = next;
            grant.active = true;
        }
    }

    pub(crate) fn instructions(&self, provider: &str) -> Option<String> {
        let grant = self.grants.lookup(&self.token)?;
        crate::providers::tool_surface::instructions(
            provider,
            grant.terminal,
            grant.project_tools(),
        )
    }
    pub(crate) fn servers(&self) -> Vec<Value> {
        let base = format!("http://{}/mcp", self.endpoint);
        [("jait_core", "core"), ("jait", "deferred")]
            .into_iter()
            .map(|(name,set)|{
                let mut headers=vec![json!({"name":"Authorization","value":format!("Bearer {}",self.token)})];
                if set=="deferred" && let Some(signature)=&self.settings_signature{
                    headers.push(json!({"name":crate::security::mcp_settings_access::HEADER,"value":signature}));
                }
                json!({"type":"http","name":name,"url":format!("{base}?toolSet={set}"),"headers":headers})
            })
            .collect()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.revoked.lock().unwrap().cancel();
        self.grants.0.active.lock().unwrap().remove(&self.token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acp_mcp_advertises_authenticated_loopback_for_wildcard_listeners() {
        for (listener, authority) in [
            ("0.0.0.0:1234", "127.0.0.1:1234"),
            ("[::]:4321", "[::1]:4321"),
            ("[::1]:5432", "[::1]:5432"),
        ] {
            let grants = Grants::default();
            grants.set_endpoint(listener.parse().unwrap());
            let scope = QuestionResume {
                project_id: Some("local".into()),
                project_root: "/project".into(),
                selection: Default::default(),
            };
            let lease = grants
                .issue("owner".into(), "session".into(), scope, false)
                .unwrap();
            let grant = grants.lookup(&lease.token).unwrap();
            assert_eq!(grant.owner, "owner");
            assert_eq!(grant.session, "session");
            let servers = lease.servers();
            assert_eq!(servers.len(), 2);
            let headers = json!([{
                "name": "Authorization",
                "value": format!("Bearer {}", lease.token),
            }]);
            for (server, tool_set) in servers.iter().zip(["core", "deferred"]) {
                assert_eq!(
                    server["url"],
                    format!("http://{authority}/mcp?toolSet={tool_set}")
                );
                assert!(
                    server["headers"] == headers,
                    "expected the scoped bearer header"
                );
            }
        }
    }

    #[test]
    fn acp_attachment_grants_do_not_expose_other_interactive_tools() {
        let grants = Grants::default();
        grants.set_endpoint("127.0.0.1:1234".parse().unwrap());
        for (branch, ask, allowed) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut scope = QuestionResume {
                project_id: Some("local".into()),
                project_root: "/project".into(),
                selection: Default::default(),
            };
            scope.selection.ask_mode = ask;
            let lease = grants
                .issue("owner".into(), "current".into(), scope, branch)
                .unwrap();
            let token = lease.token.clone();
            let grant = grants.lookup(&token).unwrap();
            assert_eq!(grant.attachments, allowed);
            assert_eq!(grant.project_tools(), allowed);
            assert_eq!(
                session_tool(
                    crate::tools::code_mode::NAME,
                    false,
                    grant.attachments,
                    false
                ),
                allowed
            );
            for name in [
                "chat.attachment.list",
                "chat.attachment.read",
                "chat.attachment.save",
            ] {
                assert_eq!(session_tool(name, false, grant.attachments, false), allowed);
            }
            for name in [
                "team.chat",
                "browser.workflow.list",
                "user.notify",
                "terminal.run",
                "chat.attachment.delete",
            ] {
                assert!(!session_tool(name, false, grant.attachments, false));
            }
            drop(lease);
            assert!(grant.revoked.is_cancelled());
            assert!(grants.lookup(&token).is_none());
        }
    }

    #[test]
    fn acp_terminal_needs_write_turn_for_every_provider() {
        let mut scope = QuestionResume {
            project_id: Some("local".into()),
            project_root: "/project".into(),
            selection: Default::default(),
        };
        // Every provider gets the terminal with no env opt-in, matching TS
        // (consent still gates each command at execution). Which adapter it
        // is — operator, account, channel-origin, projectless — never matters.
        assert!(terminal_allowed(false, &scope));
        scope.selection.operator_acp = true;
        assert!(terminal_allowed(false, &scope));
        assert!(!terminal_allowed(true, &scope));
        scope.selection.ask_mode = true;
        assert!(!terminal_allowed(false, &scope));
        scope.selection.ask_mode = false;
        scope.project_id = None;
        assert!(terminal_allowed(false, &scope));
        scope.project_id = Some("local".into());
        scope.selection.operator_acp = false;
        scope.selection.provider = Some("codex-account".into());
        assert!(terminal_allowed(false, &scope));
        assert!(!admits_tool("terminal.run", false));
        assert!(admits_tool("terminal.run", true));
        assert!(!admits_tool("terminal.execution", true));
        assert!(admits_tool("user.ask", false));
    }

    #[test]
    fn acp_scripts_require_the_corresponding_turn_grant() {
        assert!(scripted_tool("loop.status", false, false, true));
        assert!(scripted_tool("loop.check", false, false, true));
        assert!(!scripted_tool("loop.status", true, true, false));
        assert!(scripted_tool("terminal.execution", true, false, false));
        assert!(scripted_tool("terminal.execution", false, false, true));
        assert!(!scripted_tool("terminal.execution", false, true, false));
        assert!(!scripted_tool("terminal.run", true, true, true));
        assert!(!scripted_tool("user.ask", true, true, true));
    }

    #[test]
    fn acp_terminal_advertises_only_the_approved_command() {
        use crate::routes::mcp_server::McpToolDescriptor;
        let mut tool = McpToolDescriptor::new("terminal.run");
        tool.risk = "execute".into();
        tool.parameters = json!({"properties":{"background":{"type":"boolean"}}});
        scope_descriptor(&mut tool, true);
        let wire = tool.to_mcp_tool();
        let schema = &wire["inputSchema"];
        assert_eq!(schema["properties"].as_object().unwrap().len(), 1);
        assert_eq!(schema["properties"]["command"]["type"], "string");
        assert_eq!(schema["required"], json!(["command"]));
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(wire["annotations"]["readOnlyHint"], false);
        let mut ask = McpToolDescriptor::new("user.ask");
        let before = ask.to_mcp_tool();
        scope_descriptor(&mut ask, false);
        assert_eq!(ask.to_mcp_tool(), before);
    }

    #[test]
    fn acp_terminal_does_not_accept_target_or_lifetime_overrides() {
        assert!(valid_command(&json!({"command":"echo ready"})));
        for field in [
            "terminalId",
            "nodeId",
            "elevated",
            "background",
            "yieldMs",
            "timeoutMs",
            "cwd",
        ] {
            assert!(!valid_command(
                &json!({"command":"echo ready",(field):true})
            ));
        }
        for cmd in ["", " ", "echo ok\nexit", "echo ok\r", "\u{3}"] {
            assert!(!valid_command(&json!({"command":cmd})));
        }
    }

    #[test]
    fn paused_acp_lease_denies_idle_calls_and_rearms_for_next_turn() {
        let grants = Grants::default();
        grants.set_endpoint("127.0.0.1:1234".parse().unwrap());
        let scope = QuestionResume {
            project_id: Some("local".into()),
            project_root: "/project".into(),
            selection: Default::default(),
        };
        let lease = grants
            .issue("owner".into(), "sess-1".into(), scope.clone(), false)
            .unwrap();
        let token = lease.token.clone();
        let first = grants.lookup(&token).expect("active on turn 1");
        assert!(!first.revoked.is_cancelled());

        lease.pause_turn();
        assert!(
            first.revoked.is_cancelled(),
            "turn 1 cancellation fires on pause"
        );
        assert!(
            grants.lookup(&token).is_none(),
            "idle ACP session cannot invoke MCP tools between turns"
        );

        lease.resume_turn(scope, false);
        let second = grants.lookup(&token).expect("re-armed for turn 2");
        assert!(!second.revoked.is_cancelled());

        drop(lease);
        assert!(second.revoked.is_cancelled());
        assert!(grants.lookup(&token).is_none());
    }
}
