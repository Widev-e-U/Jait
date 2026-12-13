//! Validation and published input shape for the Outlook inbox-rule tools.
use serde_json::{Map, Value, json};

#[derive(Clone, Copy)]
enum Field {
    Boolean,
    Text {
        max: usize,
        trim: bool,
        nonempty: bool,
    },
    Integer {
        min: i64,
    },
    Choice(&'static [&'static str]),
    Email,
    Object(&'static [(&'static str, Field)], &'static [&'static str]),
    List(&'static Field),
    SizeRange,
    Actions,
}
use Field::*;

const LABEL: Field = Text {
    max: 255,
    trim: true,
    nonempty: true,
};
const NAME: Field = Text {
    max: 255,
    trim: false,
    nonempty: false,
};
const FOLDER: Field = Text {
    max: 2048,
    trim: false,
    nonempty: true,
};
const IMPORTANCE: Field = Choice(&["low", "normal", "high"]);
const KEYWORDS: Field = List(&LABEL);
const RECIPIENTS: Field = List(&Object(
    &[(
        "emailAddress",
        Object(&[("address", Email), ("name", NAME)], &["address"]),
    )],
    &["emailAddress"],
));
const SIZE_FIELDS: &[(&str, Field)] = &[
    ("minimumSize", Integer { min: 0 }),
    ("maximumSize", Integer { min: 0 }),
];
const PREDICATE_FIELDS: &[(&str, Field)] = &[
    ("bodyContains", KEYWORDS),
    ("bodyOrSubjectContains", KEYWORDS),
    ("categories", KEYWORDS),
    ("fromAddresses", RECIPIENTS),
    ("hasAttachments", Boolean),
    ("headerContains", KEYWORDS),
    ("importance", IMPORTANCE),
    ("isApprovalRequest", Boolean),
    ("isAutomaticForward", Boolean),
    ("isAutomaticReply", Boolean),
    ("isEncrypted", Boolean),
    ("isMeetingRequest", Boolean),
    ("isMeetingResponse", Boolean),
    ("isNonDeliveryReport", Boolean),
    ("isPermissionControlled", Boolean),
    ("isReadReceipt", Boolean),
    ("isSigned", Boolean),
    ("isVoicemail", Boolean),
    (
        "messageActionFlag",
        Choice(&[
            "any",
            "call",
            "doNotForward",
            "followUp",
            "fyi",
            "forward",
            "noResponseNecessary",
            "read",
            "reply",
            "replyToAll",
            "review",
        ]),
    ),
    ("notSentToMe", Boolean),
    ("recipientContains", KEYWORDS),
    ("senderContains", KEYWORDS),
    (
        "sensitivity",
        Choice(&["normal", "personal", "private", "confidential"]),
    ),
    ("sentCcMe", Boolean),
    ("sentOnlyToMe", Boolean),
    ("sentToAddresses", RECIPIENTS),
    ("sentToMe", Boolean),
    ("sentToOrCcMe", Boolean),
    ("subjectContains", KEYWORDS),
    ("withinSizeRange", SizeRange),
];
const ACTION_FIELDS: &[(&str, Field)] = &[
    ("assignCategories", KEYWORDS),
    ("copyToFolder", FOLDER),
    ("delete", Boolean),
    ("forwardAsAttachmentTo", RECIPIENTS),
    ("forwardTo", RECIPIENTS),
    ("markAsRead", Boolean),
    ("markImportance", IMPORTANCE),
    ("moveToFolder", FOLDER),
    ("permanentDelete", Boolean),
    ("redirectTo", RECIPIENTS),
    ("stopProcessingRules", Boolean),
];
const RULE_FIELDS: &[(&str, Field)] = &[
    ("displayName", LABEL),
    ("sequence", Integer { min: 1 }),
    ("isEnabled", Boolean),
    ("conditions", Object(PREDICATE_FIELDS, &[])),
    ("exceptions", Object(PREDICATE_FIELDS, &[])),
    ("actions", Actions),
];
const FULL_RULE: &[&str] = &[
    "displayName",
    "sequence",
    "isEnabled",
    "conditions",
    "actions",
];

pub(super) fn schema(patch: bool) -> Value {
    Object(RULE_FIELDS, if patch { &[] } else { FULL_RULE }).schema()
}

pub(super) fn normalize(value: &Value, patch: bool) -> Result<Value, String> {
    let root = if patch { "patch" } else { "rule" };
    if patch && value.as_object().is_some_and(Map::is_empty) {
        return Err("patch: Provide at least one rule field to update.".into());
    }
    Object(RULE_FIELDS, if patch { &[] } else { FULL_RULE }).parse(value, root)
}

