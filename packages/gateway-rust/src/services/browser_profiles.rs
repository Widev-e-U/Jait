//! Per-user browser profile storage and exclusive runtime locks.
//! Mirrors `packages/gateway/src/services/browser-profiles.ts`.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileUse {
    Agents,
    Teams,
    Private,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfileEntry {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfilesState {
    pub profiles: Vec<BrowserProfileEntry>,
    pub agents: Option<String>,
    pub teams: Option<String>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileTarget {
    Agents,
    Teams,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileError {
    Conflict(String),
    Io(String),
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict(msg) | Self::Io(msg) => f.write_str(msg),
        }
    }
}

pub struct ProfileLease {
    pub key: String,
    locks: Arc<Mutex<HashMap<String, ProfileUse>>>,
    released: Mutex<bool>,
}

impl ProfileLease {
    pub fn release(&self) {
        let mut done = self.released.lock().unwrap_or_else(|e| e.into_inner());
        if !*done {
            *done = true;
            if let Ok(mut guard) = self.locks.lock() {
                guard.remove(&self.key);
            }
        }
    }
}

impl Drop for ProfileLease {
    fn drop(&mut self) {
        self.release();
    }
}

#[derive(Clone)]
pub struct BrowserProfiles {
    directory: PathBuf,
    writes: Arc<Mutex<()>>,
    locks: Arc<Mutex<HashMap<String, ProfileUse>>>,
}

impl BrowserProfiles {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            directory: state_dir.join("browser-profiles"),
            writes: Arc::new(Mutex::new(())),
            locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn file(&self, owner: &str) -> PathBuf {
        let hash = hex::encode(Sha256::digest(owner.as_bytes()));
        self.directory.join(format!("{hash}.json"))
    }

    fn key(&self, owner: &str, profile_id: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.file(owner).to_string_lossy().as_bytes());
        hasher.update(profile_id.as_bytes());
        hex::encode(hasher.finalize())
    }

    pub fn read(&self, owner: &str) -> Result<BrowserProfilesState, ProfileError> {
        let path = self.file(owner);
        if !path.exists() {
            return Ok(BrowserProfilesState::default());
        }
        let raw = fs::read_to_string(&path).map_err(|e| ProfileError::Io(e.to_string()))?;
        let state: BrowserProfilesState =
            serde_json::from_str(&raw).map_err(|e| ProfileError::Io(e.to_string()))?;
        Ok(state)
    }

    pub fn busy(&self, owner: &str, profile_id: &str) -> Option<ProfileUse> {
        let key = self.key(owner, profile_id);
        self.locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .copied()
    }

    pub fn update(&self, owner: &str, change: ProfileChange) -> Result<(), ProfileError> {
        let _write = self.writes.lock().unwrap_or_else(|e| e.into_inner());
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
            ProfileChange::Create { name } => {
                if state
                    .profiles
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(&name))
                {
                    return Err(ProfileError::Conflict(
                        "Choose a different profile name.".into(),
                    ));
                }
                state.profiles.push(BrowserProfileEntry {
                    id: Uuid::new_v4().to_string(),
                    name,
                });
            }
            ProfileChange::Rename { id, name } => {
                if !state.profiles.iter().any(|p| p.id == id) {
                    return Err(ProfileError::Conflict("Profile not found.".into()));
                }
                if state
                    .profiles
                    .iter()
                    .any(|p| p.id != id && p.name.eq_ignore_ascii_case(&name))
                {
                    return Err(ProfileError::Conflict(
                        "Choose a different profile name.".into(),
                    ));
                }
                if let Some(entry) = state.profiles.iter_mut().find(|p| p.id == id) {
                    entry.name = name;
                }
            }
        }
        fs::create_dir_all(&self.directory).map_err(|e| ProfileError::Io(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.directory, fs::Permissions::from_mode(0o700));
        }
        let path = self.file(owner);
        let temp = self.directory.join(format!(
            "{}.{}.tmp",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("profile"),
            Uuid::new_v4()
        ));
        let payload = serde_json::to_vec(&state).map_err(|e| ProfileError::Io(e.to_string()))?;
        fs::write(&temp, payload).map_err(|e| ProfileError::Io(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&temp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&temp, &path).map_err(|e| {
            let _ = fs::remove_file(&temp);
            ProfileError::Io(e.to_string())
        })?;
        Ok(())
    }

    pub fn acquire(
        &self,
        owner: &str,
        profile_use: ProfileUse,
        requested: Option<&str>,
    ) -> Result<Option<ProfileLease>, ProfileError> {
        let state = self.read(owner)?;
        let selected = match profile_use {
            ProfileUse::Private => requested.map(str::to_owned),
            ProfileUse::Agents => requested.map(str::to_owned).or(state.agents),
            ProfileUse::Teams => requested.map(str::to_owned).or(state.teams),
        };
        let Some(profile_id) = selected else {
            return if profile_use == ProfileUse::Private {
                Err(ProfileError::Conflict("Profile not found.".into()))
            } else {
                Ok(None)
            };
        };
        if !state.profiles.iter().any(|p| p.id == profile_id) {
            return Err(ProfileError::Conflict("Profile not found.".into()));
        }
        let key = self.key(owner, &profile_id);
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        if locks.contains_key(&key) {
            return Err(ProfileError::Conflict(
                "This profile is busy. Close its current browser before opening it again.".into(),
            ));
        }
        locks.insert(key.clone(), profile_use);
        Ok(Some(ProfileLease {
            key,
            locks: self.locks.clone(),
            released: Mutex::new(false),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_isolation_and_exclusive_leases() {
        let dir = std::env::temp_dir().join(format!("jait-browser-profiles-{}", Uuid::new_v4()));
        let profiles = BrowserProfiles::new(&dir);
        profiles
            .update(
                "alice",
                ProfileChange::Create {
                    name: "Work".into(),
                },
            )
            .unwrap();
        let state = profiles.read("alice").unwrap();
        assert_eq!(state.profiles.len(), 1);
        let id = state.profiles[0].id.clone();
        assert!(profiles.read("bob").unwrap().profiles.is_empty());
        assert!(matches!(
            profiles.update(
                "bob",
                ProfileChange::Select {
                    target: ProfileTarget::Agents,
                    id: Some(id.clone()),
                },
            ),
            Err(ProfileError::Conflict(_))
        ));
        let lease = profiles
            .acquire("alice", ProfileUse::Private, Some(&id))
            .unwrap()
            .unwrap();
        assert_eq!(profiles.busy("alice", &id), Some(ProfileUse::Private));
        assert!(matches!(
            profiles.acquire("alice", ProfileUse::Agents, Some(&id)),
            Err(ProfileError::Conflict(_))
        ));
        lease.release();
        assert_eq!(profiles.busy("alice", &id), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
