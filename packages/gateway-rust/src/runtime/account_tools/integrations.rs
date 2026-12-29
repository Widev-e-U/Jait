//! Use the same account, meeting and channel stores as the HTTP routes.
//! The caller owns the database transaction covering review and commit.
use super::{AccountTools, Review, ToolResult, failed, refused, saved};
use crate::{
    routes::channels::{self, ChannelHost},
    runtime::channels_host,
    services::{
        email::{connection, service},
        meeting_recordings::{MeetingConfiguration, SettingsSave, SettingsUpdate, same_endpoint},
    },
    text::js_trim,
};
use rusqlite::Connection;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

/// Account updates run inside the approval transaction, outside ordinary
/// registry dispatch. Record only the field names from the closed patch.
pub(super) fn record_change(
    db: &Connection,
    session: &str,
    action: &str,
    args: &Value,
    result: &mut ToolResult,
) -> Result<(), ToolResult> {
    use crate::services::audit::{AuditEntry, AuditWriter};
    let fields = if let Some(email) = args.get("emailAccount") {
        // The mail parser yields fields in schema order, independently of
        // the key order returned to the caller in data.changed.
        ["displayName", "signature", "signatureEnabled"]
            .into_iter()
            .filter(|key| email.get(*key).is_some())
            .collect::<Vec<_>>()
    } else if let Some(channel) = args.get("channel") {
        let mut keys: Vec<_> = channel
            .as_object()
            .ok_or_else(invalid)?
            .keys()
            .map(String::as_str)
            .filter(|key| !matches!(*key, "id" | "credential"))
            .collect();
        if channel.get("credential").is_some() {
            keys.extend(["token", "credential"]);
        }
        keys
    } else {
        return Ok(());
    };
    if !result.ok || fields.is_empty() || !super::schema::valid(args) {
        return Err(invalid());
    }
    let links = result
        .data
        .as_mut()
        .and_then(|data| data.get_mut("destinationLinks"))
        .and_then(Value::as_array_mut)
        .ok_or_else(failed)?;
    let id = AuditWriter::new(db)
        .write(AuditEntry {
            session_id: Some(session.to_owned()),
            action_id: crate::db::identifiers::uuidv7().to_string(),
            parent_action_id: Some(action.to_owned()),
            action_type: "tool.result".into(),
            tool_name: Some(super::UPDATE.into()),
            status: "completed".into(),
            side_effects: Some(json!({"kind":"jait-change","fields":fields})),
            ..Default::default()
        })
        .map_err(|_| failed())?;
    let history = crate::tools::links::render_link(&json!({
        "destination":"chat.change","parameters":{"sessionId":session,"changeId":id},
        "label":"View recorded change"
    }));
    if history["ok"] != true {
        return Err(failed());
    }
    links.push(history["data"].clone());
    Ok(())
}

