//! Public settings tool schema and exact input validation. Credential fields
//! are names only. A private request carries any new credential value.
use crate::{
    services::jait_models::JaitBackend,
    tools::validate::{ToolInput, validate_tool_input},
};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;
pub(super) const CONFIG: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_MODEL",
    "GEMINI_BASE_URL",
    "GEMINI_MODEL",
    "GROK_MODEL",
    "KIMI_BASE_URL",
    "KIMI_MODEL",
    "MOONSHOT_BASE_URL",
    "MOONSHOT_MODEL",
    "OLLAMA_URL",
    "OLLAMA_MODEL",
    "OLLAMA_NUM_CTX",
    "OMNIROUTE_BASE_URL",
    "OMNIROUTE_MODEL",
    "OPENAI_BASE_URL",
    "OPENAI_MODEL",
    "PERPLEXITY_MODEL",
    "XAI_BASE_URL",
    "JAIT_MAX_ROUNDS",
    "SYSTEM_ONE_BASE_URL",
    "SYSTEM_ONE_MODEL",
    "SYSTEM_ONE_TIMEOUT_MS",
    "JEV_MODEL",
    "OPENAI_WEB_SEARCH_MODEL",
    "OPENAI_REALTIME_MODEL",
    "OPENAI_REALTIME_VOICE",
    "OPENAI_REALTIME_TRANSCRIBE_MODEL",
    "OPENAI_REALTIME_TURN_DETECTION",
    "OPENAI_REALTIME_SEMANTIC_EAGERNESS",
    "STT_PROMPT",
    "WHISPER_URL",
    "OPENAI_TRANSCRIBE_MODEL",
    "HA_URL",
    "HA_STT_ENTITY",
    "ELEVENLABS_STT_MODEL",
    "ELEVENLABS_STT_URL",
    "ELEVENLABS_LANGUAGE_CODE",
];
pub(super) const CREDENTIALS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "MOONSHOT_API_KEY",
    "OMNIROUTE_API_KEY",
    "OPENROUTER_API_KEY",
    "OPENAI_API_KEY",
    "PERPLEXITY_API_KEY",
    "XAI_API_KEY",
    "SYSTEM_ONE_API_KEY",
    "JEV_API_KEY",
    "BRAVE_API_KEY",
    "HA_TOKEN",
    "ELEVENLABS_API_KEY",
    "ARTIFICIAL_ANALYSIS_API_KEY",
];
pub(super) const INSTANCES: &str = "JAIT_BACKEND_INSTANCES";

pub(crate) const GET: &str = "settings.get";
pub(crate) const UPDATE: &str = "settings.update";

