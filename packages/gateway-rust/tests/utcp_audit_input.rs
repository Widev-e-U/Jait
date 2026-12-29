use std::{cell::RefCell, rc::Rc};

use jait_gateway::tools::{
    registry::{AuditPort, RegistryContext, RegistryResult, ToolRegistry},
    validate::ToolInput,
};
use serde_json::{Value, json};

#[tokio::test]
async fn utcp_audit_redacts_compact_proxy_authorization_without_changing_execution() {
    let original = json!({"nested": [
        {
            "proxyauthorization": "fixture",
            "PROXYAUTHORIZATION": "fixture",
            "proxyAuthorization": "fixture"
        },
        {"headers": [{"X-Custom-Auth": "fixture", "X-Token-Id": "identifier"}], "jobId": "job"}
    ]});
    let expected_execution = original.clone();
    let mut registry = ToolRegistry::new(Rc::new(|| "fixture-id".into()));
    registry.register(
        json!({
            "name": "utcp.audit_fixture",
            "source": "utcp",
            "parameters": {"type": "object", "properties": {"nested": {"type": "array"}}}
        }),
        Rc::new(move |_, input, _| {
            assert_eq!(input.value(), expected_execution);
            Box::pin(async {
                Ok(RegistryResult {
                    ok: json!(true),
                    message: "done".into(),
                    data: None,
                    change_fields: None,
                })
            })
        }),
    );
    let records = Rc::new(RefCell::new(Vec::<Value>::new()));
    let recorded = Rc::clone(&records);
    let audit: AuditPort = Rc::new(move |line| {
        recorded
            .borrow_mut()
            .push(serde_json::from_str(line).unwrap());
        Ok(())
    });
    let context = RegistryContext {
        fields: json!({}),
        capabilities: (),
    };
    let mut input = ToolInput::new(&original);
    let result = registry
        .execute("utcp.audit_fixture", &mut input, &context, Some(&audit))
        .await
        .unwrap();
    assert_eq!(result.ok, true);
    assert_eq!(input.value(), original);
    let records = records.borrow();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["actionType"], "tool.execute");
    assert_eq!(records[1]["actionType"], "tool.result");
    let expected_audit = json!({"nested": [
        {
            "proxyauthorization": "[redacted]",
            "PROXYAUTHORIZATION": "[redacted]",
            "proxyAuthorization": "[redacted]"
        },
        {"headers": [{"X-Custom-Auth": "[redacted]", "X-Token-Id": "identifier"}], "jobId": "job"}
    ]});
    for record in records.iter() {
        assert_eq!(record["inputs"], expected_audit);
    }
}
