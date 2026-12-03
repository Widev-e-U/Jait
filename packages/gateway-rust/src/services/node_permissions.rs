//! Deny-by-default capability persistence. No node transport or consent bypass is exposed.
use super::{
    node_credentials::{self, NodeCredentialsService},
    storage::Storage,
};
use icu_normalizer::ComposingNormalizer;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, sync::LazyLock};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeCapability {
    Terminal,
    Filesystem,
    Screen,
    Input,
    Voice,
    Browser,
    Camera,
    Network,
    Agent,
    Update,
}
pub const NODE_CAPABILITIES: [NodeCapability; 10] = [
    NodeCapability::Terminal,
    NodeCapability::Filesystem,
    NodeCapability::Screen,
    NodeCapability::Input,
    NodeCapability::Voice,
    NodeCapability::Browser,
    NodeCapability::Camera,
    NodeCapability::Network,
    NodeCapability::Agent,
    NodeCapability::Update,
];
impl NodeCapability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Filesystem => "filesystem",
            Self::Screen => "screen",
            Self::Input => "input",
            Self::Voice => "voice",
            Self::Browser => "browser",
            Self::Camera => "camera",
            Self::Network => "network",
            Self::Agent => "agent",
            Self::Update => "update",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        NODE_CAPABILITIES.into_iter().find(|c| c.as_str() == value)
    }
}
pub fn is_node_capability(value: &Value) -> bool {
    value.as_str().and_then(NodeCapability::parse).is_some()
}
pub type NodePermissions = BTreeMap<NodeCapability, bool>;
#[derive(Deserialize)]
pub struct NodeHello {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodePermissionRecord {
    pub node_id: String,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub role: Option<String>,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub permissions: NodePermissions,
}
pub(crate) enum PairedNodeReservation {
    Registered,
    Forbidden,
    NameTaken,
}

fn device_name_taken(db: &Connection, hello: &NodeHello, user_id: &str) -> rusqlite::Result<bool> {
    let Some(name) = &hello.name else {
        return Ok(false);
    };
    let key = name.to_lowercase();
    let mut query =
        db.prepare("SELECT name FROM nodes WHERE user_id=? AND node_id<>? AND name IS NOT NULL")?;
    for name in query.query_map(params![user_id, hello.id], |row| row.get::<_, String>(0))? {
        if normalize_device_name(&name?).to_lowercase() == key {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn normalize_device_name(value: &str) -> String {
    // ECMAScript whitespace: Unicode space separators, line terminators and BOM.
    static WHITESPACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[\p{Zs}\t-\r\x{2028}\x{2029}\x{FEFF}]+").expect("device name whitespace")
    });
    let normalized = ComposingNormalizer::new_nfkc().normalize(value);
    WHITESPACE
        .replace_all(&normalized, " ")
        .trim_matches(' ')
        .to_owned()
}

pub(crate) fn is_allowed_device_name(name: &str) -> bool {
    static DISALLOWED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\p{C}|^(?:gateway|mobile|desktop \((?:win32|win64|windows|macintel|macppc|mac68k|macos|darwin|linux(?: [^)]+)?|x11)?\))$")
            .expect("reserved device names")
    });
    !name.is_empty()
        && name.encode_utf16().count() <= 64
        && !DISALLOWED.is_match(&name.to_lowercase())
}

