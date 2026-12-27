//! Node ownership and hashed revocable credentials. No implicit database discovery.
//! Repository calls are synchronous and belong on DatabaseWorker in HTTP adapters.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeIdentity {
    pub user_id: String,
    pub node_id: String,
}
pub struct NodeCredentialsService<'a> {
    db: Option<&'a Connection>,
    owners: HashMap<String, String>,
    credentials: HashMap<String, NodeIdentity>,
}
fn generate_token() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    Ok(format!("jait-node-{}", URL_SAFE_NO_PAD.encode(bytes)))
}

pub(crate) fn ensure_terminal_chat_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS rust_terminal_chat_credentials (
            token_hash TEXT PRIMARY KEY,
            node_credential_hash TEXT NOT NULL UNIQUE
                REFERENCES node_credentials(token_hash) ON DELETE CASCADE
        )",
    )
}

pub(crate) fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}
impl<'a> NodeCredentialsService<'a> {
    pub fn new(db: Option<&'a Connection>) -> Self {
        Self {
            db,
            owners: HashMap::new(),
            credentials: HashMap::new(),
        }
    }
    pub fn owner(&self, node_id: &str) -> rusqlite::Result<Option<String>> {
        match self.db {
            Some(db) => Ok(db
                .query_row(
                    "SELECT user_id FROM nodes WHERE node_id=?",
                    [node_id],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()),
            None => Ok(self.owners.get(node_id).cloned()),
        }
    }
    pub fn bind(&mut self, node_id: &str, user_id: &str) -> rusqlite::Result<bool> {
        if node_id.is_empty() || user_id.is_empty() {
            return Ok(false);
        }
        if let Some(db) = self.db {
            // Claim only an existing, unowned node or one already owned by this user.
            // A single conditional update prevents concurrent claims from overwriting
            // each other between an ownership read and the write.
            return Ok(db.execute(
                "UPDATE nodes SET user_id=? WHERE node_id=? AND (user_id IS NULL OR user_id='' OR user_id=?)",
                params![user_id, node_id, user_id],
            )? == 1);
        }
        if let Some(owner) = self.owner(node_id)?.filter(|v| !v.is_empty())
            && owner != user_id
        {
            return Ok(false);
        }
        self.owners.insert(node_id.into(), user_id.into());
        Ok(true)
    }
    pub fn issue(&mut self, node_id: &str, user_id: &str) -> Result<Option<String>, Error> {
        if node_id.is_empty() || user_id.is_empty() {
            return Ok(None);
        }
        if let Some(db) = self.db {
            // Ownership verification and credential insertion share the write lock.
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
            let credential = Self::issue_for_owner(&tx, node_id, user_id)?;
            tx.commit()?;
            return Ok(credential);
        }
        if self.owner(node_id)?.as_deref() != Some(user_id) {
            return Ok(None);
        }
        let token = generate_token()?;
        self.credentials.insert(
            digest(&token),
            NodeIdentity {
                node_id: node_id.into(),
                user_id: user_id.into(),
            },
        );
        Ok(Some(token))
    }

    pub(crate) fn issue_for_owner(
        tx: &rusqlite::Transaction<'_>,
        node_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, Error> {
        let owned: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM nodes n JOIN users u ON u.id=n.user_id WHERE n.node_id=? AND n.user_id=?)",
            params![node_id, user_id],
            |row| row.get(0),
        )?;
        if !owned {
            return Ok(None);
        }
        let token = generate_token()?;
        tx.execute("INSERT INTO node_credentials(token_hash,node_id,user_id,created_at) VALUES(?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",params![digest(&token),node_id,user_id])?;
        Ok(Some(token))
    }

