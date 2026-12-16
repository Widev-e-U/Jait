//! Only the gateway state directory is authoritative for external connections.
use super::manifest;
use crate::security::scoped_file::ScopedFileRoot;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_CONFIG: u64 = 1024 * 1024;
const NAME: &str = "mcp-servers.json";

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Config {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "http")]
    pub transport: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub approved_tool_digest: Option<String>,
}

fn enabled() -> bool {
    true
}
fn http() -> String {
    "http".to_owned()
}

impl Config {
    pub fn from_row(row: &Value) -> Option<Self> {
        let config: Self = serde_json::from_value(row.clone()).ok()?;
        if !config.enabled || !manifest::valid_id(&config.id) {
            return None;
        }
        Some(config)
    }
    pub fn display_name(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() { &self.id } else { name }
    }
    pub fn contains_credential(&self, text: &str) -> bool {
        self.headers.values().chain(self.env.values()).any(|s| {
            [
                s.as_str(),
                s.split_ascii_whitespace().next_back().unwrap_or_default(),
            ]
            .iter()
            .any(|v| {
                v.len() >= 4
                    && (text.contains(*v) || text.contains(json!(v).to_string().trim_matches('"')))
            })
        })
    }
}

pub(super) struct Document {
    pub value: Value,
    pub private: bool,
    // Preserve the difference between an absent file and an empty document.
    revision: Option<[u8; 32]>,
}

impl Document {
    pub fn rows(&self) -> &[Value] {
        self.value["servers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn current(&self, row: &Value) -> bool {
        let mut entries = self.rows().iter().filter(|r| r["id"] == row["id"]);
        entries.next() == Some(row) && entries.next().is_none()
    }

    fn load(dir: &Path) -> Option<Self> {
        let root = ScopedFileRoot::open(dir).ok()?;
        let file = match root.open_regular(Path::new(NAME)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Some(Self {
                    value: json!({"servers":[]}),
                    private: true,
                    revision: None,
                });
            }
            Err(_) => return None,
        };
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > MAX_CONFIG {
            return None;
        }
        #[cfg(unix)]
        let private = {
            use std::os::unix::fs::MetadataExt;
            if metadata.uid() != unsafe { libc::geteuid() }
                || metadata.nlink() != 1
                || metadata.mode() & 0o022 != 0
            {
                return None;
            }
            metadata.mode() & 0o077 == 0
        };
        #[cfg(not(unix))]
        let private = false;
        let mut bytes = Vec::new();
        file.take(MAX_CONFIG + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_CONFIG {
            return None;
        }
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        value.get("servers")?.as_array()?;
        Some(Self {
            value,
            private,
            revision: Some(Sha256::digest(&bytes).into()),
        })
    }

    /// Reopen beneath the state directory and compare the entire file before
    /// atomic replacement. In-process writers are serialized by Hub::changes.
    pub async fn commit(
        self,
        dir: PathBuf,
        value: Value,
        stop: crate::execution::process_runner::ProcessCancellation,
        guard: std::sync::Arc<tokio::sync::OwnedMutexGuard<()>>,
    ) -> Option<Self> {
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let mut bytes = serde_json::to_vec_pretty(&value).ok()?;
            bytes.push(b'\n');
            if bytes.len() as u64 > MAX_CONFIG {
                return None;
            }
            let root = ScopedFileRoot::open(&dir).ok()?;
            let path = Path::new(NAME);
            let validate = || -> io::Result<()> {
                #[cfg(target_os = "linux")]
                if !root.same_directory(&ScopedFileRoot::open(&dir)?)? {
                    return Err(io::Error::other("MCP directory changed"));
                }
                if !Self::load(&dir)
                    .is_some_and(|doc| doc.revision == self.revision && doc.private == self.private)
                    || stop.is_cancelled()
                {
                    return Err(io::Error::other("MCP approval is no longer current"));
                }
                Ok(())
            };
            validate().ok()?;
            #[cfg(target_os = "linux")]
            if self.private {
                root.write_private_checked(path, &bytes, self.revision.is_none(), validate)
                    .ok()?;
            } else {
                // Reviewing an HTTP server must never implicitly make a
                // readable document eligible to start its stdio commands.
                root.write_existing_checked(path, &bytes, validate).ok()?;
            }
            #[cfg(not(target_os = "linux"))]
            if self.revision.is_none() {
                root.write_new_private(path, &bytes).ok()?;
            } else {
                root.write_existing(path, &bytes).ok()?;
            }
            Self::load(&dir).filter(|doc| doc.value == value)
        })
        .await
        .ok()?
    }

    pub async fn read(dir: PathBuf) -> Option<Self> {
        tokio::task::spawn_blocking(move || Self::load(&dir))
            .await
            .ok()?
    }
}

pub(super) async fn publish_status(dir: PathBuf, servers: Vec<Value>) {
    let _ = tokio::task::spawn_blocking(move || {
        let root = ScopedFileRoot::open(&dir)?;
        let summary = json!({
            "updatedAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true),
            "servers":servers,
        });
        let path = Path::new("mcp-connections-status.json");
        let bytes = serde_json::to_vec_pretty(&summary)?;
        match root.write_new_private(path, &bytes) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => root.write_existing(path, &bytes),
            other => other,
        }
    })
    .await;
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::execution::process_runner::ProcessCancellation;
    use std::{fs, os::unix::fs::PermissionsExt, sync::Arc};
    #[tokio::test]
    async fn review_never_overwrites_a_new_or_edited_document_or_promotes_stdio() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("mcp-commit-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(NAME);
        let lock = Arc::new(Arc::new(tokio::sync::Mutex::new(())).lock_owned().await);
        let approved = json!({"servers":[{"id":"fixture","approvedToolDigest":"mock"}]});
        let empty = Document::load(&dir).unwrap();
        fs::write(&file, b"{\"servers\":[]}").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            empty
                .commit(
                    dir.clone(),
                    approved.clone(),
                    Default::default(),
                    lock.clone()
                )
                .await
                .is_none()
        );
        let before = Document::load(&dir).unwrap();
        let edited = b"{\"servers\": []}\n";
        fs::write(&file, edited).unwrap();
        assert!(
            before
                .commit(
                    dir.clone(),
                    approved.clone(),
                    Default::default(),
                    lock.clone()
                )
                .await
                .is_none()
        );
        let stop = ProcessCancellation::default();
        stop.cancel();
        assert!(
            Document::load(&dir)
                .unwrap()
                .commit(dir.clone(), approved.clone(), stop, lock.clone())
                .await
                .is_none()
        );
        assert_eq!(fs::read(&file).unwrap(), edited);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        let saved = Document::load(&dir)
            .unwrap()
            .commit(dir.clone(), approved.clone(), Default::default(), lock)
            .await
            .unwrap();
        assert_eq!(approved, saved.value);
        assert!(!saved.private);
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o640
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
