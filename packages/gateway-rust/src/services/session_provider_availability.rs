//! Compatibility of an existing chat provider with its next project location.
use serde_json::Value;

pub fn project_supports_provider(
    provider: &str,
    node: Option<&str>,
    registered: Option<&Value>,
    filesystem_nodes: &[Value],
) -> bool {
    if provider == "jait" {
        return true;
    }
    let execution_node = registered
        .and_then(|entry| entry["executionNodeId"].as_str())
        .filter(|id| !id.is_empty());
    let available = registered.and_then(|entry| entry["available"].as_bool());
    let Some(node) = node.filter(|id| !id.is_empty() && *id != "gateway") else {
        return available == Some(true) && execution_node.is_none_or(|id| id == "gateway");
    };
    if available == Some(false) || execution_node.is_some_and(|id| id != node) {
        return false;
    }
    let provider_type = registered
        .and_then(|entry| entry["providerType"].as_str())
        .unwrap_or(provider);
    filesystem_nodes
        .iter()
        .find(|entry| entry["id"] == node)
        .and_then(|entry| entry["providers"].as_array())
        .is_some_and(|providers| providers.iter().any(|entry| entry == provider_type))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remote_provider_requires_matching_capability_on_the_project_device() {
        let registered = json!({
            "available": true,
            "executionNodeId": "project-device",
            "providerType": "workspace-cli"
        });
        let mut devices = [
            json!({"id":"other-device","providers":["workspace-cli"]}),
            json!({"id":"project-device","providers":["other-cli"]}),
        ];
        let supports = |devices: &[Value]| {
            project_supports_provider(
                "saved-account",
                Some("project-device"),
                Some(&registered),
                devices,
            )
        };
        assert!(!supports(&[]));
        assert!(!supports(&devices));
        devices[1]["providers"] = json!(["workspace-cli"]);
        assert!(supports(&devices));
    }
}
