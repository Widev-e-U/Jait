//! Opt-in consent presentation over the native queue. Ownership and audit adapters
//! are mandatory host inputs; all synchronous policy/storage work uses a bounded lane.
use super::auth::{self, AuthState, response};
use crate::{
    db::identifiers::uuidv7,
    runtime::blocking::BlockingLane,
    security::{
        consent_executor::supports_permanent_tool_approval,
        consent_manager::{
            ApprovalScope, ApproveForeverOutcome, ConsentManager, ConsentQueueEvent, ConsentStatus,
            DecisionVia, MAX_LEASED_BATCH_CLAIMS, ReconciledConsent, ReviewedSelectionItem,
            ReviewedSelectionOutcome, ReviewedSelectionStatus,
        },
        tool_permissions::{ConsentLevel, ToolPermission, resolve_tool_permission},
    },
};
use axum::{
    Router,
    extract::{Request, State},
    http::Method,
    response::Response,
    routing::{delete, get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// The host supplies ControlAccess::session, including owned thread fallback.
/// Missing stores must deny access, rather than infer ownership from reachability.
pub type ConsentOwnership = Arc<dyn Fn(&str, &str) -> Result<bool, String> + Send + Sync>;
/// Returns the owned workflow sessions whose approvals appear in an origin chat.
pub type ConsentOriginWorkflows =
    Arc<dyn Fn(&str, &str) -> Result<Vec<String>, String> + Send + Sync>;
/// `(user, request id, approve, reason)`; true when this call resolved the request.
pub type ConsentClaim =
    Arc<dyn Fn(&str, &str, bool, Option<String>) -> Result<bool, String> + Send + Sync>;
/// `(user, request id, approve, reason, scope)`; true when this call resolved the request.
pub type ConsentScopedClaim = Arc<
    dyn Fn(&str, &str, bool, Option<String>, Option<ApprovalScope>) -> Result<bool, String>
        + Send
        + Sync,
>;
/// `(user, session, reason)`; approves every pending request of a session the user owns
/// and returns the ids this call resolved.
pub type ConsentBatchClaim =
    Arc<dyn Fn(&str, &str, Option<String>) -> Result<Vec<String>, String> + Send + Sync>;
pub(crate) type ReviewedSelectionClaim = Arc<
    dyn Fn(
            &str,
            &str,
            Vec<ReviewedSelectionItem>,
        ) -> Result<Option<Vec<ReviewedSelectionOutcome>>, String>
        + Send
        + Sync,
>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewedSelectionBody {
    session_id: String,
    items: Vec<ReviewedSelectionItem>,
}

/// `(user, session)`; switches an owned chat session to full-access mode (persisting
/// `chat.providerRuntimeMode = "full-access"`, syncing clients, and updating active ACP/MCP
/// sessions) before pending consents are resolved.
pub type ConsentSwitchToFullAccess = Arc<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>;
pub type ConsentAudit = Arc<dyn Fn(Value) -> Result<(), String> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolApprovalOption {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// Capture an ownership-filtered snapshot and its change subscription together.
/// The caller must authenticate the user and limit connection admission. A wakeup
/// or lag requires reconciliation of pending requests and missed decisions;
/// a pending snapshot alone cannot recover decisions.
/// Ownership errors fail the entire snapshot closed. Filtering runs in the bounded
/// blocking lane because the host ownership adapter may consult storage.
pub async fn subscribe_owned_pending(
    manager: ConsentManager,
    owns_session: ConsentOwnership,
    user: String,
    lane: BlockingLane,
) -> Result<
    (
        Vec<Value>,
        tokio::sync::broadcast::Receiver<ConsentQueueEvent>,
    ),
    String,
> {
    if user.trim().is_empty() {
        return Err("authenticated user required".into());
    }
    lane.run(move || {
        let (requests, changes) = manager
            .try_subscribe_pending_changes()
            .map_err(str::to_owned)?;
        let mut visible = Vec::new();
        for request in requests {
            if owns_session(&request.session_id, &user)? {
                visible.push(json!({"id":request.id,"sessionId":request.session_id}));
            }
        }
        Ok((visible, changes))
    })
    .await
    .map_err(|_| "consent snapshot unavailable".to_string())?
}
/// Refresh a live subscriber without consuming another admission slot. Keep the
/// receiver alive while calling this, and treat queued notifications as wakeups.
pub async fn refresh_owned_pending(
    manager: ConsentManager,
    owns_session: ConsentOwnership,
    user: String,
    lane: BlockingLane,
) -> Result<Vec<Value>, String> {
    if user.trim().is_empty() {
        return Err("authenticated user required".into());
    }
    lane.run(move || {
        let mut visible = Vec::new();
        for request in manager.pending_snapshot().map_err(str::to_owned)? {
            if owns_session(&request.session_id, &user)? {
                visible.push(json!({"id":request.id,"sessionId":request.session_id}));
            }
        }
        Ok(visible)
    })
    .await
    .map_err(|_| "consent snapshot unavailable".to_string())?
}
/// Recover only IDs previously delivered to this subscriber. The caller must
/// keep its subscription alive, serialize delivery with recovery, and recheck
/// ownership at delivery; this adapter alone does not establish wire ordering.
pub async fn reconcile_owned_observed(
    manager: ConsentManager,
    owns_session: ConsentOwnership,
    user: String,
    observed_ids: Vec<String>,
    lane: BlockingLane,
) -> Result<Vec<Value>, String> {
    if user.trim().is_empty() {
        return Err("authenticated user required".into());
    }
    lane.run(move || {
        let mut visible = Vec::new();
        for item in manager.reconcile_observed(&observed_ids).map_err(str::to_owned)? {
            match item {
                ReconciledConsent::Pending(identity) => {
                    if owns_session(&identity.session_id, &user)? {
                        visible.push(json!({"id": identity.id, "sessionId": identity.session_id, "status": "pending"}));
                    }
                }
                ReconciledConsent::Resolved { session_id, decision } => {
                    if owns_session(&session_id, &user)? {
                        visible.push(json!({"type": "consent.resolved", "sessionId": session_id, "payload": &*decision}));
                    }
                }
            }
        }
        Ok(visible)
    }).await.map_err(|_| "consent reconciliation unavailable".to_string())?
}
/// Filter each live transition against current ownership before delivery.
/// A recovery signal is an error, not a wire event: current clients do not
/// understand it. The caller must stop delivery and reconcile missed decisions
/// as well as pending requests; a pending-only snapshot cannot restore both.
/// Resolved payloads are provisional until queue reconciliation confirms them.
/// If reconciliation is in progress, the caller must retry recovery after a
/// queue change; recovery also fails closed after an unsuccessful transition.
pub async fn filter_owned_event(
    manager: ConsentManager,
    event: ConsentQueueEvent,
    owns_session: ConsentOwnership,
    user: String,
    lane: BlockingLane,
) -> Result<Option<Value>, String> {
    if user.trim().is_empty() {
        return Err("authenticated user required".into());
    }
    lane.run(move || {
        match event {
            ConsentQueueEvent::Required(request) => {
                if !owns_session(&request.session_id, &user)? {
                    return Ok(None);
                }
                let reconciled = manager.reconcile_observed(std::slice::from_ref(&request.id))
                    .map_err(|_| "consent event recovery required".to_string())?;
                match &reconciled[0] {
                    ReconciledConsent::Pending(current)
                        if current.id == request.id && current.session_id == request.session_id => {}
                    _ => return Err("consent event recovery required".into()),
                }
                // An identity match alone does not authenticate the prompt body.
                // Never forward a queued payload that differs from the current request.
                let current = manager.get_request(&request.id)
                    .ok_or_else(|| "consent event recovery required".to_string())?
                    .snapshot();
                if current != *request {
                    return Err("consent event recovery required".into());
                }
                Ok(Some(json!({"type":"consent.required", "sessionId":request.session_id, "payload":&*request})))
            }
            ConsentQueueEvent::Resolved { session_id, decision } => {
                if !owns_session(&session_id, &user)? {
                    return Ok(None);
                }
                let reconciled = manager.reconcile_observed(std::slice::from_ref(&decision.request_id))
                    .map_err(|_| "consent event recovery required".to_string())?;
                match &reconciled[0] {
                    ReconciledConsent::Resolved { session_id: current_session, decision: current }
                        if current_session == &session_id && **current == *decision => {}
                    _ => return Err("consent event recovery required".into()),
                }
                Ok(Some(json!({"type":"consent.resolved", "sessionId":session_id, "payload":&*decision})))
            }
            ConsentQueueEvent::SnapshotRequired | ConsentQueueEvent::FinalizationComplete => {
                Err("consent event recovery required".into())
            }
        }
    }).await.map_err(|_| "consent event unavailable".to_string())?
}
#[derive(Clone)]
pub struct ConsentRoutes {
    pub auth: AuthState,
    pub manager: ConsentManager,
    pub owns_session: ConsentOwnership,
    /// Adds virtual workflow sessions to request reads and individual HTTP decisions.
    pub owns_workflow_session: Option<ConsentOwnership>,
    pub origin_workflows: Option<ConsentOriginWorkflows>,
    pub audit: ConsentAudit,
    /// Decides under the host's ownership lease so a revocation cannot slip in between
    /// the ownership check and the decision. Without it, decisions use the manager
    /// directly after the point-in-time `owns_session` check.
    pub claim: Option<ConsentClaim>,
    /// Scoped counterpart of `claim` for explicit `once` / `forever` approval scopes.
    pub scoped_claim: Option<ConsentScopedClaim>,
    /// Same lease for the approve-all paths; without it they approve one by one.
    pub batch_claim: Option<ConsentBatchClaim>,
    pub(crate) reviewed_selection: Option<ReviewedSelectionClaim>,
    /// Invoked before `approve_pending` when `POST /api/consent/:id/approve-all` passes
    /// `switchToFullAccess: true`.
    pub on_switch_to_full_access: Option<ConsentSwitchToFullAccess>,
    pub lane: BlockingLane,
    pub active_profile_name: Option<String>,
    /// Preserve the host permission map's insertion order.
    pub permissions: Vec<ToolPermission>,
    /// Registered tools available for permanent per-user approval management.
    pub available_tools: Vec<ToolApprovalOption>,
}
impl ConsentRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/consent/policy", get(handle))
            .route(
                "/api/consent/tool-approvals",
                get(handle).post(handle).delete(handle),
            )
            .route("/api/consent/tool-approvals/{toolName}", delete(handle))
            .route("/api/consent/pending", get(handle))
            .route("/api/consent/pending/{session}", get(handle))
            // Fastify falls back to the ID action route by method; Axum's
            // static `pending` prefix otherwise shadows these POST requests.
            .route("/api/consent/pending/approve", get(handle).post(handle))
            .route("/api/consent/pending/reject", get(handle).post(handle))
            .route("/api/consent/pending/approve-all", get(handle).post(handle))
            .route(
                "/api/consent/pending/{session}/approve-all",
                get(handle).post(handle).delete(handle),
            )
            .route("/api/consent/count", get(handle))
            .route("/api/consent/reviewed-batch", get(handle).post(handle))
            .route("/api/consent/{id}", get(handle))
            .route("/api/consent/{id}/approve", post(handle))
            .route("/api/consent/{id}/reject", post(handle))
            .route("/api/consent/{id}/approve-all", post(handle))
            .route("/api/trust", get(handle))
            .with_state(self)
    }
    fn owns_workflow_consent(&self, session: &str, user: &str) -> Result<bool, String> {
        match &self.owns_workflow_session {
            Some(owns_workflow) => owns_workflow(session, user),
            None => Ok(false),
        }
    }

    fn run(
        &self,
        method: Method,
        parts: Vec<String>,
        user: String,
        body: Value,
    ) -> Result<(u16, Value), String> {
        let p: Vec<&str> = parts.iter().map(String::as_str).collect();
        if method == Method::POST && p.as_slice() == ["api", "consent", "reviewed-batch"] {
            return self.approve_reviewed_selection(&user, body);
        }
        let is_tool_approvals = p.get(2) == Some(&"tool-approvals");
        let request_action = p.len() == 4 && method == Method::POST && !is_tool_approvals;
        let session = if p.get(2) == Some(&"pending") && !request_action {
            p.get(3).copied()
        } else {
            None
        };
        let id = if request_action
            || (p.len() == 3 && !matches!(p[2], "policy" | "pending" | "count" | "tool-approvals"))
        {
            Some(p[2])
        } else {
            None
        };
        // Match the reference preHandler before reads, decisions, overrides or audit.
        if let Some(id) = id {
            let Some(req) = self.manager.get_request(id).map(|r| r.snapshot()) else {
                return Ok(not_found(None));
            };
            if req.status != ConsentStatus::Pending {
                return Ok(not_found(None));
            }
            if !(self.owns_session)(&req.session_id, &user)? {
                if !self.owns_workflow_consent(&req.session_id, &user)? {
                    return Ok(not_found(None));
                }
                if p.get(3) == Some(&"approve-all") {
                    return Ok(not_found(Some(
                        "Consent request not found or already resolved",
                    )));
                }
            }
        }
        if let Some(session) = session
            && !(self.owns_session)(session, &user)?
        {
            return Ok(not_found(None));
        }
        let reason = body
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let perm_map: HashMap<String, ToolPermission> = self
            .permissions
            .iter()
            .map(|perm| (perm.tool_name.clone(), perm.clone()))
            .collect();
        let is_eligible_tool = |tool_name: &str| -> bool {
            supports_permanent_tool_approval(tool_name)
                && resolve_tool_permission(tool_name, &perm_map)
                    .permission
                    .consent_level
                    != ConsentLevel::None
        };
        let result = match p.as_slice() {
            ["api", "consent", "policy"] => {
                json!({"activeProfileName":self.active_profile_name,"toolCount":self.permissions.len(),"permissions":self.permissions,"unknownToolsRequireConsent":true})
            }
            ["api", "consent", "tool-approvals"] if method == Method::GET => {
                let tools: Vec<&ToolApprovalOption> = self
                    .available_tools
                    .iter()
                    .filter(|tool| is_eligible_tool(&tool.name))
                    .collect();
                let approvals = self.manager.list_tool_approvals(&user)?;
                json!({"approvals": approvals, "tools": tools})
            }
            ["api", "consent", "tool-approvals"] if method == Method::POST => {
                let Some(tool_name) = body.get("toolName").and_then(Value::as_str) else {
                    return Ok((400, json!({"error": "TOOL_APPROVAL_UNAVAILABLE"})));
                };
                let registered = self
                    .available_tools
                    .iter()
                    .any(|tool| tool.name == tool_name);
                if !registered || !is_eligible_tool(tool_name) {
                    return Ok((400, json!({"error": "TOOL_APPROVAL_UNAVAILABLE"})));
                }
                if !self.manager.save_tool_approval(&user, tool_name)? {
                    return Ok((503, json!({"error": "TOOL_APPROVALS_UNAVAILABLE"})));
                }
                self.write_audit_with_tool(
                    None,
                    "consent.tool_approval.add",
                    Some(tool_name),
                    json!({"userId": user}),
                )?;
                let approvals = self.manager.list_tool_approvals(&user)?;
                json!({"approvals": approvals})
            }
            ["api", "consent", "tool-approvals"] if method == Method::DELETE => {
                self.manager.clear_tool_approvals(&user)?;
                self.write_audit_with_tool(
                    None,
                    "consent.tool_approval.clear",
                    None,
                    json!({"userId": user}),
                )?;
                let approvals = self.manager.list_tool_approvals(&user)?;
                json!({"approvals": approvals})
            }
            ["api", "consent", "tool-approvals", tool_name] if method == Method::DELETE => {
                self.manager.remove_tool_approval(&user, tool_name)?;
                self.write_audit_with_tool(
                    None,
                    "consent.tool_approval.remove",
                    Some(tool_name),
                    json!({"userId": user}),
                )?;
                let approvals = self.manager.list_tool_approvals(&user)?;
                json!({"approvals": approvals})
            }
            ["api", "consent", "pending"] | ["api", "consent", "count"] => {
                let mut requests = vec![];
                for entry in self.manager.list_pending(None) {
                    let req = entry.snapshot();
                    if (self.owns_session)(&req.session_id, &user)?
                        || self.owns_workflow_consent(&req.session_id, &user)?
                    {
                        requests.push(req);
                    }
                }
                if p[2] == "count" {
                    json!({"count":requests.len()})
                } else {
                    json!({"requests":requests})
                }
            }
            ["api", "consent", "pending", session] if method == Method::GET => {
                let pending = self.manager.list_pending(None);
                let mut requests = Vec::new();
                let mut workflows = Vec::new();
                for entry in pending {
                    let request = entry.snapshot();
                    if request.session_id == *session {
                        requests.push(
                            serde_json::to_value(request).map_err(|error| error.to_string())?,
                        );
                    } else if request.session_id.starts_with("workflow:") {
                        workflows.push(request);
                    }
                }
                if let Some(origin_workflows) = &self.origin_workflows
                    && !workflows.is_empty()
                {
                    let owned = origin_workflows(session, &user)?;
                    for request in workflows {
                        if owned.contains(&request.session_id) {
                            let mut mirrored =
                                serde_json::to_value(request).map_err(|error| error.to_string())?;
                            mirrored["originSessionId"] = json!(session);
                            requests.push(mirrored);
                        }
                    }
                }
                json!({"requests": requests})
            }
            ["api", "consent", id] => {
                let Some(req) = self.manager.get_request(id) else {
                    return Ok(not_found(Some("Consent request not found")));
                };
                json!(req.snapshot())
            }
            ["api", "consent", id, action @ ("approve" | "reject")] => {
                let approve = *action == "approve";
                let scope = if approve {
                    match body.get("scope") {
                        None => None,
                        Some(Value::String(value)) if value == "once" => Some(ApprovalScope::Once),
                        Some(Value::String(value)) if value == "forever" => {
                            Some(ApprovalScope::Forever)
                        }
                        _ => return Ok((400, json!({"error": "INVALID_APPROVAL_SCOPE"}))),
                    }
                } else {
                    None
                };
                let reason = if approve {
                    reason
                } else {
                    Some(reason.unwrap_or_else(|| "User rejected".into()))
                };
                let ok = if scope == Some(ApprovalScope::Forever) {
                    let Some((eligible, tool_name)) =
                        self.manager.can_approve_forever_for(id, &user)
                    else {
                        return Ok(not_found(Some(
                            "Consent request not found or already resolved",
                        )));
                    };
                    if !eligible || !self.manager.has_store() {
                        return Ok((409, json!({"error": "TOOL_APPROVAL_UNAVAILABLE"})));
                    }
                    if self.scoped_claim.is_some() || self.claim.is_some() {
                        let resolved = self.decide_owned_with_scope(
                            &user,
                            id,
                            true,
                            reason.clone(),
                            Some(ApprovalScope::Forever),
                        )?;
                        if resolved && !self.manager.save_tool_approval(&user, &tool_name)? {
                            return Ok((409, json!({"error": "TOOL_APPROVAL_UNAVAILABLE"})));
                        }
                        resolved
                    } else {
                        match self.manager.approve_forever(id, &user, reason.clone())? {
                            ApproveForeverOutcome::Approved => true,
                            ApproveForeverOutcome::Missing => false,
                            ApproveForeverOutcome::Unavailable => {
                                return Ok((409, json!({"error": "TOOL_APPROVAL_UNAVAILABLE"})));
                            }
                        }
                    }
                } else {
                    self.decide_owned_with_scope(&user, id, approve, reason.clone(), scope)?
                };
                if !ok {
                    return Ok(not_found(Some(
                        "Consent request not found or already resolved",
                    )));
                }
                let mut inputs = json!({"requestId":id});
                if let Some(reason) = reason {
                    inputs["reason"] = json!(reason);
                }
                if let Some(scope) = scope {
                    inputs["scope"] = json!(scope);
                }
                self.write_audit(None, &format!("consent.{action}"), inputs)?;
                json!({"ok":true,"decision":if approve { "approved" } else { "rejected" }})
            }
            ["api", "consent", id, "approve-all"] => {
                let Some(req) = self
                    .manager
                    .get_request(id)
                    .map(|r| r.snapshot())
                    .filter(|r| r.status == ConsentStatus::Pending)
                else {
                    return Ok(not_found(Some(
                        "Consent request not found or already resolved",
                    )));
                };
                if req.individual_approval == Some(true) {
                    return Ok((409, json!({"error":"INDIVIDUAL_APPROVAL_REQUIRED"})));
                }
                let switch_to_full_access = body["switchToFullAccess"] == Value::Bool(true);
                if switch_to_full_access && let Some(switch) = &self.on_switch_to_full_access {
                    switch(&user, &req.session_id)?;
                }
                let approval_reason = if switch_to_full_access {
                    "consent.approve-all.full-access"
                } else {
                    "notification.approve-all"
                };
                let ids =
                    self.approve_pending(&user, &req.session_id, Some(approval_reason.into()))?;
                json!({"ok":true,"sessionId":req.session_id,"approvedCount":ids.len(),"requestIds":ids})
            }
            ["api", "consent", "pending", session, "approve-all"] => {
                if method == Method::POST {
                    self.manager.enable_approve_all_for_session(session)?;
                    let ids = self.approve_pending(&user, session, reason)?;
                    json!({"ok":true,"sessionId":session,"approveAllEnabled":true,"approvedCount":ids.len(),"requestIds":ids})
                } else if method == Method::DELETE {
                    self.manager.disable_approve_all_for_session(session)?;
                    self.write_audit(
                        Some(session),
                        "consent.approve_all.clear",
                        json!({"sessionId":session}),
                    )?;
                    json!({"ok":true,"sessionId":session,"approveAllEnabled":false})
                } else {
                    json!({"sessionId":session,"approveAllEnabled":self.manager.is_approve_all_enabled_for_session(session)})
                }
            }
            _ => unreachable!("registered consent route"),
        };
        Ok((200, result))
    }
    fn approve_reviewed_selection(&self, user: &str, body: Value) -> Result<(u16, Value), String> {
        let invalid = || (400, json!({"error": "INVALID_CONSENT_SELECTION"}));
        let Ok(body) = serde_json::from_value::<ReviewedSelectionBody>(body) else {
            return Ok(invalid());
        };
        if body.items.len() > MAX_LEASED_BATCH_CLAIMS {
            return Ok((
                422,
                json!({
                    "error": "CONSENT_SELECTION_LIMIT",
                    "maxItems": MAX_LEASED_BATCH_CLAIMS
                }),
            ));
        }
        let mut ids = HashSet::new();
        if body.session_id.trim().is_empty()
            || body.items.is_empty()
            || body.items.iter().any(|item| {
                item.request_id.trim().is_empty()
                    || item.revision.trim().is_empty()
                    || !ids.insert(item.request_id.as_str())
            })
        {
            return Ok(invalid());
        }
        let Some(claim) = &self.reviewed_selection else {
            return Ok(not_found(None));
        };
        let Some(outcomes) = claim(user, &body.session_id, body.items)? else {
            return Ok(not_found(None));
        };
        for outcome in &outcomes {
            if outcome.status == ReviewedSelectionStatus::Approved {
                self.write_audit(
                    Some(&body.session_id),
                    "consent.approve",
                    json!({"requestId": outcome.request_id, "scope": "once", "reviewedBatch": true}),
                )?;
            }
        }
        Ok((
            200,
            json!({"sessionId": body.session_id, "outcomes": outcomes}),
        ))
    }
    fn decide_owned(
        &self,
        user: &str,
        id: &str,
        approve: bool,
        reason: Option<String>,
    ) -> Result<bool, String> {
        self.decide_owned_with_scope(user, id, approve, reason, None)
    }
    fn decide_owned_with_scope(
        &self,
        user: &str,
        id: &str,
        approve: bool,
        reason: Option<String>,
        scope: Option<ApprovalScope>,
    ) -> Result<bool, String> {
        if let Some(claim) = &self.scoped_claim {
            return claim(user, id, approve, reason, scope);
        }
        if let Some(claim) = &self.claim {
            return claim(user, id, approve, reason);
        }
        if approve {
            self.manager
                .approve_with_scope(id, Some(DecisionVia::Click), reason, scope)
        } else {
            self.manager.reject(id, Some(DecisionVia::Click), reason)
        }
    }
    fn approve_pending(
        &self,
        user: &str,
        session: &str,
        reason: Option<String>,
    ) -> Result<Vec<String>, String> {
        let mut ids = vec![];
        let audit = |id: &str| {
            let mut inputs = json!({"requestId":id,"bulk":true});
            if let Some(reason) = &reason {
                inputs["reason"] = json!(reason);
            }
            self.write_audit(Some(session), "consent.approve", inputs)
        };
        if let Some(batch) = &self.batch_claim {
            // The leased batch resolves every request first; audit follows once the lease is released.
            ids = batch(user, session, reason.clone())?;
            for id in &ids {
                audit(id)?;
            }
        } else {
            // As in the reference, each approval is audited before the next is decided.
            for entry in self.manager.batch_candidates(session) {
                let id = entry.snapshot().id;
                if self
                    .manager
                    .approve(&id, Some(DecisionVia::Click), reason.clone())?
                {
                    audit(&id)?;
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }
    fn write_audit(
        &self,
        session: Option<&str>,
        action: &str,
        inputs: Value,
    ) -> Result<(), String> {
        self.write_audit_with_tool(session, action, None, inputs)
    }
    fn write_audit_with_tool(
        &self,
        session: Option<&str>,
        action: &str,
        tool_name: Option<&str>,
        inputs: Value,
    ) -> Result<(), String> {
        let mut event = json!({"actionId":uuidv7().to_string(),"actionType":action,"status":"executed","inputs":inputs});
        if let Some(session) = session {
            event["sessionId"] = json!(session);
        }
        if let Some(tool_name) = tool_name {
            event["toolName"] = json!(tool_name);
        }
        (self.audit)(event)
    }
}
impl crate::ws::WsConsentControl for ConsentRoutes {
    fn decide(
        &self,
        user: &str,
        request_id: &str,
        approve: bool,
        reason: Option<String>,
    ) -> Result<bool, String> {
        // WebSocket decisions require an owned stored session.
        let Some(req) = self.manager.get_request(request_id).map(|r| r.snapshot()) else {
            return Ok(false);
        };
        if req.status != ConsentStatus::Pending || !(self.owns_session)(&req.session_id, user)? {
            return Ok(false);
        }
        let ok = self.decide_owned(user, request_id, approve, reason.clone())?;
        if ok {
            let mut inputs = json!({"requestId":request_id});
            if let Some(reason) = reason {
                inputs["reason"] = json!(reason);
            }
            self.write_audit(
                None,
                if approve {
                    "consent.approve"
                } else {
                    "consent.reject"
                },
                inputs,
            )?;
        }
        Ok(ok)
    }
}
fn not_found(details: Option<&str>) -> (u16, Value) {
    let mut body = json!({"error":"NOT_FOUND"});
    if let Some(details) = details {
        body["details"] = json!(details);
    }
    (404, body)
}
async fn handle(State(state): State<ConsentRoutes>, request: Request) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let mut parts = vec![];
    for encoded in path.trim_start_matches('/').split('/') {
        let malformed = encoded.as_bytes().iter().enumerate().any(|(i, b)| {
            *b == b'%'
                && (encoded
                    .as_bytes()
                    .get(i + 1)
                    .is_none_or(|b| !b.is_ascii_hexdigit())
                    || encoded
                        .as_bytes()
                        .get(i + 2)
                        .is_none_or(|b| !b.is_ascii_hexdigit()))
        });
        match percent_encoding::percent_decode_str(encoded).decode_utf8() {
            Ok(s) if !malformed => parts.push(s.into_owned()),
            _ => {
                return response(
                    400,
                    json!({"error":"Bad Request","code":"FST_ERR_BAD_URL","message":format!("'{path}' is not a valid url component"),"statusCode":400}),
                );
            }
        }
    }
    let headers = request.headers().clone();
    let body = match auth::parse_body_for_method(&method, request.into_body(), &headers).await {
        Ok(v) => v,
        Err(e) => return *e,
    };
    // This registrar's legacy trust endpoint contains no state. The enclosing
    // server retains its independent authentication/origin policy.
    if path == "/api/trust" {
        return response(
            200,
            json!({"message":"Use GET /api/trust/levels for trust data"}),
        );
    }
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let private_read = matches!(method, Method::GET | Method::HEAD)
        && match parts.as_slice() {
            [api, consent, _] => api == "api" && consent == "consent",
            [api, consent, pending, _] => {
                api == "api" && consent == "consent" && pending == "pending"
            }
            [api, consent, pending, _, action] => {
                api == "api"
                    && consent == "consent"
                    && pending == "pending"
                    && action == "approve-all"
            }
            _ => false,
        };
    let lane = state.lane.clone();
    match lane
        .run(move || state.run(method, parts, user.id, body))
        .await
    {
        Ok(Ok((status, body))) => {
            let mut result = response(status, body);
            if status == 200 && private_read {
                result.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("private, no-store"),
                );
            }
            result
        }
        result => {
            let message = match result {
                Ok(Err(e)) => e,
                Err(e) => e.to_string(),
                _ => unreachable!(),
            };
            response(
                500,
                json!({"statusCode":500,"error":"Internal Server Error","message":message}),
            )
        }
    }
}

#[cfg(test)]
mod owned_snapshot_tests {
    use super::*;
    use crate::security::{
        consent_manager::{ConsentRequestPolicy, RequestConsent},
        contracts::Risk,
        tool_permissions::{ConsentLevel, PolicySource},
    };
    use std::num::NonZeroU16;

    fn request(session: &str) -> RequestConsent {
        RequestConsent {
            action_id: "action".into(),
            tool_name: "tool".into(),
            summary: "test".into(),
            preview: Default::default(),
            risk: Risk::High,
            policy: ConsentRequestPolicy {
                consent_level: ConsentLevel::Always,
                description: "test".into(),
                known_tool: true,
                source: PolicySource::Profile,
            },
            session_id: session.into(),
            timeout_ms: Some(60_000.0),
        }
    }
    fn lane() -> BlockingLane {
        BlockingLane::new(NonZeroU16::new(2).unwrap())
    }

    #[tokio::test]
    async fn failed_override_enable_does_not_approve_pending_requests() {
        use crate::security::consent_manager::{
            ConsentDecision, ConsentManagerOptions, ConsentPersistence, ConsentRequest,
        };
        struct FailedStore;
        impl ConsentPersistence for FailedStore {
            fn hydrate_session_approve_all(&self) -> Result<Vec<String>, String> {
                Ok(vec![])
            }
            fn persist_session_approve_all(&self, _: &str, _: bool, _: &str) -> Result<(), String> {
                Err("write failed".into())
            }
            fn persist_decision(
                &self,
                _: &ConsentRequest,
                _: &ConsentDecision,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        let manager = ConsentManager::new(ConsentManagerOptions {
            store: Some(Arc::new(FailedStore)),
            ..ConsentManagerOptions::default()
        });
        let handle = manager.request_consent(request("alice")).unwrap();
        let audit_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = audit_count.clone();
        let routes = ConsentRoutes {
            auth: AuthState::new(
                rusqlite::Connection::open_in_memory().unwrap(),
                "consent-http-fixture".into(),
            )
            .unwrap(),
            manager: manager.clone(),
            owns_session: Arc::new(|session, user| Ok(session == user)),
            owns_workflow_session: None,
            origin_workflows: None,
            audit: Arc::new(move |_| {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }),
            claim: None,
            scoped_claim: None,
            batch_claim: None,
            reviewed_selection: None,
            on_switch_to_full_access: None,
            lane: lane(),
            active_profile_name: None,
            permissions: vec![],
            available_tools: vec![],
        };
        let parts = vec![
            "api".into(),
            "consent".into(),
            "pending".into(),
            "alice".into(),
            "approve-all".into(),
        ];
        assert_eq!(
            routes
                .run(Method::POST, parts, "alice".into(), json!({}))
                .unwrap_err(),
            "write failed"
        );
        assert!(!manager.is_approve_all_enabled_for_session("alice"));
        assert_eq!(
            manager.get_request(&handle.id).unwrap().snapshot().status,
            ConsentStatus::Pending
        );
        assert_eq!(audit_count.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    // Diagnostic of the current opt-in route, not an acceptance test: the
    // callback returns its old observation after revocation has occurred.
    #[tokio::test]
    async fn ownership_observation_can_expire_before_route_mutation() {
        use std::sync::atomic::{AtomicBool, Ordering};
        for action in ["approve", "reject", "approve-all", "session-override"] {
            let manager = ConsentManager::default();
            let mut handle = manager.request_consent(request("alice")).unwrap();
            let authorized = Arc::new(AtomicBool::new(true));
            let observed = authorized.clone();
            let routes = ConsentRoutes {
                auth: AuthState::new(
                    rusqlite::Connection::open_in_memory().unwrap(),
                    "consent-http-fixture".into(),
                )
                .unwrap(),
                manager: manager.clone(),
                owns_session: Arc::new(move |_, _| Ok(observed.swap(false, Ordering::SeqCst))),
                owns_workflow_session: None,
                origin_workflows: None,
                audit: Arc::new(|_| Ok(())),
                claim: None,
                scoped_claim: None,
                batch_claim: None,
                reviewed_selection: None,
                on_switch_to_full_access: None,
                lane: lane(),
                active_profile_name: None,
                permissions: vec![],
                available_tools: vec![],
            };
            let parts = if action == "session-override" {
                vec![
                    "api".into(),
                    "consent".into(),
                    "pending".into(),
                    "alice".into(),
                    "approve-all".into(),
                ]
            } else {
                vec![
                    "api".into(),
                    "consent".into(),
                    handle.id.clone(),
                    action.into(),
                ]
            };
            let (status, _) = routes
                .run(Method::POST, parts, "alice".into(), json!({}))
                .unwrap();
            assert!(!authorized.load(Ordering::SeqCst));
            assert_eq!(status, 200, "{action}");
            let decision = handle.wait().await.unwrap();
            assert_eq!(decision.approved, action != "reject", "{action}");
            if action == "session-override" {
                assert!(manager.is_approve_all_enabled_for_session("alice"));
            }
        }
    }

    // Diagnostic only: clearing the persistent session override also races revocation.
    #[test]
    fn ownership_observation_can_expire_before_override_clear() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let manager = ConsentManager::default();
        manager.enable_approve_all_for_session("alice").unwrap();
        let authorized = Arc::new(AtomicBool::new(true));
        let observed = authorized.clone();
        let routes = ConsentRoutes {
            auth: AuthState::new(
                rusqlite::Connection::open_in_memory().unwrap(),
                "consent-http-fixture".into(),
            )
            .unwrap(),
            manager: manager.clone(),
            owns_session: Arc::new(move |_, _| Ok(observed.swap(false, Ordering::SeqCst))),
            owns_workflow_session: None,
            origin_workflows: None,
            audit: Arc::new(|_| Ok(())),
            claim: None,
            scoped_claim: None,
            batch_claim: None,
            reviewed_selection: None,
            on_switch_to_full_access: None,
            lane: lane(),
            active_profile_name: None,
            permissions: vec![],
            available_tools: vec![],
        };
        let parts = vec![
            "api".into(),
            "consent".into(),
            "pending".into(),
            "alice".into(),
            "approve-all".into(),
        ];
        let (status, _) = routes
            .run(Method::DELETE, parts, "alice".into(), json!({}))
            .unwrap();
        assert!(!authorized.load(Ordering::SeqCst));
        assert_eq!(status, 200);
        assert!(!manager.is_approve_all_enabled_for_session("alice"));
    }

    #[tokio::test]
    async fn ws_decision_requires_ownership_and_records_audit() {
        use crate::ws::WsConsentControl;
        let manager = ConsentManager::default();
        let mut approved = manager.request_consent(request("alice")).unwrap();
        let mut rejected = manager.request_consent(request("alice")).unwrap();
        let audits = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = audits.clone();
        let routes = ConsentRoutes {
            auth: AuthState::new(
                rusqlite::Connection::open_in_memory().unwrap(),
                "consent-ws-fixture".into(),
            )
            .unwrap(),
            manager: manager.clone(),
            owns_session: Arc::new(|session, user| Ok(session == user)),
            owns_workflow_session: None,
            origin_workflows: None,
            audit: Arc::new(move |event| {
                sink.lock().unwrap().push(event);
                Ok(())
            }),
            claim: None,
            scoped_claim: None,
            batch_claim: None,
            reviewed_selection: None,
            on_switch_to_full_access: None,
            lane: lane(),
            active_profile_name: None,
            permissions: vec![],
            available_tools: vec![],
        };
        assert!(!routes.decide("mallory", &approved.id, true, None).unwrap());
        assert!(!routes.decide("alice", "missing", true, None).unwrap());
        assert!(audits.lock().unwrap().is_empty());
        assert!(routes.decide("alice", &approved.id, true, None).unwrap());
        assert!(
            routes
                .decide("alice", &rejected.id, false, Some("no".into()))
                .unwrap()
        );
        assert!(!routes.decide("alice", &approved.id, false, None).unwrap());
        let approved = approved.wait().await.unwrap();
        let rejected = rejected.wait().await.unwrap();
        assert!(approved.approved && !rejected.approved);
        assert_eq!(audits.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn owned_snapshot_isolated_and_reconnect_observes_changes() {
        let manager = ConsentManager::default();
        let alice = manager.request_consent(request("alice")).unwrap();
        let bob = manager.request_consent(request("bob")).unwrap();
        let owns: ConsentOwnership = Arc::new(|session, user| Ok(session == user));
        let (snapshot, mut changes) =
            subscribe_owned_pending(manager.clone(), owns.clone(), "alice".into(), lane())
                .await
                .unwrap();
        assert_eq!(
            snapshot,
            vec![json!({"id": alice.id, "sessionId": "alice"})]
        );
        manager.approve(&alice.id, None, None).unwrap();
        assert!(changes.try_recv().is_ok());
        let (snapshot, _) = subscribe_owned_pending(manager.clone(), owns, "alice".into(), lane())
            .await
            .unwrap();
        assert!(snapshot.is_empty());
        assert!(manager.get_request(&bob.id).is_some());
    }

    #[tokio::test]
    async fn refresh_works_at_subscription_limit_and_rechecks_ownership() {
        let manager = ConsentManager::default();
        let request = manager.request_consent(request("alice")).unwrap();
        let receivers: Vec<_> = (0..128)
            .map(|_| manager.try_subscribe_pending_changes().unwrap().1)
            .collect();
        assert!(manager.try_subscribe_pending_changes().is_err());
        let owns: ConsentOwnership = Arc::new(|session, user| Ok(session == user));
        let snapshot = refresh_owned_pending(manager.clone(), owns.clone(), "alice".into(), lane())
            .await
            .unwrap();
        assert_eq!(
            snapshot,
            vec![json!({"id": request.id, "sessionId": "alice"})]
        );
        let revoked: ConsentOwnership = Arc::new(|_, _| Ok(false));
        assert!(
            refresh_owned_pending(manager.clone(), revoked, "alice".into(), lane())
                .await
                .unwrap()
                .is_empty()
        );
        let failure: ConsentOwnership = Arc::new(|_, _| Err("lookup failed".into()));
        assert!(
            refresh_owned_pending(manager, failure, "alice".into(), lane())
                .await
                .is_err()
        );
        drop(receivers);
    }

    #[tokio::test]
    async fn live_events_recheck_ownership_and_fail_closed() {
        let manager = ConsentManager::default();
        let (_, mut changes) = manager.try_subscribe_pending_changes().unwrap();
        let handle = manager.request_consent(request("alice")).unwrap();
        let required = changes.try_recv().unwrap();
        let owns: ConsentOwnership = Arc::new(|session, user| Ok(session == user));
        let event = filter_owned_event(
            manager.clone(),
            required.clone(),
            owns.clone(),
            "alice".into(),
            lane(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(event["type"], "consent.required");
        assert_eq!(event["payload"]["id"], handle.id);
        let ConsentQueueEvent::Required(original) = &required else {
            panic!("expected required event")
        };
        let mut altered = (**original).clone();
        altered.summary = "misleading consent prompt".into();
        let forged = ConsentQueueEvent::Required(Arc::new(altered));
        assert!(
            filter_owned_event(
                manager.clone(),
                forged,
                owns.clone(),
                "alice".into(),
                lane()
            )
            .await
            .is_err()
        );
        manager.approve(&handle.id, None, None).unwrap();
        let resolved = changes.try_recv().unwrap();
        assert!(
            filter_owned_event(
                manager.clone(),
                required.clone(),
                owns.clone(),
                "alice".into(),
                lane()
            )
            .await
            .is_err()
        );
        assert!(
            filter_owned_event(manager.clone(), required, owns, "bob".into(), lane())
                .await
                .unwrap()
                .is_none()
        );
        let revoked: ConsentOwnership = Arc::new(|_, _| Ok(false));
        assert!(
            filter_owned_event(
                manager.clone(),
                resolved.clone(),
                revoked,
                "alice".into(),
                lane()
            )
            .await
            .unwrap()
            .is_none()
        );
        let failure: ConsentOwnership = Arc::new(|_, _| Err("lookup failed".into()));
        assert!(
            filter_owned_event(manager.clone(), resolved, failure, "alice".into(), lane())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn observed_recovery_rechecks_ownership_and_fails_closed() {
        let manager = ConsentManager::default();
        let alice = manager.request_consent(request("alice")).unwrap();
        let bob = manager.request_consent(request("bob")).unwrap();
        manager.approve(&alice.id, None, None).unwrap();
        let owns: ConsentOwnership = Arc::new(|session, user| Ok(session == user));
        let ids = vec![alice.id.clone(), bob.id.clone()];
        let result = reconcile_owned_observed(
            manager.clone(),
            owns.clone(),
            "alice".into(),
            ids.clone(),
            lane(),
        )
        .await
        .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0]["type"], "consent.resolved");
        assert_eq!(result[0]["payload"]["requestId"], alice.id);
        let revoked: ConsentOwnership = Arc::new(|_, _| Ok(false));
        assert!(
            reconcile_owned_observed(
                manager.clone(),
                revoked,
                "alice".into(),
                ids.clone(),
                lane()
            )
            .await
            .unwrap()
            .is_empty()
        );
        let failure: ConsentOwnership = Arc::new(|_, _| Err("lookup failed".into()));
        assert!(
            reconcile_owned_observed(manager.clone(), failure, "alice".into(), ids, lane())
                .await
                .is_err()
        );
        assert!(
            reconcile_owned_observed(
                manager.clone(),
                owns.clone(),
                "alice".into(),
                vec!["unknown".into()],
                lane()
            )
            .await
            .is_err()
        );
        assert!(
            reconcile_owned_observed(manager, owns, " ".into(), vec![], lane())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn recovery_signal_is_not_sent_as_an_unknown_wire_event() {
        let owns: ConsentOwnership = Arc::new(|_, _| Ok(true));
        let result = filter_owned_event(
            ConsentManager::default(),
            ConsentQueueEvent::SnapshotRequired,
            owns,
            "alice".into(),
            lane(),
        )
        .await;
        assert_eq!(result.unwrap_err(), "consent event recovery required");
    }

    #[tokio::test]
    async fn owned_snapshot_fails_closed_on_lookup_error_and_empty_user() {
        let manager = ConsentManager::default();
        manager.request_consent(request("alice")).unwrap();
        let owns: ConsentOwnership = Arc::new(|_, _| Err("lookup failed".into()));
        assert!(
            subscribe_owned_pending(manager.clone(), owns.clone(), "alice".into(), lane())
                .await
                .is_err()
        );
        assert!(
            subscribe_owned_pending(manager, owns, " ".into(), lane())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn approve_all_with_switch_to_full_access_runs_before_resolving_and_audits_reason() {
        let manager = ConsentManager::default();
        let mut req1 = manager.request_consent(request("alice")).unwrap();
        let mut req2 = manager.request_consent(request("alice")).unwrap();
        let audits = Arc::new(std::sync::Mutex::new(Vec::new()));
        let audit_sink = audits.clone();
        let events = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let switch_events = events.clone();
        let switch_manager = manager.clone();
        let req1_id = req1.id.clone();
        let routes = ConsentRoutes {
            auth: AuthState::new(
                rusqlite::Connection::open_in_memory().unwrap(),
                "consent-switch-fixture".into(),
            )
            .unwrap(),
            manager: manager.clone(),
            owns_session: Arc::new(|session, user| Ok(session == user)),
            owns_workflow_session: None,
            origin_workflows: None,
            audit: Arc::new(move |event| {
                audit_sink.lock().unwrap().push(event);
                Ok(())
            }),
            claim: None,
            scoped_claim: None,
            batch_claim: None,
            reviewed_selection: None,
            on_switch_to_full_access: Some(Arc::new(move |user, session| {
                let status = switch_manager
                    .get_request(&req1_id)
                    .unwrap()
                    .snapshot()
                    .status;
                assert_eq!(
                    status,
                    ConsentStatus::Pending,
                    "switchToFullAccess must run before resolving pending consents"
                );
                switch_events
                    .lock()
                    .unwrap()
                    .push(format!("{user}:{session}"));
                Ok(())
            })),
            lane: lane(),
            active_profile_name: None,
            permissions: vec![],
            available_tools: vec![],
        };

        // Non-owner is rejected before switchToFullAccess can run.
        let (status, _) = routes
            .run(
                Method::POST,
                vec![
                    "api".into(),
                    "consent".into(),
                    req1.id.clone(),
                    "approve-all".into(),
                ],
                "mallory".into(),
                json!({"switchToFullAccess": true}),
            )
            .unwrap();
        assert_eq!(status, 404);
        assert!(events.lock().unwrap().is_empty());

        // Owner with switchToFullAccess: true switches first, then approves all pending with
        // the full-access audit reason.
        let (status, body) = routes
            .run(
                Method::POST,
                vec![
                    "api".into(),
                    "consent".into(),
                    req1.id.clone(),
                    "approve-all".into(),
                ],
                "alice".into(),
                json!({"switchToFullAccess": true}),
            )
            .unwrap();
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["approvedCount"], 2);
        assert_eq!(*events.lock().unwrap(), vec!["alice:alice".to_string()]);
        assert!(req1.wait().await.unwrap().approved);
        assert!(req2.wait().await.unwrap().approved);
        let recorded = audits.lock().unwrap().clone();
        assert_eq!(recorded.len(), 2);
        for entry in recorded {
            assert_eq!(entry["inputs"]["reason"], "consent.approve-all.full-access");
            assert_eq!(entry["inputs"]["bulk"], true);
        }

        // Individual-approval requests return 409 without invoking switchToFullAccess.
        let individual = manager
            .request_individual_consent(request("alice"))
            .unwrap();
        let (status, body) = routes
            .run(
                Method::POST,
                vec![
                    "api".into(),
                    "consent".into(),
                    individual.id.clone(),
                    "approve-all".into(),
                ],
                "alice".into(),
                json!({"switchToFullAccess": true}),
            )
            .unwrap();
        assert_eq!(status, 409, "{body}");
        assert_eq!(events.lock().unwrap().len(), 1);

        // Omitting switchToFullAccess uses the notification reason and does not switch mode.
        let mut req3 = manager.request_consent(request("alice")).unwrap();
        let (status, body) = routes
            .run(
                Method::POST,
                vec![
                    "api".into(),
                    "consent".into(),
                    req3.id.clone(),
                    "approve-all".into(),
                ],
                "alice".into(),
                json!({}),
            )
            .unwrap();
        assert_eq!(status, 200, "{body}");
        assert!(req3.wait().await.unwrap().approved);
        assert_eq!(events.lock().unwrap().len(), 1);
        assert_eq!(
            audits.lock().unwrap().last().unwrap()["inputs"]["reason"],
            "notification.approve-all"
        );
    }
}