fn invalid() -> ToolResult {
    refused("Check the integration ID and supported settings.")
}
fn fields(input: &Value) -> Result<(&str, Value), ToolResult> {
    let id = input["id"]
        .as_str()
        .filter(|s| !js_trim(s).is_empty())
        .ok_or_else(invalid)?;
    let mut patch = input.as_object().cloned().ok_or_else(invalid)?;
    patch.shift_remove("id");
    if patch.is_empty() {
        return Err(invalid());
    }
    Ok((id, Value::Object(patch)))
}
fn meeting(
    input: &Value,
    before: &Value,
    secret: Option<&str>,
) -> Result<SettingsUpdate, ToolResult> {
    let mut combined = before.clone();
    if let Some(fields) = combined.as_object_mut() {
        fields.remove("dictationVoiceLabel");
        fields.extend(input.as_object().ok_or_else(invalid)?.clone());
    }
    if let Some(token) = secret {
        combined["obsidianToken"] = json!(token);
    }
    if input["obsidianCredential"] == "clear" {
        combined["obsidianToken"] = json!("");
    }
    let before_url = before["obsidianUrl"].as_str().unwrap_or_default();
    let combined_url = combined["obsidianUrl"].as_str().unwrap_or_default();
    if before["hasObsidianToken"] == true
        && before_url != combined_url
        && !same_endpoint(before_url, combined_url)
    {
        return Err(refused(
            "Clear the saved Obsidian token before changing its endpoint.",
        ));
    }
    serde_json::from_value::<SettingsUpdate>(combined)
        .map_err(|_| invalid())?
        .validate()
        .map_err(|_| refused("Check the meeting settings and local service URLs."))
}
fn meeting_saved(result: SettingsSave) -> Result<Value, ToolResult> {
    match result {
        SettingsSave::Saved(c) => Ok(json!(c.setup())),
        SettingsSave::ObsidianTokenConflict => Err(refused(
            "Clear the saved Obsidian token before changing its endpoint.",
        )),
        SettingsSave::MissingParakeet => Err(refused(
            "Configure a Parakeet endpoint before saving a speaker name.",
        )),
        SettingsSave::UntrainedVoice => Err(refused(
            "Train your own voice profile before enabling voice collection.",
        )),
    }
}
impl AccountTools {
    pub(super) fn integrations(
        &self,
        db: &Connection,
        user: &str,
        owner: bool,
        out: &mut Value,
    ) -> Result<(), ToolResult> {
        let mut accounts =
            json!(service::list_settings(db, &self.vault, Some(user)).map_err(|_| failed())?);
        for account in accounts.as_array_mut().into_iter().flatten() {
            if let Some(row) = account.as_object_mut() {
                row.remove("userId");
                row.remove("error");
            }
        }
        out["emailAccounts"] = accounts;
        if owner {
            let config = MeetingConfiguration::load(db, &self.vault, user).map_err(|_| failed())?;
            out["meetingRecording"] = json!(config.setup());
            out["channels"] =
                Value::Array(self.channels.account_settings(db).map_err(|_| failed())?);
        }
        Ok(())
    }
    pub(super) fn integration_review(
        &self,
        db: &Connection,
        user: &str,
        owner: bool,
        input: &Value,
    ) -> Result<Review, ToolResult> {
        if let Some(email) = input.get("emailAccount") {
            let (id, patch) = fields(email)?;
            connection::account_settings(patch).map_err(|_| invalid())?;
            let account = service::get(db, &self.vault, Some(user), id)
                .map_err(|_| failed())?
                .ok_or_else(|| refused("Email account not found."))?;
            return Ok(Review::new(&json!(account), None, Some(account.email)));
        }
        if !owner {
            return Err(refused(
                "Channel and meeting settings require the gateway owner.",
            ));
        }
        if let Some(channel) = input.get("channel") {
            let (id, _) = fields(channel)?;
            if self.channels.get(id).map_err(|_| failed())?.is_none() {
                return Err(refused("Channel not found."));
            }
            let current = channels_host::load_config(db, id)
                .map_err(|_| failed())?
                .map_err(|_| failed())?;
            let label =
                (channel["credential"] == "prompt").then(|| format!("the {id} channel token"));
            return Ok(Review::new(&json!(current), label, Some(id.into())));
        }
        let patch = &input["meetingRecording"];
        let current = MeetingConfiguration::load(db, &self.vault, user).map_err(|_| failed())?;
        let setup = json!(current.setup());
        if let Some(credential) = patch.get("obsidianCredential") {
            if patch.as_object().is_none_or(|o| o.len() != 1) {
                return Err(refused(
                    "Update the Obsidian credential in a separate call.",
                ));
            }
            if *credential == "prompt" && setup["obsidianUrl"].as_str().is_none_or(str::is_empty) {
                return Err(refused("Save the Obsidian URL before entering the token."));
            }
        }
        meeting(patch, &setup, None)?;
        let prompt =
            (patch["obsidianCredential"] == "prompt").then(|| "the Obsidian token".to_owned());
        Ok(Review::new(
            &json!(current),
            prompt,
            setup["obsidianUrl"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        ))
    }
    pub(super) fn save_integration(
        &self,
        db: &Connection,
        user: &str,
        input: &Value,
        secret: Option<String>,
    ) -> Result<ToolResult, ToolResult> {
        if let Some(email) = input.get("emailAccount") {
            let (id, patch) = fields(email)?;
            let changed: Vec<_> = patch
                .as_object()
                .ok_or_else(invalid)?
                .keys()
                .cloned()
                .collect();
            let signature =
                patch.get("signature").is_some() || patch.get("signatureEnabled").is_some();
            let patch = connection::account_settings(patch).map_err(|_| invalid())?;
            service::patch_settings(db, &self.vault, Some(user), id, patch)
                .map_err(|_| failed())?;
            let (destination, label) = if signature {
                ("email.signature", "View updated signature")
            } else {
                ("email.account", "View updated email account")
            };
            return Ok(saved(
                "Saved email settings",
                json!({"id":id,"changed":changed}),
                json!({"destination":destination,"parameters":{"accountId":id},"label":label}),
            ));
        }
        if let Some(channel) = input.get("channel") {
            let (id, mut patch) = fields(channel)?;
            if patch
                .as_object_mut()
                .ok_or_else(invalid)?
                .shift_remove("credential")
                .is_some()
            {
                // Null uses the HTTP adapter's explicit clear branch.
                patch["token"] = json!(secret);
            }
            // The channel store sorts keys. The response follows the input
            // order, with the privately entered token represented only by name.
            let mut changed: Vec<_> = patch
                .as_object()
                .ok_or_else(invalid)?
                .keys()
                .cloned()
                .collect();
            let update = channels::sanitize(patch);
            changed.retain(|name| update.contains_key(name));
            channels_host::apply_config_patch(db, id, update)
                .map_err(|_| failed())?
                .map_err(|_| failed())?;
            return Ok(saved(
                "Saved channel settings",
                json!({"id":id,"changed":changed}),
                json!({"destination":"settings.channel","parameters":{"channelId":id},"label":"View updated channel"}),
            ));
        }
        let patch = &input["meetingRecording"];
        let current = MeetingConfiguration::load(db, &self.vault, user).map_err(|_| failed())?;
        let update = meeting(patch, &json!(current.setup()), secret.as_deref())?;
        let mut setup = meeting_saved(update.save(db, &self.vault, user).map_err(|_| failed())?)?;
        if let Some(enabled) = patch["learnMeetingVoices"].as_bool() {
            setup = meeting_saved(
                MeetingConfiguration::set_voice_collection(db, &self.vault, user, enabled)
                    .map_err(|_| failed())?,
            )?;
        }
        let link = if patch.get("learnMeetingVoices").is_some()
            || patch.get("dictationVoiceLabel").is_some()
        {
            json!({"href":"/memory","label":"Biometric data in Memory"})
        } else {
            json!({"href":"/settings?tab=api","label":"Meeting recording settings"})
        };
        Ok(saved(
            "Saved meeting settings",
            json!({"meetingRecording":setup}),
            link,
        ))
    }
}