impl Field {
    fn schema(self) -> Value {
        match self {
            Boolean => json!({"type":"boolean"}),
            Text { max, nonempty, .. } => {
                json!({"type":"string","minLength":usize::from(nonempty),"maxLength":max})
            }
            Integer { min } => json!({"type":"integer","minimum":min,"maximum":i32::MAX}),
            Choice(options) => json!({"type":"string","enum":options}),
            Email => json!({"type":"string","format":"email"}),
            List(items) => json!({"type":"array","maxItems":25,"items":items.schema()}),
            Object(fields, required) => {
                let properties = fields
                    .iter()
                    .map(|(key, field)| ((*key).into(), field.schema()))
                    .collect::<Map<_, _>>();
                let mut schema =
                    json!({"type":"object","properties":properties,"additionalProperties":false});
                if !required.is_empty() {
                    schema["required"] = json!(required);
                }
                schema
            }
            SizeRange => Object(SIZE_FIELDS, &[]).schema(),
            Actions => Object(ACTION_FIELDS, &[]).schema(),
        }
    }

    fn parse(self, value: &Value, path: &str) -> Result<Value, String> {
        let invalid = |message| format!("{path}: {message}");
        match self {
            Boolean => value
                .as_bool()
                .map(Value::Bool)
                .ok_or_else(|| invalid("Expected a boolean")),
            Text {
                max,
                trim,
                nonempty,
            } => {
                let text = value.as_str().ok_or_else(|| invalid("Expected a string"))?;
                let text = if trim {
                    crate::text::js_trim(text)
                } else {
                    text
                };
                if (nonempty && text.is_empty()) || text.encode_utf16().count() > max {
                    return Err(invalid("Invalid string length"));
                }
                Ok(json!(text))
            }
            Integer { min } => {
                let number = value
                    .as_f64()
                    .filter(|n| n.fract() == 0.0 && *n >= min as f64 && *n <= f64::from(i32::MAX))
                    .ok_or_else(|| invalid("Expected an integer within range"))?;
                Ok(json!(number as i32))
            }
            Choice(choices) => value
                .as_str()
                .filter(|choice| choices.contains(choice))
                .map(|choice| json!(choice))
                .ok_or_else(|| invalid("Invalid option")),
            Email => value
                .as_str()
                .filter(|address| email_address(address))
                .map(|address| json!(address))
                .ok_or_else(|| invalid("Invalid email address")),
            List(items) => value
                .as_array()
                .filter(|items| items.len() <= 25)
                .ok_or_else(|| invalid("Expected an array of up to 25 items"))?
                .iter()
                .enumerate()
                .map(|(index, item)| items.parse(item, &format!("{path}.{index}")))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Object(fields, required) => {
                let values = value
                    .as_object()
                    .ok_or_else(|| invalid("Expected an object"))?;
                for key in required {
                    if !values.contains_key(*key) {
                        return Err(format!("{path}.{key}: Required"));
                    }
                }
                values
                    .iter()
                    .map(|(key, value)| {
                        let nested = format!("{path}.{key}");
                        let (_, field) = fields
                            .iter()
                            .find(|(name, _)| *name == key)
                            .ok_or_else(|| format!("{nested}: Unrecognized key"))?;
                        Ok((key.clone(), field.parse(value, &nested)?))
                    })
                    .collect::<Result<Map<_, _>, _>>()
                    .map(Value::Object)
            }
            SizeRange => {
                let parsed = Object(SIZE_FIELDS, &[]).parse(value, path)?;
                match (
                    parsed["minimumSize"].as_i64(),
                    parsed["maximumSize"].as_i64(),
                ) {
                    (None, None) => Err(invalid("Provide valid message-size bounds in kilobytes.")),
                    (Some(min), Some(max)) if min > max => {
                        Err(invalid("Provide valid message-size bounds in kilobytes."))
                    }
                    _ => Ok(parsed),
                }
            }
            Actions => {
                let parsed = Object(ACTION_FIELDS, &[]).parse(value, path)?;
                if parsed.as_object().is_some_and(|fields| {
                    fields.values().any(|action| match action {
                        Value::Array(values) => !values.is_empty(),
                        Value::Bool(enabled) => *enabled,
                        Value::String(value) => !value.is_empty(),
                        _ => false,
                    })
                }) {
                    Ok(parsed)
                } else {
                    Err(invalid(
                        "Specify at least one action for incoming messages.",
                    ))
                }
            }
        }
    }
}

fn email_address(value: &str) -> bool {
    static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"^[a-zA-Z0-9_'+.\-]*[a-zA-Z0-9_+\-]@(?:[a-zA-Z0-9][a-zA-Z0-9\-]*\.)+[a-zA-Z]{2,}$",
        )
        .expect("valid email pattern")
    });
    !value.starts_with('.') && !value.contains("..") && PATTERN.is_match(value)
}
