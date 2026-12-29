//! Owner-approved reauthorization of the Linux gateway's existing speaker.
//! Only the signed-in personal chat and its one-use consent authorize issuance.
//! No caller-supplied path, account name or bearer is accepted.
use super::{AccountTools, Review, ToolExecutionContext, ToolResult, changed, failed, refused};
use crate::{
    security::{
        http_auth::{AuthUser, current_timestamp, sign_auth_token},
        scoped_file::ScopedFileRoot,
    },
    services::users::UserService,
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::Path,
};

const FILE: &str = "jait-voice-token.txt";
const MAX_BYTES: u64 = 8192;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorSession {
    sub: String,
    username: String,
    iat: u64,
    exp: u64,
}

fn unavailable() -> ToolResult {
    refused("No private, expired speaker session for this gateway owner was found.")
}

fn private_directory(state: &Path) -> io::Result<ScopedFileRoot> {
    let dir = ScopedFileRoot::open_canonical(state)?.open_directory(Path::new("secrets"))?;
    let meta = dir.metadata(Path::new("."))?;
    // SAFETY: geteuid has no preconditions.
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o7777 != 0o700 {
        return Err(io::Error::other("Expected a private secrets directory"));
    }
    Ok(dir)
}

// Check the historical binding only. This never returns an authenticated user,
// and the retired credential remains invalid on every authentication route.
fn matches_expired_record(token: &str, user: &AuthUser, key: &str) -> bool {
    let mut policy = Validation::new(Algorithm::HS256);
    // Expiration is required below in the opposite direction: a live login
    // must not be overwritten. Signature verification stays enabled.
    policy.validate_exp = false;
    let Ok(key) = DecodingKey::from_secret(key.as_bytes()) else {
        return false;
    };
    let Ok(record) = decode::<PriorSession>(token, &key, &policy) else {
        return false;
    };
    let old = record.claims;
    old.sub == user.id
        && old.username == user.username
        && old.iat.checked_add(7 * 86400) == Some(old.exp)
        && old.exp <= current_timestamp()
}

fn inspect(dir: &ScopedFileRoot, user: &AuthUser, key: &str) -> Result<Review, ToolResult> {
    let file = dir
        .open_regular(Path::new(FILE))
        .map_err(|_| unavailable())?;
    let meta = file.metadata().map_err(|_| unavailable())?;
    // SAFETY: geteuid has no preconditions. open_regular rejects links and special files.
    if meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o7777 != 0o600
        || meta.len() > MAX_BYTES
    {
        return Err(unavailable());
    }
    let mut contents = String::new();
    file.take(MAX_BYTES + 1)
        .read_to_string(&mut contents)
        .map_err(|_| unavailable())?;
    if contents.len() as u64 != meta.len() || !matches_expired_record(contents.trim(), user, key) {
        return Err(unavailable());
    }
    // Bind approval to the existing file even if an identical copy replaces it.
    let directory = dir.metadata(Path::new(".")).map_err(|_| unavailable())?;
    Ok(Review::new(
        &json!([
            directory.dev(),
            directory.ino(),
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec(),
            hex::encode(Sha256::digest(contents.as_bytes()))
        ]),
        None,
        Some("Local speaker on this gateway (secrets/jait-voice-token.txt)".into()),
    ))
}

fn owner(db: &Connection, ctx: &ToolExecutionContext) -> Result<AuthUser, ToolResult> {
    let stored = UserService::new(db)
        .find_by_id(&ctx.user_id)
        .map_err(|_| failed())?
        .ok_or_else(changed)?;
    Ok(AuthUser {
        id: stored.id,
        username: stored.username,
    })
}

impl AccountTools {
    pub(super) fn speaker_review(
        &self,
        db: &Connection,
        ctx: &ToolExecutionContext,
    ) -> Result<Review, ToolResult> {
        let dir = private_directory(&self.state_dir).map_err(|_| unavailable())?;
        inspect(&dir, &owner(db, ctx)?, &self.auth.signing_secret())
    }

    // Called only by the reviewed settings effect after it rechecks the
    // personal chat and gateway owner under the database transaction.
    pub(super) fn renew_speaker(
        &self,
        db: &Connection,
        ctx: &ToolExecutionContext,
        approved: &Review,
    ) -> Result<ToolResult, ToolResult> {
        let dir = private_directory(&self.state_dir).map_err(|_| changed())?;
        let user = owner(db, ctx)?;
        let key = self.auth.signing_secret();
        let fresh = sign_auth_token(&user, &key).map_err(|_| failed())?;
        dir.write_private_checked(
            Path::new(FILE),
            format!("{fresh}\n").as_bytes(),
            false,
            || {
                let current = private_directory(&self.state_dir)?;
                if !dir.same_directory(&current)?
                    || inspect(&current, &user, &key).as_ref().ok() != Some(approved)
                    || ctx.cancellation.is_cancelled()
                {
                    return Err(io::Error::other("Speaker approval changed"));
                }
                Ok(())
            },
        )
        .map_err(|_| changed())?;
        Ok(ToolResult::message(
            true,
            "Renewed the local speaker's Jait session.",
        ))
    }
}
