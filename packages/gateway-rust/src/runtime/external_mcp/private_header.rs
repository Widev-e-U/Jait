//! Private credential entry only targets one stored, direct HTTPS endpoint.
//! The caller locks configuration writes and rechecks the approved file before publication.
use super::{Config, Hub, wire};
use serde_json::{Value, json};
use std::path::PathBuf;

impl Hub {
    pub(crate) fn private_config_path(&self) -> PathBuf {
        self.0.state_dir.join("mcp-servers.json")
    }
    pub(crate) async fn settings_guard(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.0.changes.clone().lock_owned().await
    }
    pub(crate) fn header_changed(&self, id: &str) {
        if let Ok(mut servers) = self.0.servers.lock()
            && let Some(previous) = servers.remove(id)
        {
            previous.session.revoke()
        }
    }
}

pub(crate) fn header_destination(
    document: &mut Value,
    id: &str,
    requested: &str,
) -> Option<(Vec<String>, String)> {
    let rows = document["servers"].as_array_mut()?;
    let mut matching = rows.iter_mut().enumerate().filter(|(_, r)| r["id"] == id);
    let (index, row) = matching.next()?;
    if matching.next().is_some() || row["transport"] != "streamable-http" {
        return None;
    }
    let mut config = Config::from_row(row)?;
    let url = wire::validate_url(config.url.as_deref()?, false)?;
    if url.scheme() != "https" || url.query().is_some() {
        return None;
    }
    let name = config
        .headers
        .keys()
        .find(|k| k.eq_ignore_ascii_case(requested))
        .cloned()
        .unwrap_or_else(|| requested.to_owned());
    config.headers.insert(name.clone(), "pending".into());
    wire::headers(&config)?;
    row["rejectHeaderRedirects"] = json!(true);
    let label = format!("{name} for {id} ({url})");
    Some((
        vec!["servers".into(), index.to_string(), "headers".into(), name],
        label,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secret_file_targets_one_https_server_and_preserves_header_case() {
        let mut row = json!({"id":"example","transport":"streamable-http","url":"https://example.org/mcp","headers":{"X-Key":"old-fixture"}});
        let mut doc = json!({"servers":[row]});
        let (fields, prompt) = header_destination(&mut doc, "example", "x-key").unwrap();
        assert_eq!(fields[3], "X-Key");
        assert_eq!(doc["servers"][0]["rejectHeaderRedirects"], true);
        assert!(!prompt.contains("old-fixture"));
        for name in [
            "Host",
            "Content-Length",
            "Mcp-Session-Id",
            "Authorization\rX",
        ] {
            assert!(header_destination(&mut doc, "example", name).is_none());
        }
        let mut repeated = json!({"servers":[row,row]});
        assert!(header_destination(&mut repeated, "example", "X-Key").is_none());
        for url in [
            "http://example.org/",
            "https://example.org/?key=x",
            "https://u@example.org/",
            "https://example.org/#path",
            "https://127.0.0.1/",
        ] {
            row["url"] = json!(url);
            assert!(
                header_destination(&mut json!({"servers":[row]}), "example", "X-Key").is_none()
            );
        }
    }
}
