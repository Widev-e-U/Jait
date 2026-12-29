//! Device pairing state must be local to this user. In particular a different
//! user cannot supply a gateway URL, identity or credential by replacing a link.
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

const LIMIT: u64 = 16 * 1024;

fn unsafe_state() -> io::Error {
    io::Error::other(
        "Node state must use trusted directories and private, regular files owned by this user.",
    )
}

fn check(metadata: &fs::Metadata, directory: bool) -> io::Result<()> {
    if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err(unsafe_state());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions or failure case.
        if metadata.uid() != unsafe { libc::geteuid() }
            || (directory && metadata.mode() & 0o022 != 0)
            || (!directory && (metadata.nlink() != 1 || metadata.mode() & 0o077 != 0))
        {
            return Err(unsafe_state());
        }
    }
    Ok(())
}

pub(super) fn prepare(dir: &Path) -> io::Result<()> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(unsafe_state());
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
        // Reject links before creating any missing directories underneath one.
        for ancestor in dir.ancestors() {
            match fs::symlink_metadata(ancestor) {
                Ok(metadata) if !metadata.is_dir() => return Err(unsafe_state()),
                Ok(_) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
    }
    builder.recursive(true).create(dir)?;
    check(&fs::symlink_metadata(dir)?, true)?;
    let pairing = dir.join("node-pairings");
    builder.recursive(false);
    match builder.create(&pairing) {
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        other => other?,
    }
    check(&fs::symlink_metadata(&pairing)?, true)?;
    if let Some(id) = read(&dir.join("node-id"))? {
        let id = id.trim();
        if id.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        {
            return Err(unsafe_state());
        }
    }
    Ok(())
}

pub(super) fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => check(&metadata, false)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    check(&opened, false)?;
    if opened.len() > LIMIT {
        return Err(unsafe_state());
    }
    let mut data = String::new();
    file.take(LIMIT + 1).read_to_string(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(unsafe_state());
    }
    Ok(Some(data))
}

pub(super) fn connection(path: &Path) -> io::Result<Option<super::Connection>> {
    read(path)?
        .map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|_| io::Error::other("Saved node connection settings are invalid."))
        })
        .transpose()
}

pub(super) fn encode(connection: &super::Connection) -> io::Result<String> {
    let data = serde_json::to_string(connection)?;
    if data.len() as u64 > LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Saved node connection settings exceed 16 KiB.",
        ));
    }
    Ok(data)
}

#[cfg(test)]
mod tests;
