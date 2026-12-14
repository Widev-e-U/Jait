use super::decision::SupervisedQuestion;
use crate::{
    providers::acp_provider::{AcpProvider, AcpProviderConfig},
    runtime::{chat_acp::AcpModel, chat_turn::TurnProvider},
    security::consent_manager::ConsentManager,
};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {
            eprintln!("Could not clean up agent self-check directory");
        }
    }
}

/// The child task retains the directory while the transport shuts down, even
/// when the outer decision loses the timeout or owner-halt race.
pub(crate) async fn ask(
    config: AcpProviderConfig,
    question: SupervisedQuestion,
) -> Result<String, String> {
    AcpProvider::new(config.clone()).ensure_local()?;
    if config.id != question.provider {
        return Err("Unexpected decision provider".into());
    }
    tokio::spawn(async move {
        if question.cancel.is_cancelled() {
            return Ok("idle".into());
        }
        let id = crate::db::identifiers::uuidv7().to_string();
        let path = std::env::temp_dir().join(format!("jait-persona-check-{id}"));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&path)
            .map_err(|_| "Cannot create self-check directory")?;
        let scratch = Scratch(path);
        let model = AcpModel {
            config,
            cwd: scratch.0.clone(),
            consent: ConsentManager::new(Default::default()),
            session_id: id,
            model: question.model,
            reasoning_effort: None,
            response_style: None,
            persona_context: None,
            question_branch: false,
            decision_only: true,
            steering: Mutex::new(None),
            mcp: None,
        };
        let result = model
            .stream(
                json!({"messages":[{"role":"user","content":question.prompt}]}),
                &question.cancel,
                Arc::new(|_| Box::pin(async { Ok(()) })),
            )
            .await
            .map_err(|_| "Agent self-check decision failed")?;
        if result.interrupted || question.cancel.is_cancelled() {
            Ok("idle".into())
        } else {
            Ok(result.content_text)
        }
    })
    .await
    .map_err(|_| "Agent self-check task stopped")?
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    async fn peer(event: &str) -> Result<String, String> {
        let script = r#"set -eu
IFS= read -r init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'
IFS= read -r new
case "$new" in *'"mcpServers":[]'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'
IFS= read -r prompt
if [ -n "$1" ]; then printf '%s\n' "$1"; fi
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"work"}}}}' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
while IFS= read -r line; do :; done"#;
        let config = AcpProviderConfig {
            id: "test".into(),
            command: "/bin/sh".into(),
            args: vec!["-c".into(), script.into(), "test".into(), event.into()],
            provider_type: "test".into(),
            execution_node_id: None,
        };
        let question = SupervisedQuestion {
            owner: "owner".into(),
            provider: "test".into(),
            model: None,
            prompt: "Check".into(),
            cancel: Default::default(),
        };
        tokio::time::timeout(std::time::Duration::from_secs(8), ask(config, question))
            .await
            .expect("decision peer did not settle")
    }
    #[tokio::test]
    async fn persona_self_check_cli_rejects_tools_even_with_valid_text() {
        assert_eq!(peer("").await.unwrap(), "work");
        assert!(peer(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"tool_call","toolCallId":"t","title":"Run","status":"in_progress"}}}"#).await.is_err());
        assert!(peer(r#"{"jsonrpc":"2.0","id":"cb","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{"title":"Run"},"options":[{"optionId":"yes","kind":"allow_once"}]}}"#).await.is_err());
    }
}