pub struct NodePermissionsService<'a> {
    storage: Option<Storage<'a>>,
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|v| v != 0.0),
        Value::String(v) => !v.is_empty(),
        _ => true,
    }
}
impl<'a> NodePermissionsService<'a> {
    pub fn new(db: Option<&'a Connection>) -> Self {
        Self {
            storage: db.map(|db| Storage { db, time: None }),
        }
    }
    pub fn with_time(db: Option<&'a Connection>, now: &'a str) -> Self {
        Self {
            storage: db.map(|db| Storage {
                db,
                time: Some(now),
            }),
        }
    }
    pub fn ensure_node_seen(&self, hello: &NodeHello, now: Option<&str>) -> rusqlite::Result<()> {
        let storage = self.storage.as_ref().ok_or(rusqlite::Error::InvalidQuery)?;
        let now = now
            .map(String::from)
            .map(Ok)
            .unwrap_or_else(|| storage.now())?;
        let transaction = storage.db.unchecked_transaction()?;
        let exists = transaction
            .query_row(
                "SELECT node_id FROM nodes WHERE node_id=?",
                [&hello.id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .is_some();
        if !exists {
            transaction.execute("INSERT INTO nodes(node_id,name,platform,role,first_seen_at,last_seen_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?)", params![hello.id,hello.name,hello.platform,hello.role.as_deref().unwrap_or("remote"),now,now,now,now])?;
            for capability in NODE_CAPABILITIES {
                transaction.execute("INSERT INTO node_permissions(node_id,capability,granted,updated_at) VALUES(?,?,0,?)", params![hello.id,capability.as_str(),now])?;
            }
        } else {
            transaction.execute(
                "UPDATE nodes SET last_seen_at=?,updated_at=? WHERE node_id=?",
                params![now, now, hello.id],
            )?;
        }
        transaction.commit()
    }
    /// Refreshes only an existing paired node. Authorization, name reservation
    /// and the metadata write share an immediate transaction. Grants are independent.
    pub(crate) fn reserve_paired_node(
        &self,
        hello: &NodeHello,
        token: &str,
        user_id: &str,
    ) -> rusqlite::Result<PairedNodeReservation> {
        let storage = self.storage.as_ref().ok_or(rusqlite::Error::InvalidQuery)?;
        let transaction = rusqlite::Transaction::new_unchecked(
            storage.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let resolved = NodeCredentialsService::new(Some(&transaction)).resolve_active(token)?;
        if !resolved
            .is_some_and(|identity| identity.node_id == hello.id && identity.user_id == user_id)
        {
            return Ok(PairedNodeReservation::Forbidden);
        }
        if device_name_taken(&transaction, hello, user_id)? {
            return Ok(PairedNodeReservation::NameTaken);
        }
        let now = storage.now()?;
        transaction.execute(
            "UPDATE nodes SET name=?,platform=?,role=?,last_seen_at=?,updated_at=? WHERE node_id=? AND user_id=?",
            params![hello.name, hello.platform, hello.role, now, now, hello.id, user_id],
        )?;
        transaction.commit()?;
        Ok(PairedNodeReservation::Registered)
    }

    /// Claim a new node or refresh an owned node and issue its credential atomically.
    pub(crate) fn enroll_node(
        &self,
        hello: &NodeHello,
        user_id: &str,
        expires_at: u64,
    ) -> Result<Result<String, &'static str>, node_credentials::Error> {
        let storage = self.storage.as_ref().ok_or(rusqlite::Error::InvalidQuery)?;
        let tx = rusqlite::Transaction::new_unchecked(
            storage.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if !std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .is_ok_and(|now| now.as_secs() < expires_at)
        {
            return Ok(Err("NODE_FORBIDDEN"));
        }
        let owner: Option<Option<String>> = tx
            .query_row(
                "SELECT user_id FROM nodes WHERE node_id=?",
                [&hello.id],
                |row| row.get(0),
            )
            .optional()?;
        // Existing unowned records may carry pre-existing grants. Require an explicit binding.
        if owner
            .as_ref()
            .is_some_and(|owner| owner.as_deref() != Some(user_id))
        {
            return Ok(Err("NODE_FORBIDDEN"));
        }
        if device_name_taken(&tx, hello, user_id)? {
            return Ok(Err("DEVICE_NAME_TAKEN"));
        }
        let now = storage.now()?;
        if owner.is_none() {
            tx.execute(
                "INSERT INTO nodes(node_id,user_id,name,platform,role,first_seen_at,last_seen_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)",
                params![hello.id,user_id,hello.name,hello.platform,hello.role,now,now,now,now],
            )?;
            for capability in NODE_CAPABILITIES {
                tx.execute("INSERT INTO node_permissions(node_id,capability,granted,updated_at) VALUES(?,?,0,?)", params![hello.id,capability.as_str(),now])?;
            }
        } else {
            tx.execute(
                "UPDATE nodes SET name=?,platform=?,role=?,last_seen_at=?,updated_at=? WHERE node_id=? AND user_id=?",
                params![hello.name, hello.platform, hello.role, now, now, hello.id, user_id],
            )?;
        }
        let Some(credential) = NodeCredentialsService::issue_for_owner(&tx, &hello.id, user_id)?
        else {
            return Ok(Err("NODE_FORBIDDEN"));
        };
        tx.commit()?;
        Ok(Ok(credential))
    }

    pub fn is_granted(&self, node: &str, capability: NodeCapability) -> bool {
        self.storage.as_ref().and_then(|s| {
            s.db.query_row(
                "SELECT granted FROM node_permissions WHERE node_id=? AND capability=?",
                params![node, capability.as_str()],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
        }) == Some(1)
    }
    pub fn get_permissions(&self, node: &str) -> NodePermissions {
        NODE_CAPABILITIES
            .into_iter()
            .map(|c| (c, self.is_granted(node, c)))
            .collect()
    }
    pub fn list_node_permissions(&self) -> Vec<NodePermissionRecord> {
        let Some(storage) = &self.storage else {
            return vec![];
        };
        (|| -> rusqlite::Result<Vec<NodePermissionRecord>> {
            storage
                .db
                .prepare("SELECT node_id,name,platform,role,first_seen_at,last_seen_at FROM nodes")?
                .query_map([], |r| {
                    let id: String = r.get(0)?;
                    Ok(NodePermissionRecord {
                        permissions: self.get_permissions(&id),
                        node_id: id,
                        name: r.get(1)?,
                        platform: r.get(2)?,
                        role: r.get(3)?,
                        first_seen_at: r.get(4)?,
                        last_seen_at: r.get(5)?,
                    })
                })?
                .collect()
        })()
        .unwrap_or_default()
    }
    pub fn forget_node(&self, node: &str) -> rusqlite::Result<bool> {
        let Some(storage) = &self.storage else {
            return Ok(false);
        };
        let transaction = storage.db.unchecked_transaction()?;
        if transaction
            .query_row("SELECT node_id FROM nodes WHERE node_id=?", [node], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .is_none()
        {
            return Ok(false);
        }
        transaction.execute("DELETE FROM node_permissions WHERE node_id=?", [node])?;
        transaction.execute("DELETE FROM nodes WHERE node_id=?", [node])?;
        transaction.commit()?;
        Ok(true)
    }
    pub fn update_permissions(
        &self,
        node: &str,
        grants: &Map<String, Value>,
        now: Option<&str>,
    ) -> NodePermissions {
        if let Some(storage) = &self.storage {
            let now = now
                .map(String::from)
                .map(Ok)
                .unwrap_or_else(|| storage.now());
            if let Ok(now) = now {
                for (key, value) in grants {
                    if NodeCapability::parse(key).is_some() {
                        let _=storage.db.execute("INSERT INTO node_permissions(node_id,capability,granted,updated_at) VALUES(?,?,?,?) ON CONFLICT(node_id,capability) DO UPDATE SET granted=excluded.granted,updated_at=excluded.updated_at",params![node,key,i64::from(truthy(value)),now]);
                    }
                }
            }
        }
        self.get_permissions(node)
    }
    pub fn log_denied(&self, node: &str, capability: NodeCapability, detail: &str) {
        let Some(storage) = &self.storage else { return };
        if let Ok(now) = storage.now() {
            let _=storage.db.execute("INSERT INTO consent_log(id,action_id,tool_name,decision,decided_at,decided_via) VALUES(?,?,?,'rejected',?,'auto')",params![crate::db::identifiers::uuidv7().to_string(),format!("node-permission:{node}:{}",capability.as_str()),format!("node.{}",capability.as_str()),now]);
        }
        eprintln!("[node-permissions] {detail}");
    }
}

#[cfg(test)]
mod registration_tests {
    use super::*;

    #[test]
    fn node_creation_rolls_back_when_default_grants_fail() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE nodes(node_id TEXT PRIMARY KEY, name TEXT, platform TEXT, role TEXT, first_seen_at TEXT, last_seen_at TEXT, created_at TEXT, updated_at TEXT); CREATE TABLE node_permissions(node_id TEXT, capability TEXT, granted INTEGER, updated_at TEXT); CREATE TRIGGER fail_grant BEFORE INSERT ON node_permissions BEGIN SELECT RAISE(ABORT, 'failure'); END;").unwrap();
        let hello = NodeHello {
            id: "n".into(),
            name: None,
            platform: None,
            role: None,
        };
        assert!(
            NodePermissionsService::new(Some(&db))
                .ensure_node_seen(&hello, Some("now"))
                .is_err()
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        db.execute_batch("DROP TRIGGER fail_grant").unwrap();
        NodePermissionsService::new(Some(&db))
            .ensure_node_seen(&hello, Some("now"))
            .unwrap();
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM node_permissions WHERE granted=0",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            NODE_CAPABILITIES.len() as i64
        );
    }
}