fn metadata() -> [Value; 2] {
    let text = json!({"type":"string","maxLength":4096});
    let clearable = json!({"type":["string","null"],"maxLength":4096});
    let nonempty = json!({"type":"string","maxLength":4096,"pattern":"\\S"});
    let id = json!({"type":"string","minLength":1,"maxLength":128});
    let backend_id = json!({"type":"string","pattern":"^[a-zA-Z0-9._-]{1,128}$"});
    let flag = json!({"type":"boolean"});
    let backend = json!({"type":"string","enum":JaitBackend::ALL.map(JaitBackend::as_str)});
    let credential = json!({"type":"string","enum":CREDENTIALS,"description":"Credential name only. The user enters the value privately. Use this field on its own."});
    let prompt = json!({"type":"string","enum":["prompt","clear"]});
    let strings = json!({"type":"array","maxItems":200,"items":text});
    let meeting = json!({"type":"string","maxLength":500});
    let config = CONFIG
        .iter()
        .map(|name| ((*name).to_owned(), clearable.clone()))
        .collect::<Map<_, _>>();
    let instances = json!({"type":"array","maxItems":50,"description":"Replace the backend list. Credentials are retained only for an unchanged id, type and URL.",
    "items":{"type":"object","required":["id","type","name","baseUrl"],"properties":{
        "id":backend_id,"type":backend,"name":nonempty,"baseUrl":nonempty,"model":text,"numCtx":{"type":"integer","minimum":2048}
    }}});
    let meeting_recording = json!({"type":"object","properties":{
        "parakeetUrl":meeting,"nemotronUrl":meeting,"nemotronModel":meeting,"obsidianUrl":meeting,"obsidianVault":meeting,
        "learnMeetingVoices":flag,"dictationVoiceLabel":{"type":"string","maxLength":80},"obsidianCredential":prompt
    }});
    let email = json!({"type":"object","required":["id"],
        "description":"Update an existing email account's display name or signature.","properties":{
        "id":id,"displayName":{"type":"string","maxLength":200},"signature":{"type":"string","maxLength":10000},"signatureEnabled":flag
    }});
    let channel = json!({"type":"object","required":["id"],
        "description":"Patch one gateway channel's saved settings. Requires the gateway owner. Set credential to prompt privately or clear it.","properties":{
        "id":id,"enabled":flag,"allowedSenders":strings,"respondToAll":flag,"tools":strings,
        "autoApprove":flag,"notifications":flag,"progress":flag,"model":text,"modelProvider":text,
        "fallbackModel":text,"fallbackModelProvider":text,"timeZone":text,"credential":prompt
    }});
    let mut fields = json!({
        "emailAccount":email,"meetingRecording":meeting_recording,"channel":channel,
        "theme":{"type":"string","enum":["system","dark","light"]},
        "defaultChatRuntimeMode":{"type":"string","enum":["supervised","full-access"]},
        "defaultAgentSandbox":flag,"sttProvider":{"type":"string","enum":["whisper","wyoming","gpt","elevenlabs"]},
        "chatStreamingAction":{"type":"string","enum":["steer","queue","thread"]},
        "chatProvider":nonempty,"jaitBackend":backend,"selectedModel":clearable,
        "reasoningEffort":{"type":["string","null"],"enum":["minimal","low","medium","high"]},
        "recentModels":{"type":"array","maxItems":20,"items":text},
        "projectPickerPath":clearable,"projectPickerNodeId":clearable,
        "navigationOrder":{"type":"array","maxItems":50,"items":{"type":"string","minLength":1,"maxLength":64}},
        "disabledTools":{"type":"array","items":text,"description":"Replace disabled non-core tools. An empty list enables all."}
    });
    fields["config"] = json!({"type":"object","properties":config,"description":"Saved options only. Clear an override with null. Never include a key or token."});
    #[cfg(target_os = "linux")]
    {
        fields["speakerSession"] = json!({
            "type":"string","enum":["renew"],
            "description":"Ask the gateway owner to approve a new seven-day Jait account session for the existing local speaker after expiry. Use this field alone. Never provide a path or a token."
        });
    }
    fields["credential"] = credential.clone();
    fields["clearCredential"] = credential;
    fields["backendInstances"] = instances;
    fields["backendCredential"] = backend_id.clone();
    fields["clearBackendCredential"] = backend_id;
    [
        json!({"name":GET,"displayName":"Read account settings","category":"gateway","tier":"standard","source":"builtin",
        "page":"settings","risk":"low","defaultConsentLevel":"none",
        "description":"Read your saved preferences, models, API and voice options, disabled tools and connected accounts. Credentials are shown only as configured or missing.",
        "parameters":{"type":"object","properties":{}}}),
        json!({"name":UPDATE,"displayName":"Update account settings","category":"gateway","tier":"standard","source":"builtin",
        "page":"settings","risk":"high","defaultConsentLevel":"dangerous",
        "description":"Update the user's explicitly requested account settings with separate approval. Update a single integration or credential per call. Never include secret values in arguments.",
        "parameters":{"type":"object","properties":fields}}),
    ]
}
static DEFINITIONS: LazyLock<[Value; 2]> = LazyLock::new(metadata);
pub(crate) fn definitions() -> [Value; 2] {
    DEFINITIONS.clone()
}

// The general tool validator allows coercion and ignores unknown keys.
// A settings patch must also match the complete, closed shape exactly.
fn exact(schema: &Value, value: &Value) -> bool {
    let kind = match value {
        Value::Object(object) => {
            let Some(fields) = schema["properties"].as_object() else {
                return false;
            };
            return !object.is_empty()
                && object
                    .iter()
                    .all(|(name, item)| fields.get(name).is_some_and(|field| exact(field, item)));
        }
        Value::Array(values) => {
            return schema["type"] == "array"
                && values.iter().all(|item| exact(&schema["items"], item));
        }
        Value::String(_) => "string",
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.as_u64().is_some() => "integer",
        _ => return false,
    };
    schema["type"] == kind
        || schema["type"]
            .as_array()
            .is_some_and(|a| a.iter().any(|t| t == kind))
}
pub(super) fn valid(input: &Value) -> bool {
    let schema = &DEFINITIONS[1]["parameters"];
    let Some(fields) = input.as_object() else {
        return false;
    };
    if fields.len() > 1
        && [
            "emailAccount",
            "channel",
            "meetingRecording",
            "speakerSession",
            "credential",
            "clearCredential",
            "backendCredential",
            "clearBackendCredential",
        ]
        .iter()
        .any(|key| fields.contains_key(*key))
    {
        return false;
    }
    exact(schema, input)
        && validate_tool_input(schema, &mut ToolInput::new(input))
            .is_ok_and(|validated| validated.valid)
}
