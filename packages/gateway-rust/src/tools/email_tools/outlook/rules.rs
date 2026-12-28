//! Outlook inbox rule fields. The same strict schema is used for discovery
//! and execution, with additional checks for bounds and non-empty actions.
use super::{address, fields, importance, object, text};
use serde_json::{Value, json};

fn keywords() -> Value {
    json!({"type":"array","maxItems":25,"items":text(1,255)})
}
fn recipients() -> Value {
    let member = object(
        json!({"address":{"type":"string","format":"email","maxLength":320},"name":text(0,255)}),
        &["address"],
    );
    json!({"type":"array","maxItems":25,"items":object(json!({"emailAddress":member}),&["emailAddress"])})
}
fn predicates() -> Value {
    let mut props = json!({
        "importance":importance(),
        "sensitivity":{"type":"string","enum":["normal","personal","private","confidential"]},
        "messageActionFlag":{"type":"string","enum":[
            "any","call","doNotForward","followUp","fyi","forward","noResponseNecessary",
            "read","reply","replyToAll","review"
        ]},
        "withinSizeRange":{
            "type":"object","minProperties":1,"additionalProperties":false,
            "properties":{
                "minimumSize":{"type":"integer","minimum":0,"maximum":i32::MAX},
                "maximumSize":{"type":"integer","minimum":0,"maximum":i32::MAX}
            }
        }
    });
    fields(
        &mut props,
        &["fromAddresses", "sentToAddresses"],
        recipients(),
    );
    fields(
        &mut props,
        &[
            "bodyContains",
            "bodyOrSubjectContains",
            "categories",
            "headerContains",
            "recipientContains",
            "senderContains",
            "subjectContains",
        ],
        keywords(),
    );
    fields(
        &mut props,
        &[
            "hasAttachments",
            "isApprovalRequest",
            "isAutomaticForward",
            "isAutomaticReply",
            "isEncrypted",
            "isMeetingRequest",
            "isMeetingResponse",
            "isNonDeliveryReport",
            "isPermissionControlled",
            "isReadReceipt",
            "isSigned",
            "isVoicemail",
            "notSentToMe",
            "sentCcMe",
            "sentOnlyToMe",
            "sentToMe",
            "sentToOrCcMe",
        ],
        json!({"type":"boolean"}),
    );
    object(props, &[])
}
fn actions() -> Value {
    let mut props = json!({"assignCategories":keywords(),"markImportance":importance()});
    fields(
        &mut props,
        &["forwardTo", "forwardAsAttachmentTo", "redirectTo"],
        recipients(),
    );
    fields(&mut props, &["copyToFolder", "moveToFolder"], text(1, 2048));
    fields(
        &mut props,
        &[
            "delete",
            "markAsRead",
            "permanentDelete",
            "stopProcessingRules",
        ],
        json!({"type":"boolean"}),
    );
    object(props, &[])
}
pub(super) fn schema(partial: bool) -> Value {
    let keys = if partial {
        &[][..]
    } else {
        &[
            "displayName",
            "sequence",
            "isEnabled",
            "conditions",
            "actions",
        ][..]
    };
    let mut schema = object(
        json!({
            "displayName":text(1,255),
            "sequence":{"type":"integer","minimum":1,"maximum":i32::MAX},
            "isEnabled":{"type":"boolean"},
            "conditions":predicates(),
            "exceptions":predicates(),
            "actions":actions()
        }),
        keys,
    );
    schema["minProperties"] = json!(1);
    schema
}
pub(super) fn validate(rule: &Value) -> Result<(), String> {
    for section in ["conditions", "exceptions", "actions"] {
        let block = &rule[section];
        let bounds = &block["withinSizeRange"];
        if bounds.is_object() && bounds["minimumSize"].is_null() && bounds["maximumSize"].is_null()
        {
            return Err("Provide valid message-size bounds in kilobytes.".into());
        }
        if let (Some(min), Some(max)) = (
            bounds["minimumSize"].as_f64(),
            bounds["maximumSize"].as_f64(),
        ) && min > max
        {
            return Err("Minimum message size exceeds maximum size.".into());
        }
        for key in [
            "fromAddresses",
            "sentToAddresses",
            "forwardTo",
            "forwardAsAttachmentTo",
            "redirectTo",
        ] {
            for recipient in block[key].as_array().into_iter().flatten() {
                let email = recipient["emailAddress"]["address"]
                    .as_str()
                    .ok_or("Missing rule recipient")?;
                if address(email)? != email {
                    return Err("Invalid email address".into());
                }
            }
        }
    }
    if let Some(fields) = rule["actions"].as_object()
        && !fields.values().any(|v| match v {
            Value::Bool(v) => *v,
            Value::Array(v) => !v.is_empty(),
            Value::String(v) => !v.is_empty(),
            _ => false,
        })
    {
        return Err("Specify at least one action for incoming messages.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Mirrors packages/gateway/src/tools/outlook-rules-schema.ts (zod):
    // strict objects, keyword bounds, recipient caps, size-range refine.
    #[test]
    fn schema_bounds_match_the_reference_validator() {
        let full = schema(false);
        assert_eq!(full["type"], "object");
        assert_eq!(full["additionalProperties"], false);
        assert_eq!(full["minProperties"], 1);
        assert_eq!(
            full["required"],
            json!([
                "displayName",
                "sequence",
                "isEnabled",
                "conditions",
                "actions"
            ])
        );
        assert_eq!(full["properties"]["displayName"]["maxLength"], 255);
        assert_eq!(full["properties"]["displayName"]["minLength"], 1);
        assert_eq!(full["properties"]["sequence"]["minimum"], 1);
        assert_eq!(full["properties"]["sequence"]["maximum"], i32::MAX);

        let partial = schema(true);
        assert!(partial.get("required").is_none());
        assert_eq!(partial["minProperties"], 1);

        let predicates = &full["properties"]["conditions"]["properties"];
        assert_eq!(
            predicates["sensitivity"]["enum"],
            json!(["normal", "personal", "private", "confidential"])
        );
        assert!(
            predicates["messageActionFlag"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "replyToAll")
        );
        let keywords = &predicates["subjectContains"];
        assert_eq!(keywords["maxItems"], 25);
        assert_eq!(keywords["items"]["minLength"], 1);
        assert_eq!(keywords["items"]["maxLength"], 255);
        let recipients = &predicates["fromAddresses"];
        assert_eq!(recipients["maxItems"], 25);
        assert_eq!(
            recipients["items"]["properties"]["emailAddress"]["required"],
            json!(["address"])
        );
        assert_eq!(
            recipients["items"]["properties"]["emailAddress"]["properties"]["address"]["maxLength"],
            320
        );
        let range = &predicates["withinSizeRange"];
        assert_eq!(range["minProperties"], 1);
        assert_eq!(range["additionalProperties"], false);
        assert_eq!(range["properties"]["minimumSize"]["maximum"], i32::MAX);
        assert_eq!(range["properties"]["minimumSize"]["minimum"], 0);

        let actions = &full["properties"]["actions"]["properties"];
        assert_eq!(actions["copyToFolder"]["maxLength"], 2048);
        assert_eq!(actions["moveToFolder"]["minLength"], 1);
        assert_eq!(actions["assignCategories"]["maxItems"], 25);
    }

    #[test]
    fn validate_rejects_the_reference_invalid_cases() {
        let valid = json!({
            "displayName": "Focus",
            "sequence": 1,
            "isEnabled": true,
            "conditions": {
                "subjectContains": ["invoice"],
                "withinSizeRange": {"minimumSize": 1, "maximumSize": 10},
                "fromAddresses": [{"emailAddress": {"address": "a@example.com", "name": "A"}}]
            },
            "actions": {"markAsRead": true, "forwardTo": [{"emailAddress": {"address": "b@example.com"}}]}
        });
        assert!(validate(&valid).is_ok());

        // Size-range refine: empty bounds and inverted bounds both reject.
        let mut rule = valid.clone();
        rule["conditions"]["withinSizeRange"] = json!({});
        assert_eq!(
            validate(&rule),
            Err("Provide valid message-size bounds in kilobytes.".to_string())
        );
        rule["conditions"]["withinSizeRange"] = json!({"minimumSize": 10, "maximumSize": 1});
        assert_eq!(
            validate(&rule),
            Err("Minimum message size exceeds maximum size.".to_string())
        );

        // At least one effective action (false/empty do not count).
        let mut rule = valid.clone();
        rule["actions"] = json!({});
        assert_eq!(
            validate(&rule),
            Err("Specify at least one action for incoming messages.".to_string())
        );
        rule["actions"] = json!({"delete": false, "assignCategories": []});
        assert!(validate(&rule).is_err());

        // Recipient validation: missing address and invalid email reject.
        let mut rule = valid.clone();
        rule["conditions"]["fromAddresses"] = json!([{"emailAddress": {"name": "NoAddr"}}]);
        assert_eq!(validate(&rule), Err("Missing rule recipient".to_string()));
        rule["actions"] = json!({"forwardTo": [{"emailAddress": {"address": "not-an-email"}}]});
        assert!(validate(&rule).is_err());
    }
}
