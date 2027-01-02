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

// Settings, uploads and live chat mode changes belong to ordinary turns only.
fn ordinary_turn(branch: bool, scope: &QuestionResume) -> bool {
    !branch
        && !scope.selection.ask_mode
        && scope.selection.handoff.is_none()
        && scope.selection.assigned_check.is_none()
}

fn terminal_allowed(branch: bool, scope: &QuestionResume) -> bool {
    if let Some(check) = &scope.selection.assigned_check {
        return !branch && check.matches_turn(scope);
    }
    ordinary_turn(branch, scope) && scope.selection.persona.id().is_none()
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
    /// A scheduler binding permits project tools without opening personal chat services.
    pub(crate) fn project_tools(&self) -> bool {
        self.terminal && !self.scope.project_root.trim().is_empty()
    }
}

pub(crate) struct Lease {
    grants: Grants,
    token: String,
    settings_signature: Option<String>,
    endpoint: SocketAddr,
    revoked: Mutex<ProcessCancellation>,
}

pub(super) fn settings_mode(scope: &QuestionResume) -> crate::providers::contracts::RuntimeMode {
    scope
        .selection
        .runtime_mode
        .unwrap_or(crate::providers::contracts::RuntimeMode::Supervised)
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

    /// Skills are selected before issuing the transport lease. Match the
    /// interactive project scope required by the lease's instructions.
    pub(super) fn permits_project_skills(&self, branch: bool, scope: &QuestionResume) -> bool {
        self.0.endpoint.get().is_some()
            && ordinary_turn(branch, scope)
            && terminal_allowed(branch, scope)
            && !scope.project_root.trim().is_empty()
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
            .filter(|_| ordinary_turn(question_branch, &scope))
            .and_then(|key| {
                crate::security::mcp_settings_access::sign(
                    key,
                    &owner,
                    &session,
                    &scope.project_root,
                    settings_mode(&scope),
                )
            });
        self.0.active.lock().unwrap().insert(
            token.clone(),
            Grant {
                settings: settings_signature.is_some(),
                owner,
                session: session.clone(),
                attachments: ordinary_turn(question_branch, &scope),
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

    /// Synchronize the live runtime mode for active ordinary project grants on `session`.
    /// Restricted turns (question branches, ask-only, persona chats, team handoffs) and
    /// inactive/parked leases are left untouched.
    pub(crate) fn set_session_runtime_mode(
        &self,
        session: &str,
        mode: crate::providers::contracts::RuntimeMode,
    ) {
        let mut active = self.0.active.lock().unwrap_or_else(|e| e.into_inner());
        for grant in active.values_mut() {
            if grant.session == session
                && grant.active
                && grant.attachments
                && grant.project_tools()
            {
                grant.scope.selection.runtime_mode = Some(mode);
            }
        }
    }
}

impl Lease {
    /// Bind the provider to this turn only. The gateway still checks the live
    /// assignment and each tool's permissions again when the MCP call arrives.
    pub(super) fn thread_dispatch(
        &self,
        session: &str,
    ) -> crate::providers::acp_provider::ThreadDispatch {
        let session = session.to_owned();
        let token = self.token.clone();
        let grants = self.grants.clone();
        let revoked = self.revoked.lock().unwrap().clone();
        let names: Vec<_> = super::channels_mount::project_mcp_tool_definitions()
            .into_iter()
            .flatten()
            .filter_map(|v| v["name"].as_str().map(str::to_owned))
            .collect();
        Box::new(move |server, name| {
            let Some(grant) = grants.lookup(&token) else {
                return false;
            };
            if revoked.is_cancelled()
                || grant.revoked.is_cancelled()
                || grant.session != session
                || !grant.scope.selection.thread_execution
                || !grant.project_tools()
                || !grant
                    .scope
                    .selection
                    .assigned_check
                    .as_ref()
                    .is_some_and(|check| check.matches_turn(&grant.scope))
            {
                return false;
            }
            let resolved = crate::routes::mcp_server::find_registered_mcp_tool_name(
                &names,
                Some(server),
                name,
            );
            names.contains(&resolved)
        })
    }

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
            grant.attachments = ordinary_turn(question_branch, &scope);
            // The original proof is scoped to one owner, root and mode.
            // A restricted turn cannot inherit its settings permission.
            grant.settings = self.settings_signature.is_some() && grant.attachments;
            grant.terminal = terminal_allowed(question_branch, &scope);
            grant.scope = scope;
            grant.revoked = next;
            grant.active = true;
        }
    }

    /// These examples may change between requests in the same live session.
    /// Always consult the current turn lease, including after reuse.
    pub(super) fn turn_details(
        &self,
        tools: super::chat_instructions::WorkflowTools,
        request: super::chat_instructions::Presentation,
    ) -> Option<String> {
        let grant = self.grants.lookup(&self.token)?;
        if !grant.project_tools() || !grant.attachments {
            return None;
        }
        tools.details(request)
    }

    pub(crate) fn instructions(
        &self,
        provider: &str,
        tools: super::chat_instructions::WorkflowTools,
    ) -> Option<String> {
        let grant = self.grants.lookup(&self.token)?;
        let full = grant.project_tools();
        let surface = crate::providers::tool_surface::instructions(
            provider,
            grant.terminal && tools.terminal,
            full && tools.terminal,
        )?;
        let mut instructions =
            super::chat_instructions::external(full && grant.attachments, &surface, tools);
        if full && grant.scope.selection.assigned_check.is_some() {
            instructions.push_str("\nUse Jait tools for this assignment in its project worktree. The provider scratchpad does not contain the checkout. Use team.chat only within the assigned team. Preserve the existing consent limits.");
        }
        Some(instructions)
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
    fn settings_follow_the_issued_mode_and_stay_revoked_during_restricted_turns() {
        use crate::providers::contracts::RuntimeMode;
        use crate::security::mcp_settings_access::{HEADER, verify};
        let key = "turn-mode-fixture";
        let grants = Grants::with_settings_key(Arc::new(key.into()));
        grants.set_endpoint("127.0.0.1:1234".parse().unwrap());
        let mut scope = QuestionResume {
            project_id: Some("local".into()),
            project_root: "/fixture".into(),
            selection: Default::default(),
        };
        scope.selection.runtime_mode = Some(RuntimeMode::FullAccess);
        let lease = grants
            .issue("owner".into(), "chat".into(), scope.clone(), false)
            .unwrap();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            HEADER,
            lease
                .settings_signature
                .as_deref()
                .unwrap()
                .parse()
                .unwrap(),
        );
        let permitted = || {
            grants.lookup(&lease.token).is_some_and(|grant| {
                grant.settings
                    && verify(
                        &headers,
                        key,
                        &grant.owner,
                        &grant.session,
                        &grant.scope.project_root,
                        settings_mode(&grant.scope),
                    )
            })
        };
        assert!(permitted());
        grants.set_session_runtime_mode("chat", RuntimeMode::Supervised);
        assert!(!permitted());
        lease.pause_turn();
        assert!(!permitted());
        lease.resume_turn(scope.clone(), true);
        assert!(!permitted());
        scope.selection.ask_mode = true;
        lease.resume_turn(scope.clone(), false);
        assert!(!permitted());
        scope.selection.ask_mode = false;
        scope.project_root = "/another-project".into();
        lease.resume_turn(scope.clone(), false);
        assert!(!permitted());
        scope.project_root = "/fixture".into();
        lease.resume_turn(scope, false);
        assert!(permitted());
    }

    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn internal_chat_servers_match_listener_headers_and_revoke_the_turn_token() {
        let cases = [
            ("0.0.0.0", 3051),
            ("::", 3052),
            ("127.0.0.1", 4100),
            ("::1", 4101),
            ("192.0.2.9", 4123),
            ("2001:db8::1", 4444),
        ];
        let observed = std::process::Command::new("bun").current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("INTERNAL_LISTENERS",json!(cases).to_string())
            .args(["-e", r#"
                import {getInternalChatRequestHeaders} from '../gateway/src/services/internal-chat-request.ts';
                const inputs=JSON.parse(process.env.INTERNAL_LISTENERS);
                console.log(JSON.stringify(inputs.map(([host,port]) =>
                    getInternalChatRequestHeaders({host,port},'fixture'))));
            "#]).output().unwrap();
        assert!(
            observed.status.success(),
            "{}",
            String::from_utf8_lossy(&observed.stderr)
        );
        let headers: Vec<Value> = serde_json::from_slice(&observed.stdout).unwrap();
        assert_eq!(headers.len(), cases.len());
        for ((host, port), reference) in cases.into_iter().zip(headers) {
            let grants = Grants::default();
            let scope = QuestionResume {
                project_id: Some("local".into()),
                project_root: "/project".into(),
                selection: Default::default(),
            };
            assert!(
                grants
                    .issue("owner".into(), "chat".into(), scope.clone(), false)
                    .is_none()
            );
            assert!(!grants.permits_project_skills(false, &scope));
            grants.set_endpoint(SocketAddr::new(host.parse().unwrap(), port));
            let lease = grants
                .issue("owner".into(), "chat".into(), scope, false)
                .unwrap();
            let token = lease.token.clone();
            let servers = lease.servers();
            assert_eq!(servers.len(), 2);
            for (server, set) in servers.iter().zip(["core", "deferred"]) {
                let authority = reference["host"].as_str().unwrap();
                assert_eq!(
                    server["url"],
                    format!("http://{authority}/mcp?toolSet={set}")
                );
                let auth = server["headers"][0]["value"].as_str().unwrap();
                assert_eq!(server["headers"][0]["name"], "Authorization");
                assert!(auth.ends_with(token.as_str()));
                assert_eq!(auth.replace(&token, "fixture"), reference["authorization"]);
                let grant = grants
                    .lookup(auth.strip_prefix("Bearer ").unwrap())
                    .unwrap();
                assert_eq!(grant.owner, "owner");
                assert_eq!(grant.session, "chat");
            }
            drop(lease);
            assert!(grants.lookup(&token).is_none());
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
            assert_eq!(grants.permits_project_skills(branch, &scope), allowed);
            let mut unbound = scope.clone();
            unbound.project_root.clear();
            assert!(!grants.permits_project_skills(branch, &unbound));
            let lease = grants
                .issue("owner".into(), "current".into(), scope, branch)
                .unwrap();
            let token = lease.token.clone();
            let grant = grants.lookup(&token).unwrap();
            assert_eq!(grant.attachments, allowed);
            assert_eq!(grant.project_tools(), allowed);
            for provider in ["codex", "opencode", "future-provider"] {
                let tools = super::super::chat_instructions::WorkflowTools {
                    terminal: true,
                    file_stat: true,
                    screenshot: true,
                    record: true,
                    task: true,
                    browser_type: true,
                    ..Default::default()
                };
                let prompt = lease.instructions(provider, tools).unwrap();
                let disabled = lease.instructions(provider, Default::default()).unwrap();
                for hint in [
                    "browser.record",
                    "browser.screenshot",
                    "browser.task",
                    "browser.type",
                    "jait.terminal",
                ] {
                    assert!(!disabled.contains(hint), "{provider}: {hint}");
                }
                for hint in [
                    "browser.record",
                    "browser.type",
                    "jait.terminal",
                    "chat.attachment.list",
                ] {
                    assert_eq!(prompt.contains(hint), allowed, "{provider}: {hint}");
                }
                assert!(prompt.contains("<openUI>"));
                let details = |text| {
                    lease.turn_details(
                        tools,
                        super::super::chat_instructions::Presentation::for_request(text, false),
                    )
                };
                assert!(details("fix a parser").is_none());
                let follow_up = details("show a GIF in the browser");
                assert_eq!(follow_up.is_some(), allowed);
                if let Some(details) = follow_up {
                    assert!(details.contains("Before showing visual evidence"));
                    assert!(!details.contains("<projectContext>"));
                }
            }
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

    #[test]
    fn supervised_check_dispatch_requires_a_live_thread_grant() {
        let grants = Grants::with_settings_key(Arc::new("fixture".into()));
        grants.set_endpoint("127.0.0.1:1234".parse().unwrap());
        let (_db, session, mut scope) =
            crate::services::persona_self_check::active_provider_check(false);
        let lease = grants
            .issue("u".into(), session.clone(), scope.clone(), false)
            .unwrap();
        let core = crate::providers::jait_mcp::JAIT_CORE_MCP_SERVER_NAME;
        assert!(!lease.thread_dispatch(&session)(core, "team_chat"));
        scope.selection.thread_execution = true;
        lease.resume_turn(scope.clone(), false);
        let dispatch = lease.thread_dispatch(&session);
        assert!(dispatch(core, "team_chat"));
        assert!(dispatch(core, "tools_search"));
        assert!(!lease.thread_dispatch("another")(core, "team_chat"));
        assert!(!dispatch(core, "unknown_tool"));
        lease.pause_turn();
        assert!(!dispatch(core, "team_chat"));
        lease.resume_turn(scope.clone(), false);
        assert!(
            !dispatch(core, "team_chat"),
            "a resumed turn cannot revive an earlier grant"
        );
        assert!(lease.thread_dispatch(&session)(core, "team_chat"));
        scope.selection.assigned_check = None;
        lease.resume_turn(scope, false);
        assert!(!lease.thread_dispatch(&session)(core, "team_chat"));
    }

    #[test]
    fn assigned_check_project_tools_do_not_grant_chat_or_account_access() {
        use crate::providers::contracts::RuntimeMode;
        let grants = Grants::with_settings_key(Arc::new("fixture".into()));
        grants.set_endpoint("127.0.0.1:1234".parse().unwrap());
        for full in [false, true] {
            let (db, session, scope) =
                crate::services::persona_self_check::active_provider_check(full);
            let check = scope.selection.assigned_check.as_ref().unwrap();
            assert!(check.current(&db, "u", &session).unwrap());
            let lease = grants
                .issue("u".into(), session.clone(), scope.clone(), false)
                .unwrap();
            let current = || grants.lookup(&lease.token).unwrap();
            assert!(current().project_tools());
            assert!(current().terminal);
            assert!(!current().settings && !current().attachments);
            assert!(lease.settings_signature.is_none());
            let tools = super::super::chat_instructions::WorkflowTools {
                terminal: true,
                ..Default::default()
            };
            for provider in ["muse-code", "mistral-vibe"] {
                let prompt = lease.instructions(provider, tools).unwrap();
                assert!(prompt.contains("jait.terminal"), "{provider}: {prompt}");
                assert!(prompt.contains("team.chat"));
                assert!(!prompt.contains("chat.attachment.list"));
                assert!(
                    !lease
                        .instructions(provider, Default::default())
                        .unwrap()
                        .contains("jait.terminal")
                );
            }
            grants.set_session_runtime_mode(
                &session,
                if full {
                    RuntimeMode::Supervised
                } else {
                    RuntimeMode::FullAccess
                },
            );
            assert_eq!(
                current().scope.selection.runtime_mode,
                scope.selection.runtime_mode
            );
            // This authority never survives serialization or a change in turn scope.
            let wire = serde_json::to_value(&scope.selection).unwrap();
            assert!(wire.get("assigned_check").is_none());
            assert!(wire.get("assignedCheck").is_none());
            lease.pause_turn();
            lease.resume_turn(scope.clone(), true);
            assert!(!current().project_tools());
            for case in ["plain", "root", "mode", "provider", "ask", "grant", "plan"] {
                let mut other = scope.clone();
                match case {
                    "plain" => other.selection.assigned_check = None,
                    "root" => other.project_root = "/other".into(),
                    "mode" => other.selection.runtime_mode = None,
                    "provider" => other.selection.provider = Some("other".into()),
                    "ask" => other.selection.ask_mode = true,
                    "grant" => other.selection.handoff = None,
                    _ => other.selection.plan_mode = true,
                }
                lease.resume_turn(other, false);
                assert!(!current().project_tools() && !current().terminal, "{case}");
                assert!(!current().settings && !current().attachments, "{case}");
            }
            lease.resume_turn(scope, false);
            assert!(current().project_tools());
        }
    }

    #[test]
    fn set_session_runtime_mode_updates_only_active_ordinary_project_grants() {
        use crate::providers::contracts::RuntimeMode;
        use crate::services::team_handoff_authority::ThreadHandoff;

        let grants = Grants::default();
        grants.set_endpoint("127.0.0.1:1234".parse().unwrap());
        let base_scope = || QuestionResume {
            project_id: Some("local".into()),
            project_root: "/project".into(),
            selection: crate::routes::chat::TurnSelection {
                runtime_mode: Some(RuntimeMode::Supervised),
                ..Default::default()
            },
        };

        let ordinary = grants
            .issue("owner".into(), "sess-1".into(), base_scope(), false)
            .unwrap();
        let other_session = grants
            .issue("owner".into(), "sess-2".into(), base_scope(), false)
            .unwrap();
        let paused = grants
            .issue("owner".into(), "sess-1".into(), base_scope(), false)
            .unwrap();
        paused.pause_turn();
        let question = grants
            .issue("owner".into(), "sess-1".into(), base_scope(), true)
            .unwrap();
        let mut ask_scope = base_scope();
        ask_scope.selection.ask_mode = true;
        let ask = grants
            .issue("owner".into(), "sess-1".into(), ask_scope, false)
            .unwrap();
        let mut handoff_scope = base_scope();
        handoff_scope.selection.handoff = Some(ThreadHandoff::relay(false, None, "origin-1", None));
        let handoff = grants
            .issue("owner".into(), "sess-1".into(), handoff_scope, false)
            .unwrap();

        grants.set_session_runtime_mode("sess-1", RuntimeMode::FullAccess);

        assert_eq!(
            grants
                .lookup(&ordinary.token)
                .unwrap()
                .scope
                .selection
                .runtime_mode,
            Some(RuntimeMode::FullAccess)
        );
        assert_eq!(
            grants
                .lookup(&other_session.token)
                .unwrap()
                .scope
                .selection
                .runtime_mode,
            Some(RuntimeMode::Supervised)
        );
        assert!(grants.lookup(&paused.token).is_none());
        assert_eq!(
            grants
                .lookup(&question.token)
                .unwrap()
                .scope
                .selection
                .runtime_mode,
            Some(RuntimeMode::Supervised)
        );
        assert_eq!(
            grants
                .lookup(&ask.token)
                .unwrap()
                .scope
                .selection
                .runtime_mode,
            Some(RuntimeMode::Supervised)
        );
        assert_eq!(
            grants
                .lookup(&handoff.token)
                .unwrap()
                .scope
                .selection
                .runtime_mode,
            Some(RuntimeMode::Supervised)
        );

        // Downgrading back to supervised takes effect immediately on the active ordinary grant.
        grants.set_session_runtime_mode("sess-1", RuntimeMode::Supervised);
        assert_eq!(
            grants
                .lookup(&ordinary.token)
                .unwrap()
                .scope
                .selection
                .runtime_mode,
            Some(RuntimeMode::Supervised)
        );

        drop((ordinary, other_session, paused, question, ask, handoff));
    }
}
