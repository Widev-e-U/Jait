//! Agent GitHub tool presentation over explicit identity and credential-service ports.
//! The host retains owner checks, key storage, bounded network access and token policy.
use super::core_io::HostError;
use crate::services::calendar::{js_text, truthy};
use serde_json::{Value, json};
use std::sync::LazyLock;

pub fn metadata() -> &'static Value {
    static DATA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("agent-github-metadata.json"))
            .expect("GitHub tool metadata")
    });
    &DATA
}
pub use crate::services::agent_github_port::{GithubOperation, GithubPort};
pub struct GithubTools {
    pub port: GithubPort,
    pub has_current_agent: bool,
}
fn fail(message: impl Into<String>) -> Value {
    json!({"ok":false,"message":message.into()})
}
fn success(message: String, data: Value) -> Value {
    json!({"ok":true,"message":message,"data":data})
}
fn text(value: Option<&Value>) -> String {
    value.map(js_text).unwrap_or_else(|| "undefined".into())
}
fn error_text(error: HostError) -> String {
    match error {
        HostError::Error(s) => s,
        HostError::Thrown(v) => js_text(&v),
    }
}
impl GithubTools {
    async fn resolve(
        &self,
        input: &Value,
        user: &str,
        thread: Option<&str>,
    ) -> Result<Option<String>, HostError> {
        if let Some(id) = input["agentId"]
            .as_str()
            .map(crate::text::js_trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(id.into()));
        }
        if self.has_current_agent {
            let value = (self.port)(GithubOperation::CurrentAgent {
                user: user.into(),
                thread: thread.map(str::to_owned),
            })
            .await?;
            return Ok(value.as_str().filter(|s| !s.is_empty()).map(str::to_owned));
        }
        Ok(None)
    }
    /// Inputs have passed registry validation; only execution policy lives here.
    pub async fn execute(
        &self,
        token: bool,
        input: &Value,
        user: Option<&str>,
        thread: Option<&str>,
    ) -> Result<Value, HostError> {
        let Some(user) = user.filter(|s| !s.is_empty()) else {
            return Ok(fail(
                "Authenticated user required to inspect GitHub App connections.",
            ));
        };
        (self.port)(GithubOperation::Initialize).await?;
        let agent = self.resolve(input, user, thread).await?;
        if truthy(&input["agentId"]) && agent.is_none() {
            return Ok(fail("A valid agent id is required."));
        }
        let action = if token {
            Some("test")
        } else {
            input["action"].as_str()
        };
        match action {
            Some("status") => {
                let connections = (self.port)(GithubOperation::List(user.into())).await?;
                let message = if let Some(id) = &agent {
                    let connection =
                        (self.port)(GithubOperation::Get(user.into(), id.clone())).await?;
                    if truthy(&connection) {
                        format!("Agent {id} GitHub App: {}.", text(connection.get("status")))
                    } else {
                        format!("Agent {id} has no GitHub App connected.")
                    }
                } else {
                    let list = connections.as_array().expect("typed connection list");
                    format!(
                        "{} of {} agents are connected to GitHub Apps.",
                        list.iter().filter(|c| c["status"] == "connected").count(),
                        list.len()
                    )
                };
                let base = (self.port)(GithubOperation::PublicBaseUrl).await?;
                let mut data = json!({"connections":connections,"webhookUrl":format!("{}/api/github/apps/webhook",js_text(&base)),"currentAgentId":agent});
                if let Some(id) = agent {
                    data["webhookSecretAvailable"] = json!(truthy(
                        &(self.port)(GithubOperation::WebhookSecret(user.into(), id)).await?
                    ));
                }
                Ok(success(message, data))
            }
            Some("instructions") => {
                let first = (self.port)(GithubOperation::PublicBaseUrl).await?;
                let message = format!(
                    "Webhook URL for every agent App: {}/api/github/apps/webhook\nConnect an App from the Agents page (Agents → agent → GitHub) using the one-click manifest flow\nor register an existing App manually with its App id + private key and installation id.\nRequired App permissions: Contents, Pull requests, Issues (read/write), Metadata (read).",
                    js_text(&first)
                );
                let base = (self.port)(GithubOperation::PublicBaseUrl).await?;
                Ok(success(
                    message,
                    json!({"page":"/agents","webhookUrl":format!("{}/api/github/apps/webhook",js_text(&base)),"agentId":agent}),
                ))
            }
            Some("verify") => {
                let Some(id) = agent else {
                    return Ok(fail(
                        "Specify agentId (or run inside that agent's thread) to verify its connection.",
                    ));
                };
                Ok(
                    match (self.port)(GithubOperation::Verify(user.into(), id.clone())).await {
                        Ok(result) => {
                            let connection = &result["connection"];
                            let installation = connection
                                .get("installationId")
                                .filter(|v| truthy(v))
                                .map(|v| format!(", installation {}", js_text(v)))
                                .unwrap_or_default();
                            let status = text(connection.get("status"));
                            success(
                                format!("Agent {id} GitHub App verified ({status}{installation})."),
                                result,
                            )
                        }
                        Err(error) => fail(format!(
                            "Agent GitHub App verification failed: {}",
                            error_text(error)
                        )),
                    },
                )
            }
            _ => {
                let Some(id) = agent else {
                    return Ok(fail(
                        "Specify agentId (or run inside that agent's thread) to test its connection.",
                    ));
                };
                Ok(
                    match (self.port)(GithubOperation::Test(user.into(), id.clone())).await {
                        Ok(result) => {
                            let message = if truthy(&result["ok"]) {
                                format!(
                                    "Agent {id} authenticates as {} with access to {} repositories.",
                                    result
                                        .get("botLogin")
                                        .filter(|v| !v.is_null())
                                        .map(js_text)
                                        .unwrap_or_else(|| "its App bot".into()),
                                    result
                                        .get("repositoryCount")
                                        .filter(|v| !v.is_null())
                                        .map(js_text)
                                        .unwrap_or_else(|| "0".into())
                                )
                            } else {
                                format!("Agent {id} GitHub App test failed.")
                            };
                            success(message, result)
                        }
                        Err(error) => fail(format!(
                            "Agent GitHub App test failed: {}",
                            error_text(error)
                        )),
                    },
                )
            }
        }
    }
}