    pub(crate) fn store_terminal_pairing(
        tx: &rusqlite::Transaction<'_>,
        node_id: &str,
        user_id: &str,
        node_hash: &str,
        chat_hash: &str,
    ) -> rusqlite::Result<bool> {
        let issued = tx.execute(
            "INSERT INTO node_credentials (token_hash, node_id, user_id, created_at)
             SELECT ?, n.node_id, n.user_id, strftime('%Y-%m-%dT%H:%M:%fZ','now')
             FROM nodes n JOIN users u ON u.id = n.user_id
             WHERE n.node_id = ? AND n.user_id = ?",
            params![node_hash, node_id, user_id],
        )?;
        if issued != 1 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO rust_terminal_chat_credentials (token_hash, node_credential_hash) VALUES (?, ?)",
            params![chat_hash, node_hash],
        )?;
        Ok(true)
    }

    /// The chat credential has a separate namespace and requires the paired device's live authority.
    pub(crate) fn resolve_terminal_chat(
        &self,
        token: &str,
    ) -> rusqlite::Result<Option<NodeIdentity>> {
        let Some(db) = self.db else { return Ok(None) };
        if !token.starts_with("jait-terminal-chat-") || token.len() != 62 {
            return Ok(None);
        }
        db.query_row(
            "SELECT c.user_id, c.node_id FROM rust_terminal_chat_credentials t
             JOIN node_credentials c ON c.token_hash = t.node_credential_hash
             JOIN nodes n ON n.node_id = c.node_id AND n.user_id = c.user_id
             JOIN users u ON u.id = c.user_id
             WHERE t.token_hash = ?",
            [digest(token)],
            |row| {
                Ok(NodeIdentity {
                    user_id: row.get(0)?,
                    node_id: row.get(1)?,
                })
            },
        )
        .optional()
    }

    pub fn resolve(&self, token: &str) -> rusqlite::Result<Option<NodeIdentity>> {
        let hash = digest(token);
        match self.db {
            // Resolve the credential and verify its owner in one SQLite snapshot.
            // Separate queries could accept a credential revoked between the reads.
            Some(db) => db
                .query_row(
                    "SELECT c.user_id,c.node_id FROM node_credentials c \
                     JOIN nodes n ON n.node_id=c.node_id AND n.user_id=c.user_id \
                     WHERE c.token_hash=? AND c.user_id <> '' AND c.node_id <> ''",
                    [hash],
                    |r| {
                        Ok(NodeIdentity {
                            user_id: r.get(0)?,
                            node_id: r.get(1)?,
                        })
                    },
                )
                .optional(),
            None => Ok(self
                .credentials
                .get(&hash)
                .filter(|identity| self.owners.get(&identity.node_id) == Some(&identity.user_id))
                .cloned()),
        }
    }

    /// Resolve a credential, current node owner, and live user in one SQLite snapshot.
    pub fn resolve_active(&self, token: &str) -> rusqlite::Result<Option<NodeIdentity>> {
        self.resolve_active_hash(&digest(token))
    }

    pub(crate) fn resolve_active_hash(&self, hash: &str) -> rusqlite::Result<Option<NodeIdentity>> {
        let Some(db) = self.db else { return Ok(None) };
        db.query_row(
            "SELECT c.user_id,c.node_id FROM node_credentials c \
             JOIN nodes n ON n.node_id=c.node_id AND n.user_id=c.user_id \
             JOIN users u ON u.id=c.user_id \
             WHERE c.token_hash=? AND c.user_id <> '' AND c.node_id <> ''",
            [hash],
            |r| {
                Ok(NodeIdentity {
                    user_id: r.get(0)?,
                    node_id: r.get(1)?,
                })
            },
        )
        .optional()
    }

    pub fn revoke(&mut self, node_id: &str, user_id: &str) -> rusqlite::Result<bool> {
        if node_id.is_empty() || user_id.is_empty() {
            return Ok(false);
        }
        if let Some(db) = self.db {
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
            let owned: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE node_id=? AND user_id=?)",
                params![node_id, user_id],
                |row| row.get(0),
            )?;
            if !owned {
                return Ok(false);
            }
            tx.execute("DELETE FROM node_credentials WHERE node_id=?", [node_id])?;
            tx.commit()?;
        } else if self.owner(node_id)?.as_deref() != Some(user_id) {
            return Ok(false);
        }
        self.credentials
            .retain(|_, credential| credential.node_id != node_id);
        Ok(true)
    }
}
