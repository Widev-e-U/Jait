//! Bounded declarative project operations. The caller must dispatch each step through consent.
use super::consent_executor::ToolResult;
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) const NAME: &str = "file.batch";
const MAX_STEPS: usize = 4;
const MAX_INPUT_BYTES: usize = 48 * 1024;
const MAX_RESULT_BYTES: usize = 2048;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Batch {
    pub steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Step {
    pub tool: String,
    pub input: Value,
    #[serde(default)]
    status_only: bool,
}

impl Batch {
    pub(crate) fn parse(input: &Value) -> Result<Self, &'static str> {
        let encoded = serde_json::to_vec(input).map_err(|_| "Invalid batch arguments")?;
        if encoded.len() > MAX_INPUT_BYTES {
            return Err("Batch arguments exceed 48 KiB");
        }
        let batch: Self =
            serde_json::from_slice(&encoded).map_err(|_| "Invalid batch arguments")?;
        if !(1..=MAX_STEPS).contains(&batch.steps.len()) {
            return Err("A batch requires between one and four steps");
        }
        for step in &batch.steps {
            if !matches!(
                step.tool.as_str(),
                "file.read" | "file.list" | "file.patch" | "file.write"
            ) || !step.input.is_object()
            {
                return Err("Each step requires an allowed file tool and an input object");
            }
        }
        Ok(batch)
    }
}

impl Step {
    pub(crate) fn report(&self, index: usize, mut result: ToolResult) -> Value {
        if self.status_only {
            result.data = None;
        }
        let output = serde_json::to_vec(&result).unwrap_or_default();
        if output.len() <= MAX_RESULT_BYTES {
            json!({"index": index, "tool": self.tool, "result": result})
        } else {
            json!({"index": index, "tool": self.tool, "result": {
                "ok": result.ok, "message": "Step result exceeds 2 KiB; output omitted",
            }, "outputOmitted": true})
        }
    }
}

pub(crate) fn definition() -> Value {
    json!({
        "name": NAME,
        "description": "Run up to four independent project file operations in order. Each step uses the normal tool policy and consent. The batch stops at the first failure and keeps earlier effects. Set statusOnly to omit a step's data.",
        "category": "filesystem",
        "source": "builtin",
        "risk": "medium",
        "parameters": {
            "type": "object",
            "additionalProperties": false,
            "required": ["steps"],
            "properties": {
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_STEPS,
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["tool", "input"],
                        "properties": {
                            "tool": {"type": "string", "enum": ["file.read", "file.list", "file.patch", "file.write"]},
                            "input": {"type": "object", "description": "Arguments accepted by the named file tool"},
                            "statusOnly": {"type": "boolean"}
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_nested_tools_and_context_overrides_before_dispatch() {
        assert!(
            Batch::parse(&json!({"steps":[
                {"tool":"file.read","input":{"path":"a"}},
                {"tool": NAME,"input":{}}
            ]}))
            .is_err()
        );
        assert!(
            Batch::parse(&json!({"steps":[
                {"tool":"file.read","input":{"path":"a"},"projectRoot":"/"}
            ]}))
            .is_err()
        );
    }

    #[test]
    fn bounds_result_without_losing_completed_status() {
        let batch = Batch::parse(&json!({"steps": [{"tool":"file.read","input":{}}]})).unwrap();
        let result = batch.steps[0].report(
            0,
            ToolResult {
                ok: true,
                message: "read".into(),
                data: Some(json!("a".repeat(MAX_RESULT_BYTES))),
            },
        );
        assert_eq!(result["outputOmitted"], true);
        assert_eq!(result["result"]["ok"], true);
    }
}
