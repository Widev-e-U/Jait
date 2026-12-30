//! Threads answer the provider protocol inside the admitted scope. They never
//! construct a Chat approval, issue a decision ID or wait on a consent channel.
use super::{AcpCallback, TransportError, one_time_permission_outcome, parse_permission_callback};
use crate::tools::tool_names::{parse_jait_mcp_tool_reference, read_jait_mcp_tool_wrapper};
use serde_json::{Value, json};

pub(crate) type ThreadDispatch = Box<dyn Fn(&str, &str) -> bool + Send + Sync>;

pub(crate) enum ThreadScope {
    FullAccess,
    Restricted(Option<ThreadDispatch>),
}

fn active(call: &Value) -> bool {
    matches!(
        call["status"].as_str(),
        None | Some("pending" | "in_progress")
    )
}

// Only provider tool identity can establish a Jait call. In particular a command
// containing a tool name or a server/tool pair in its arguments cannot do so.
fn identity(call: &Value) -> Option<(&'static str, &str)> {
    if let Some(name) = call["name"].as_str().filter(|v| !v.is_empty()) {
        return parse_jait_mcp_tool_reference(name);
    }
    let title = call["title"].as_str()?;
    if title == "mcp" {
        return read_jait_mcp_tool_wrapper(call["rawInput"].as_object()?);
    }
    parse_jait_mcp_tool_reference(title)
}

impl ThreadScope {
    fn permits(&self, call: &Value, previous: Option<&Value>) -> bool {
        if !active(call) || previous.is_some_and(|p| !active(p)) {
            return false;
        }
        let dispatch = match self {
            Self::FullAccess => return true,
            Self::Restricted(None) => return false,
            Self::Restricted(Some(dispatch)) => dispatch,
        };
        let prior = previous.and_then(identity);
        let direct = identity(call);
        // ACP permission requests are partial ToolCallUpdates. A provider can
        // supply just the ID or replace the display title with a short label.
        // Never resolve an explicit different tool against a prior identity.
        if let (Some(a), Some(b)) = (direct, prior)
            && a != b
        {
            return false;
        }
        if direct.is_none() && call["name"].as_str().is_some_and(|name| !name.is_empty()) {
            return false;
        }
        let Some((server, name)) = direct.or(prior) else {
            return false;
        };
        if direct.is_none() {
            if let Some(title) = call["title"].as_str().filter(|s| !s.is_empty())
                && title != name
                && title != crate::tools::tool_names::decode_legacy_jait_mcp_tool_name(name)
            {
                return false;
            }
            if let Some(input) = call.get("rawInput").filter(|input| !input.is_null())
                && previous.and_then(|p| p.get("rawInput")) != Some(input)
            {
                return false;
            }
        }
        dispatch(server, name)
    }

    pub(super) async fn reply_in_order(
        &self,
        call: AcpCallback,
        mapped: u64,
        session: &str,
        mapper: &super::SessionUpdateMapper,
    ) -> Result<(), String> {
        if call.after_updates != mapped {
            return Err("Out-of-order Thread callback".into());
        }
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            self.respond(call, session, Some(mapper)),
        )
        .await
        .map_err(|_| "ACP callback reply timed out".to_string())?
        .map_err(|error| error.to_string())
    }

    pub(crate) async fn respond(
        &self,
        callback: AcpCallback,
        session: &str,
        calls: Option<&super::SessionUpdateMapper>,
    ) -> Result<(), TransportError> {
        let request = match parse_permission_callback(&callback.method, &callback.params, session) {
            Ok(request) => request,
            Err(error) => return callback.respond(Err(error)).await,
        };
        let previous = request.tool_call["toolCallId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .and_then(|id| calls?.tool_calls.get(id));
        let allowed = self.permits(&request.tool_call, previous);
        let outcome = one_time_permission_outcome(&request, allowed);
        // A provider offering only persistent choices gets cancellation.
        callback.respond(Ok(json!({"outcome":outcome}))).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_scope_does_not_infer_gateway_access_from_native_arguments() {
        let scope = ThreadScope::Restricted(Some(Box::new(|server, name| {
            server == "jait_core" && name == "team_chat"
        })));
        assert!(scope.permits(&json!({"title":"mcp__jait_core__team_chat"}), None));
        assert!(scope.permits(
            &json!({"title":"mcp","rawInput":{"server":"jait_core","tool":"team_chat"}}),
            None
        ));
        for call in [
            json!({"title":"team.chat"}),
            json!({"title":"bash","rawInput":{"server":"jait_core","tool":"team_chat"}}),
            json!({"name":"execute","title":"mcp__jait_core__team_chat"}),
            json!({"title":"mcp__foreign__team_chat"}),
            json!({"title":"mcp__jait_core__team_chat","status":"failed"}),
        ] {
            assert!(!scope.permits(&call, None), "{call}");
        }
        let prior = json!({"title":"mcp__jait_core__team_chat","status":"pending"});
        assert!(scope.permits(&json!({}), Some(&prior)));
        assert!(scope.permits(&json!({"title":"team.chat"}), Some(&prior)));
        assert!(!scope.permits(&json!({"name":"bash"}), Some(&prior)));
        assert!(!scope.permits(&json!({"title":"execute"}), Some(&prior)));
        assert!(!scope.permits(&json!({"rawInput":{"command":"id"}}), Some(&prior)));
        assert!(!scope.permits(
            &json!({"title":"mcp__jait_core__tools_search"}),
            Some(&prior)
        ));
        assert!(!ThreadScope::Restricted(None).permits(&prior, None));
    }
}
