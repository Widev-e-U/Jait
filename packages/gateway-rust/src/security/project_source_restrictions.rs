//! An account's standing read restrictions for sources on the gateway filesystem.
use rusqlite::{Connection, types::Type};
use std::{
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

pub(crate) const UNVERIFIED: &str = "Could not verify project source restrictions";
pub(crate) const RESTRICTED: &str = "Reading this project source is restricted by account policy";

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct ProjectSourceRestrictions(Arc<[Source]>);

#[derive(PartialEq, Eq)]
pub(super) struct Source {
    path: PathBuf,
    directory: bool,
    device: i64,
    inode: i64,
}

impl ProjectSourceRestrictions {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) async fn for_owner(
        database: &crate::db::worker::DatabaseWorker,
        owner: &str,
    ) -> io::Result<Self> {
        let owner = owner.to_owned();
        database
            .run(move |db| Ok(Self::load(db, &owner)?))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, UNVERIFIED))
    }

    /// A route that cannot prove source identity needs an empty rule set.
    pub(crate) async fn require_unrestricted_reads(
        database: &crate::db::worker::DatabaseWorker,
        owner: &str,
    ) -> io::Result<()> {
        if Self::for_owner(database, owner).await?.is_empty() {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, RESTRICTED))
        }
    }

    pub(crate) fn load(db: &Connection, owner: &str) -> rusqlite::Result<Self> {
        let mut query = db.prepare(
            "SELECT source_path, is_directory, device, inode
             FROM project_source_restrictions WHERE user_id = ?1 ORDER BY source_path",
        )?;
        let sources = query
            .query_map([owner], |row| {
                let text: String = row.get(0)?;
                let path = PathBuf::from(&text);
                if !path.is_absolute()
                    || path
                        .components()
                        .any(|part| matches!(part, Component::ParentDir))
                    || text.contains('\0')
                {
                    return Err(rusqlite::Error::FromSqlConversionFailure(
                        0,
                        Type::Text,
                        io::Error::new(io::ErrorKind::InvalidData, UNVERIFIED).into(),
                    ));
                }
                Ok(Source {
                    path,
                    directory: row.get(1)?,
                    device: row.get(2)?,
                    inode: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Self(sources.into()))
    }

    pub(crate) fn open_root(&self, root: &Path) -> io::Result<super::scoped_file::ScopedFileRoot> {
        use super::scoped_file::ScopedFileRoot;

        if self.is_empty() {
            return ScopedFileRoot::open(root);
        }
        #[cfg(target_os = "linux")]
        return ScopedFileRoot::open_with_sources(root, self.clone());
        #[cfg(windows)]
        Err(io::Error::new(io::ErrorKind::PermissionDenied, UNVERIFIED))
    }

    pub(crate) fn check_path(&self, path: &Path) -> io::Result<()> {
        if self.0.iter().any(|source| {
            path == source.path || (source.directory && path.starts_with(&source.path))
        }) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, RESTRICTED));
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn check_open_source(&self, _: &Path, _: &std::fs::File) -> io::Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        Err(io::Error::new(io::ErrorKind::PermissionDenied, UNVERIFIED))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn check_identity(&self, metadata: &std::fs::Metadata) -> io::Result<()> {
        if self.0.iter().any(|source| source.matches(metadata)) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, RESTRICTED));
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn directories(&self) -> impl Iterator<Item = &Source> {
        self.0.iter().filter(|source| source.directory)
    }
}

#[cfg(target_os = "linux")]
impl Source {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn matches(&self, metadata: &std::fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        // SQLite integers hold the device and inode bits returned by the kernel.
        (self.device as u64, self.inode as u64) == (metadata.dev(), metadata.ino())
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn insert_fixture_source(
    db: &Connection,
    owner: &str,
    project: &str,
    path: &Path,
) -> rusqlite::Result<()> {
    use std::os::unix::fs::MetadataExt;

    let metadata = std::fs::metadata(path).unwrap();
    db.execute(
        "INSERT INTO project_source_restrictions
         (user_id, project_id, source_path, is_directory, device, inode)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            owner,
            project,
            path.to_str().unwrap(),
            metadata.is_dir(),
            metadata.dev() as i64,
            metadata.ino() as i64,
        ],
    )?;
    Ok(())
}
