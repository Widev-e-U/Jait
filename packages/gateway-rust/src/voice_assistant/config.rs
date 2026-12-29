//! Trusted configuration, separate from model-supplied events.
use super::tools::ToolSchema;
use serde_json::{Value, json};
use std::collections::BTreeMap;
/// The Realtime endpoint the Node relay dials.
pub const DEFAULT_REALTIME_URL: &str = "wss://api.openai.com/v1/realtime";
pub struct SessionConfig {
    pub model: String,
    pub transcribe_model: String,
    pub voice: String,
    pub stt_prompt: String,
    pub server_api_key: String,
    pub locale: String,
    /// Operator-set `ws`/`wss` endpoint. Never taken from user settings.
    pub realtime_url: String,
    pub environment: BTreeMap<String, String>,
}
pub struct Identity {
    pub id: String,
    pub username: String,
}
/// Credentials deliberately have neither Debug nor Serialize.
pub struct AuthorizedConnection {
    pub user: Identity,
    pub provider_url: String,
    pub api_key: String,
    pub session_update: Value,
    pub user_keys: BTreeMap<String, String>,
}
fn setting<'a>(keys: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    keys.get(key).map(|v| v.trim()).filter(|v| !v.is_empty())
}
pub fn authorize(
    user: Option<Identity>,
    user_keys: BTreeMap<String, String>,
    config: &SessionConfig,
    tools: &[ToolSchema],
) -> Result<AuthorizedConnection, (u16, &'static str)> {
    let user = user.ok_or((4001, "Unauthorized"))?;
    let api_key = setting(&user_keys, "OPENAI_API_KEY")
        .unwrap_or(&config.server_api_key)
        .to_owned();
    if api_key.is_empty() {
        return Err((
            4002,
            "OpenAI API key not configured. Set it in Settings → API Keys.",
        ));
    }
    let prompt = user_keys
        .get("STT_PROMPT")
        .map(|value| crate::app_config::js_trim(value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| crate::app_config::js_trim(&config.stt_prompt));
    let model = setting(&user_keys, "OPENAI_REALTIME_MODEL").unwrap_or(&config.model);
    let transcribe_model =
        setting(&user_keys, "OPENAI_REALTIME_TRANSCRIBE_MODEL").unwrap_or(&config.transcribe_model);
    let mut transcription = json!({"model": transcribe_model});
    if !prompt.is_empty() {
        transcription["prompt"] = json!(prompt);
    }
    let voice = setting(&user_keys, "OPENAI_REALTIME_VOICE").unwrap_or(&config.voice);
    let mut url =
        url::Url::parse(&config.realtime_url).map_err(|_| (4003, "OpenAI connection failed"))?;
    if !matches!(url.scheme(), "ws" | "wss") {
        return Err((4003, "OpenAI connection failed"));
    }
    url.query_pairs_mut().append_pair("model", model);
    let instructions = include_str!("instructions.txt")
        .replace("${username}", &user.username)
        .replace("${locale}", &config.locale);
    let format = json!({"type":"audio/pcm","rate":24000});
    let tool_schemas: Vec<_> = tools
        .iter()
        .map(|tool| {
            json!({
                "type": tool.kind,
                "name": tool.name,
                "description": tool.description,
                "parameters": crate::tools::tool_schema_depth::prune(&tool.parameters),
            })
        })
        .collect();
    let update = json!({"type":"session.update","session":{
        "type":"realtime",
        "instructions":instructions,
        "output_modalities":["audio"],
        "audio":{
            "input":{"format":format,"turn_detection":turn_detection(&user_keys,&config.environment),"transcription":transcription},
            "output":{"format":format,"voice":voice},
        },
        "tools":tool_schemas,
        "tool_choice":"auto",
    }});
    Ok(AuthorizedConnection {
        user,
        provider_url: url.into(),
        api_key,
        session_update: update,
        user_keys,
    })
}
/// User settings win over the gateway environment for the mode and eagerness;
/// the server VAD tuning comes from the environment only.
pub fn turn_detection(
    settings: &BTreeMap<String, String>,
    env: &BTreeMap<String, String>,
) -> Value {
    let pick = |key: &str| {
        settings
            .get(key)
            .filter(|v| !v.is_empty())
            .or_else(|| env.get(key).filter(|v| !v.is_empty()))
            .map(String::as_str)
    };
    let mode = pick("OPENAI_REALTIME_TURN_DETECTION")
        .unwrap_or("semantic_vad")
        .trim();
    if ["disabled", "none", "manual"].contains(&mode) {
        return Value::Null;
    }
    if mode == "semantic_vad" {
        let eagerness = pick("OPENAI_REALTIME_SEMANTIC_EAGERNESS")
            .filter(|value| matches!(*value, "low" | "medium" | "high" | "auto"))
            .unwrap_or("high");
        return json!({"type":"semantic_vad","eagerness":eagerness,"create_response":true,"interrupt_response":true});
    }
    let number = |key: &str, fallback: f64| {
        env.get(key)
            .filter(|s| !s.is_empty())
            .map(|s| {
                if s.trim().is_empty() {
                    0.0
                } else {
                    s.trim().parse::<f64>().unwrap_or(fallback)
                }
            })
            .filter(|v| v.is_finite())
            .unwrap_or(fallback)
    };
    json!({"type":"server_vad","threshold":number("OPENAI_REALTIME_VAD_THRESHOLD",0.5),"prefix_padding_ms":(number("OPENAI_REALTIME_PREFIX_PADDING_MS",300.0)+0.5).floor(),"silence_duration_ms":(number("OPENAI_REALTIME_SILENCE_DURATION_MS",450.0)+0.5).floor(),"create_response":true,"interrupt_response":true})
}
#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> SessionConfig {
        SessionConfig {
            model: "m".into(),
            transcribe_model: "t".into(),
            voice: "v".into(),
            stt_prompt: "server".into(),
            server_api_key: "fallback".into(),
            locale: "en".into(),
            realtime_url: DEFAULT_REALTIME_URL.into(),
            environment: BTreeMap::new(),
        }
    }
    fn identity() -> Option<Identity> {
        Some(Identity {
            id: "u".into(),
            username: "User".into(),
        })
    }
    #[test]
    fn transcription_omits_blank_prompts_and_uses_configured_vocabulary() {
        for (server, user, expected) in [
            ("", "", json!({"model":"t"})),
            (" ", "  ", json!({"model":"t"})),
            ("server", " ", json!({"model":"t","prompt":"server"})),
            ("server", " user ", json!({"model":"t","prompt":"user"})),
        ] {
            let mut config = config();
            config.stt_prompt = server.into();
            let keys = BTreeMap::from([("STT_PROMPT".into(), user.into())]);
            let connection = authorize(identity(), keys, &config, &[]).unwrap();
            assert_eq!(
                connection.session_update["session"]["audio"]["input"]["transcription"],
                expected
            );
        }
    }

    #[test]
    fn user_key_and_prompt_override_server_and_auth_fails_closed() {
        let config = config();
        assert!(authorize(None, BTreeMap::new(), &config, &[]).is_err());
        let keys = BTreeMap::from([
            ("OPENAI_API_KEY".into(), " user ".into()),
            ("STT_PROMPT".into(), " prompt ".into()),
            ("OPENAI_REALTIME_MODEL".into(), "user-model".into()),
            ("OPENAI_REALTIME_VOICE".into(), "user-voice".into()),
        ]);
        let connection = authorize(identity(), keys, &config, &[]).ok().unwrap();
        assert_eq!(connection.api_key, "user");
        assert_eq!(
            connection.provider_url,
            "wss://api.openai.com/v1/realtime?model=user-model"
        );
        let session = &connection.session_update["session"];
        assert_eq!(
            session["audio"]["input"]["transcription"]["prompt"],
            "prompt"
        );
        assert_eq!(session["audio"]["input"]["transcription"]["model"], "t");
        assert_eq!(session["audio"]["output"]["voice"], "user-voice");
        assert_eq!(session["audio"]["input"]["format"]["rate"], 24000);
        assert_eq!(session["output_modalities"], json!(["audio"]));
    }
    #[test]
    fn missing_key_and_non_websocket_endpoints_fail_closed() {
        let mut config = config();
        config.server_api_key.clear();
        assert_eq!(
            authorize(identity(), BTreeMap::new(), &config, &[])
                .err()
                .map(|e| e.0),
            Some(4002)
        );
        config.server_api_key = "k".into();
        config.realtime_url = "https://api.openai.com/v1/realtime".into();
        assert_eq!(
            authorize(identity(), BTreeMap::new(), &config, &[])
                .err()
                .map(|e| e.0),
            Some(4003)
        );
    }
    #[test]
    fn voice_starts_with_the_request_and_accepts_interruptions() {
        let connection = authorize(identity(), BTreeMap::new(), &config(), &[]).unwrap();
        let session = &connection.session_update["session"];
        assert_eq!(
            session["audio"]["input"]["turn_detection"],
            json!({
                "type": "semantic_vad",
                "eagerness": "high",
                "create_response": true,
                "interrupt_response": true
            })
        );
        let instructions = session["instructions"].as_str().unwrap();
        assert!(instructions.contains("Begin with the user's request"));
        assert!(!instructions.contains("greet them by name"));
    }

    #[test]
    fn settings_choose_the_turn_detection_mode_before_the_environment() {
        let env = BTreeMap::from([("OPENAI_REALTIME_TURN_DETECTION".into(), "server_vad".into())]);
        assert_eq!(turn_detection(&BTreeMap::new(), &env)["type"], "server_vad");
        let settings = BTreeMap::from([("OPENAI_REALTIME_TURN_DETECTION".into(), "manual".into())]);
        assert_eq!(turn_detection(&settings, &env), Value::Null);
    }
}
