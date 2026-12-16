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
