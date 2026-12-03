//! Plugin REST operations on the shared `plugins` table.
//!
//! Mirrors the Node `PluginManager` record operations: list, get, configure,
//! disable and uninstall, plus manifest discovery in the extensions directory.
//! Records and discovery reuse the hardened `plugins::manager` store and confined
//! scanner. Plugin code is never imported or executed here, so enabling (which
//! loads a plugin's module) is refused without changing the record, and a scan
//! records discovered manifests without loading enabled plugins.
use crate::db::worker::DatabaseWorker;
use crate::plugins::{
    contracts::{InstalledPlugin, PluginStatus},
    manager::{self, Limits, Operation, PluginStore},
};
use crate::routes::plugins::{PluginError, PluginManagerPort, PluginOperation};
use serde_json::{Map, Value};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Mutex;

/// One scan of the extensions directory must finish within this budget.
const SCAN_BUDGET: Duration = Duration::from_secs(30);
/// Same ceiling the plugin store applies when it reads configuration back.
const MAX_CONFIG_BYTES: usize = 262_144;

pub struct PluginRegistry {
    store: PluginStore,
    extensions_dir: Option<PathBuf>,
    mutations: Mutex<()>,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn failure(error: crate::plugins::contracts::PluginError) -> PluginError {
    match error {
        crate::plugins::contracts::PluginError::Error(message) => PluginError::Message(message),
        crate::plugins::contracts::PluginError::Thrown(value) => PluginError::Thrown(value),
    }
}

fn not_found(id: &str) -> PluginError {
    PluginError::Message(format!("Plugin '{id}' not found"))
}

fn json(plugin: &InstalledPlugin) -> Result<Value, PluginError> {
    serde_json::to_value(plugin).map_err(|error| PluginError::Message(error.to_string()))
}

impl PluginRegistry {
    pub fn new(database: DatabaseWorker, extensions_dir: Option<PathBuf>) -> Self {
        Self {
            store: PluginStore { database },
            extensions_dir,
            mutations: Mutex::new(()),
        }
    }

    async fn installed(&self, id: &str) -> Result<Option<InstalledPlugin>, PluginError> {
        self.store.get(id).await.map_err(failure)
    }

    /// Node `syncAndLoad` without the load step: a new manifest is recorded as
    /// installed, a changed version or path refreshes the metadata, and status,
    /// configuration and install time are kept.
    async fn sync(&self) -> Result<(), PluginError> {
        let Some(root) = self.extensions_dir.clone() else {
            return Ok(());
        };
        let operation = Operation::new(SCAN_BUDGET);
        let scan = operation.clone();
        let discovered = tokio::task::spawn_blocking(move || {
            manager::discover(&[root], &Limits::default(), &scan)
        })
        .await
        .map_err(|error| PluginError::Message(error.to_string()))?
        .map_err(failure)?;
        for plugin in discovered {
            operation.check().map_err(failure)?;
            let manifest = &plugin.manifest;
            let text = |key: &str| manifest[key].as_str().map(str::to_owned);
            let path = plugin.directory.to_string_lossy().into_owned();
            let version = text("version").unwrap_or_else(|| "0.0.0".into());
            let display_name = text("displayName").unwrap_or_else(|| plugin.id().into());
            let row = match self.installed(plugin.id()).await? {
                None => {
                    let now = now();
                    InstalledPlugin {
                        id: plugin.id().into(),
                        display_name,
                        version,
                        description: text("description"),
                        author: text("author"),
                        path,
                        status: PluginStatus::Installed,
                        config: Map::new(),
                        error: None,
                        installed_at: now.clone(),
                        updated_at: now,
                    }
                }
                Some(existing) if existing.version != version || existing.path != path => {
                    InstalledPlugin {
                        display_name,
                        version,
                        description: text("description"),
                        author: text("author"),
                        path,
                        updated_at: now(),
                        ..existing
                    }
                }
                Some(_) => continue,
            };
            self.store.put(row).await.map_err(failure)?;
        }
        Ok(())
    }

    pub async fn apply(&self, operation: PluginOperation) -> Result<Value, PluginError> {
        // Keep read-modify-write operations ordered across requests. A scan
        // must preserve config and status edits, and disable must not restore a
        // record removed while it reads the previous state.
        let _mutation = match &operation {
            PluginOperation::Disable(_)
            | PluginOperation::Uninstall(_)
            | PluginOperation::SetConfig(..)
            | PluginOperation::SyncAndLoad => Some(self.mutations.lock().await),
            _ => None,
        };
        match operation {
            PluginOperation::List => {
                let plugins = self.store.list().await.map_err(failure)?;
                plugins
                    .iter()
                    .map(json)
                    .collect::<Result<Vec<_>, _>>()
                    .map(Value::Array)
            }
            PluginOperation::Get(id) => match self.installed(&id).await? {
                Some(plugin) => json(&plugin),
                None => Ok(Value::Null),
            },
            PluginOperation::GetConfig(id) => Ok(Value::Object(
                self.installed(&id)
                    .await?
                    .map(|plugin| plugin.config)
                    .unwrap_or_default(),
            )),
            PluginOperation::Enable(id) => {
                if self.installed(&id).await?.is_none() {
                    return Err(not_found(&id));
                }
                // Enabling imports and runs the plugin module; the record is left unchanged.
                Err(PluginError::Message(format!(
                    "Plugin '{id}' cannot be enabled: the Rust gateway does not execute plugin code"
                )))
            }
            PluginOperation::Disable(id) => {
                let mut plugin = self.installed(&id).await?.ok_or_else(|| not_found(&id))?;
                plugin.status = PluginStatus::Disabled;
                plugin.error = None;
                plugin.updated_at = now();
                self.store.put(plugin.clone()).await.map_err(failure)?;
                json(&plugin)
            }
            PluginOperation::Uninstall(id) => {
                self.store.remove(&id).await.map_err(failure)?;
                Ok(Value::Null)
            }
            PluginOperation::SetConfig(id, config) => {
                if self.installed(&id).await?.is_none() {
                    return Err(not_found(&id));
                }
                let mut values = Map::new();
                for (key, raw) in config {
                    let value = serde_json::from_str(raw.get())
                        .map_err(|error| PluginError::Message(error.to_string()))?;
                    values.insert(key, value);
                }
                self.store
                    .set_config(&id, values, MAX_CONFIG_BYTES)
                    .await
                    .map_err(failure)?;
                Ok(Value::Null)
            }
            PluginOperation::SyncAndLoad => {
                self.sync().await?;
                Ok(Value::Null)
            }
        }
    }

    pub fn port(self) -> PluginManagerPort {
        let registry = Arc::new(self);
        Arc::new(move |operation| {
            let registry = registry.clone();
            Box::pin(async move { registry.apply(operation).await })
        })
    }
}
