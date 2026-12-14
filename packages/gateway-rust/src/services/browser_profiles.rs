//! Per-owner browser profiles and exclusive runtime leases (mirrors `services/browser-profiles.ts`).

use crate::text::js_trim;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfile {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfileSettings {
    pub profiles: Vec<BrowserProfile>,
    pub agents: Option<String>,
    pub teams: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileUse {
    Agents,
    Teams,
    Private,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileTarget {
    Agents,
    Teams,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileChange {
    Create {
        name: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Select {
        target: ProfileTarget,
        id: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileAction {
    Change(ProfileChange),
    Open { id: String, store: bool },
    Close { id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileError {
    Conflict(String),
    Io(String),
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict(message) | Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ProfileError {}

/// Exclusive lease on a browser profile volume. Releasing explicitly or dropping
/// clears the in-memory lock so failed starts cannot strand a profile.
pub struct BrowserProfileLease {
    key: String,
    locks: Arc<Mutex<HashMap<String, ProfileUse>>>,
    released: AtomicBool,
}

impl BrowserProfileLease {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn release(&self) {
        if !self.released.swap(true, Ordering::AcqRel) {
            self.locks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.key);
        }
    }
}

impl Drop for BrowserProfileLease {
    fn drop(&mut self) {
        self.release();
    }
}

/// Only trusted Rust launch paths can construct this capability; JSON surface
/// options cannot deserialize it or supply a volume name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserProfileRequest {
    pub owner: String,
    pub use_kind: ProfileTarget,
    pub profile_id: Option<String>,
}

#[derive(Clone)]
pub struct BrowserProfiles {
    directory: PathBuf,
    locks: Arc<Mutex<HashMap<String, ProfileUse>>>,
}

impl BrowserProfiles {
    pub fn new(state_dir: impl AsRef<Path>) -> Self {
        Self::in_directory(state_dir.as_ref().join("browser-profiles"))
    }

    pub fn in_directory(directory: PathBuf) -> Self {
        Self {
            directory,
            locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn file(&self, owner: &str) -> PathBuf {
        let hash = hex::encode(Sha256::digest(owner.as_bytes()));
        self.directory.join(format!("{hash}.json"))
    }

    fn key(&self, owner: &str, profile: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.file(owner).to_string_lossy().as_bytes());
        hasher.update(profile.as_bytes());
        hex::encode(hasher.finalize())
    }

    pub fn read(&self, owner: &str) -> Result<BrowserProfileSettings, ProfileError> {
        let path = self.file(owner);
        if !path.exists() {
            return Ok(BrowserProfileSettings::default());
        }
        let raw = fs::read_to_string(&path).map_err(|e| ProfileError::Io(e.to_string()))?;
        let parsed: BrowserProfileSettings =
            serde_json::from_str(&raw).map_err(|e| ProfileError::Io(e.to_string()))?;
        validate_settings(&parsed)?;
        Ok(parsed)
    }

    pub fn busy(&self, owner: &str, profile: &str) -> Option<ProfileUse> {
        let key = self.key(owner, profile);
        self.locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .copied()
    }

    pub fn update(&self, owner: &str, change: ProfileChange) -> Result<(), ProfileError> {
        let mut state = self.read(owner)?;
        match change {
            ProfileChange::Select { target, id } => {
                if let Some(ref target_id) = id
                    && !state.profiles.iter().any(|p| p.id == *target_id)
                {
                    return Err(ProfileError::Conflict("Profile not found.".into()));
                }
                match target {
                    ProfileTarget::Agents => state.agents = id,
                    ProfileTarget::Teams => state.teams = id,
                }
            }
            ProfileChange::Rename { id, name } => {
                let Some(idx) = state.profiles.iter().position(|p| p.id == id) else {
                    return Err(ProfileError::Conflict("Profile not found.".into()));
                };
                let lowered = name.to_lowercase();
                if state
                    .profiles
                    .iter()
                    .enumerate()
                    .any(|(i, p)| i != idx && p.name.to_lowercase() == lowered)
                {
                    return Err(ProfileError::Conflict(
                        "Choose a different profile name.".into(),
                    ));
                }
                state.profiles[idx].name = name;
            }
            ProfileChange::Create { name } => {
                let lowered = name.to_lowercase();
                if state
                    .profiles
                    .iter()
                    .any(|p| p.name.to_lowercase() == lowered)
                {
                    return Err(ProfileError::Conflict(
                        "Choose a different profile name.".into(),
                    ));
                }
                state.profiles.push(BrowserProfile {
                    id: Uuid::new_v4().to_string(),
                    name,
                });
            }
        }
        self.write_atomic(owner, &state)
    }

    pub fn acquire(
        &self,
        owner: &str,
        use_kind: ProfileUse,
        requested: Option<&str>,
    ) -> Result<Option<BrowserProfileLease>, ProfileError> {
        let state = self.read(owner)?;
        let selected = match use_kind {
            ProfileUse::Private => requested,
            ProfileUse::Agents => requested.or(state.agents.as_deref()),
            ProfileUse::Teams => requested.or(state.teams.as_deref()),
        };
        if selected.is_none() && use_kind != ProfileUse::Private {
            return Ok(None);
        }
        let Some(profile_id) = selected else {
            return Err(ProfileError::Conflict("Profile not found.".into()));
        };
        if !state.profiles.iter().any(|p| p.id == profile_id) {
            return Err(ProfileError::Conflict("Profile not found.".into()));
        }
        let key = self.key(owner, profile_id);
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        if locks.contains_key(&key) {
            return Err(ProfileError::Conflict(
                "This profile is busy. Close its current browser before opening it again.".into(),
            ));
        }
        locks.insert(key.clone(), use_kind);
        Ok(Some(BrowserProfileLease {
            key,
            locks: self.locks.clone(),
            released: AtomicBool::new(false),
        }))
    }

    fn write_atomic(
        &self,
        owner: &str,
        state: &BrowserProfileSettings,
    ) -> Result<(), ProfileError> {
        fs::create_dir_all(&self.directory).map_err(|e| ProfileError::Io(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.directory, fs::Permissions::from_mode(0o700));
        }
        let path = self.file(owner);
        let temp = PathBuf::from(format!("{}.{}", path.to_string_lossy(), Uuid::new_v4()));
        let bytes = serde_json::to_vec(state).map_err(|e| ProfileError::Io(e.to_string()))?;
        {
            #[cfg(unix)]
            let mut file = {
                use std::os::unix::fs::OpenOptionsExt;
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&temp)
                    .map_err(|e| ProfileError::Io(e.to_string()))?
            };
            #[cfg(not(unix))]
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .map_err(|e| ProfileError::Io(e.to_string()))?;
            file.write_all(&bytes)
                .map_err(|e| ProfileError::Io(e.to_string()))?;
        }
        fs::rename(&temp, &path).map_err(|e| {
            let _ = fs::remove_file(&temp);
            ProfileError::Io(e.to_string())
        })
    }
}

pub fn is_valid_uuid(value: &str) -> bool {
    value.len() == 36 && Uuid::try_parse_ascii(value.as_bytes()).is_ok()
}

pub fn parse_profile_name(value: &Value) -> Option<String> {
    let raw = value.as_str()?;
    let trimmed = js_trim(raw);
    let len = trimmed.encode_utf16().count();
    if len == 0 || len > 64 {
        return None;
    }
    Some(trimmed.to_owned())
}

pub fn parse_profile_action(body: &Value) -> Option<ProfileAction> {
    let obj = body.as_object()?;
    match obj.get("action")?.as_str()? {
        "create" => {
            let name = parse_profile_name(obj.get("name")?)?;
            Some(ProfileAction::Change(ProfileChange::Create { name }))
        }
        "rename" => {
            let id = obj.get("id")?.as_str()?;
            if !is_valid_uuid(id) {
                return None;
            }
            let name = parse_profile_name(obj.get("name")?)?;
            Some(ProfileAction::Change(ProfileChange::Rename {
                id: id.to_owned(),
                name,
            }))
        }
        "select" => {
            let target = match obj.get("target")?.as_str()? {
                "agents" => ProfileTarget::Agents,
                "teams" => ProfileTarget::Teams,
                _ => return None,
            };
            let id = match obj.get("id")? {
                Value::Null => None,
                Value::String(s) if is_valid_uuid(s) => Some(s.clone()),
                _ => return None,
            };
            Some(ProfileAction::Change(ProfileChange::Select { target, id }))
        }
        "open" => {
            let id = obj.get("id")?.as_str()?;
            if !is_valid_uuid(id) {
                return None;
            }
            let store = match obj.get("store") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return None,
            };
            Some(ProfileAction::Open {
                id: id.to_owned(),
                store,
            })
        }
        "close" => {
            let id = obj.get("id")?.as_str()?;
            if !is_valid_uuid(id) {
                return None;
            }
            Some(ProfileAction::Close { id: id.to_owned() })
        }
        _ => None,
    }
}

fn validate_settings(settings: &BrowserProfileSettings) -> Result<(), ProfileError> {
    for profile in &settings.profiles {
        if !is_valid_uuid(&profile.id) {
            return Err(ProfileError::Io("Stored browser profile id invalid".into()));
        }
        let trimmed = js_trim(&profile.name);
        let len = trimmed.encode_utf16().count();
        if len == 0 || len > 64 {
            return Err(ProfileError::Io(
                "Stored browser profile name invalid".into(),
            ));
        }
    }
    if let Some(id) = settings.agents.as_deref()
        && !is_valid_uuid(id)
    {
        return Err(ProfileError::Io("Stored agents profile id invalid".into()));
    }
    if let Some(id) = settings.teams.as_deref()
        && !is_valid_uuid(id)
    {
        return Err(ProfileError::Io("Stored teams profile id invalid".into()));
    }
    Ok(())
}
