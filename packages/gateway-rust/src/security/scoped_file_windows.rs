use std::{
    ffi::{OsStr, OsString},
    fs::{File, Metadata},
    io::{self, Read, Write},
    os::windows::ffi::OsStringExt,
    path::{Component, Path},
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_WRITE_DATA,
};

use crate::security::{
    path_guard::PathGuard,
    windows_file::{
        ChildCreation, ChildKind, directory_path, file_information, literal_name,
        mark_for_deletion, open_child, open_directory_chain, require_persistent_acl,
        user_descriptor, visit_directory_entries,
    },
};

const DIRECTORY_ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES;

pub struct ScopedFileRoot {
    // Keep every ancestor open without delete sharing so another process cannot relocate it while
    // the request is in progress. No operation reopens an untrusted ancestor by name.
    directories: Vec<File>,
}

impl ScopedFileRoot {
    pub fn open(root: &Path) -> io::Result<Self> {
        let root = std::path::absolute(root)?;
        let directories = open_directory_chain(&root, DIRECTORY_ACCESS)?;

        let actual_root = directory_path(directories.last().expect("volume is open"))?;
        let guard = PathGuard::new(&actual_root, &[], false)?;
        guard
            .validate("")
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        Ok(Self { directories })
    }

    pub(crate) fn open_canonical(root: &Path) -> io::Result<Self> {
        Self::open(root)
    }

    pub(crate) fn open_directory(&self, path: &Path) -> io::Result<Self> {
        let mut directories = vec![self.root().try_clone()?];
        if !is_root(path) {
            validate_literal(path)?;
            open_directories(&mut directories, path.components(), false)?;
        }
        Ok(Self { directories })
    }

    pub(crate) fn same_directory(&self, other: &Self) -> io::Result<bool> {
        let ours = file_information(self.root())?;
        let theirs = file_information(other.root())?;
        Ok(ours.dwVolumeSerialNumber == theirs.dwVolumeSerialNumber
            && ours.nFileIndexHigh == theirs.nFileIndexHigh
            && ours.nFileIndexLow == theirs.nFileIndexLow)
    }

    pub(crate) fn ensure_directory(&self, path: &Path) -> io::Result<File> {
        if is_root(path) {
            return self.root().try_clone();
        }
        validate_literal(path)?;
        let mut directories = vec![self.root().try_clone()?];
        open_directories(&mut directories, path.components(), true)?;
        directories
            .pop()
            .ok_or_else(|| io::Error::other("scope is unavailable"))
    }

    pub(crate) fn write_private_checked(
        &self,
        path: &Path,
        data: &[u8],
        create: bool,
        check: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        if !create {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "replacing an existing scoped file is unavailable on Windows",
            ));
        }
        validate_literal(path)?;
        check()?;
        self.write_new_private(path, data)
    }

    fn root(&self) -> &File {
        self.directories.last().expect("volume is open")
    }

    pub fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        if is_root(path) {
            return self.root().metadata();
        }
        let (directories, name) = self.parent(path, false)?;
        open_child(
            directories.last().expect("scope is open"),
            name,
            FILE_READ_ATTRIBUTES,
            ChildKind::Any,
            ChildCreation::Existing,
        )?
        .metadata()
    }

    pub(crate) fn open_regular(&self, path: &Path) -> io::Result<File> {
        let (directories, name) = self.parent(path, false)?;
        let file = open_child(
            directories.last().expect("scope is open"),
            name,
            FILE_READ_ATTRIBUTES | FILE_READ_DATA,
            ChildKind::File,
            ChildCreation::Existing,
        )?;
        let info = file_information(&file)?;
        if info.nNumberOfLinks != 1 || !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular single-link file",
            ));
        }
        Ok(file)
    }

    pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let file = self.open_regular(path)?;
        const LIMIT: u64 = 1024 * 1024;
        let mut data = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "file exceeds read limit",
            ));
        }
        Ok(data)
    }

    pub fn list_dir(&self, path: &Path) -> io::Result<Vec<(String, bool)>> {
        let mut directories = vec![self.root().try_clone()?];
        if !is_root(path) {
            open_directories(&mut directories, path.components(), false)?;
        }
        let mut entries = Vec::new();
        visit_directory_entries(
            directories.last().expect("scope is open"),
            |name, directory| {
                entries.push((
                    OsString::from_wide(name).to_string_lossy().into_owned(),
                    directory,
                ));
                Ok(())
            },
        )?;
        entries.sort();
        Ok(entries)
    }

    pub fn write_existing(&self, _path: &Path, _data: &[u8]) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "replacing an existing scoped file is unavailable on Windows",
        ))
    }

    pub fn write_file(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.write_new(path, data, false)
    }

    pub(crate) fn write_new_private(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.write_new(path, data, true)
    }

    fn parent<'a>(&self, path: &'a Path, create: bool) -> io::Result<(Vec<File>, &'a OsStr)> {
        for component in path.components() {
            let Component::Normal(name) = component else {
                return Err(invalid_path());
            };
            literal_name(name)?;
        }
        let name = path.file_name().ok_or_else(invalid_path)?;
        let parent = path.parent().ok_or_else(invalid_path)?;
        let mut directories = vec![self.root().try_clone()?];
        open_directories(&mut directories, parent.components(), create)?;
        Ok((directories, name))
    }

    fn write_new(&self, path: &Path, data: &[u8], private: bool) -> io::Result<()> {
        let descriptor = if private {
            require_persistent_acl(self.root())?;
            Some(user_descriptor()?)
        } else {
            None
        };
        let (directories, name) = self.parent(path, true)?;
        let mut file = open_child(
            directories.last().expect("scope is open"),
            name,
            DELETE | FILE_READ_ATTRIBUTES | FILE_WRITE_DATA,
            ChildKind::File,
            ChildCreation::New(descriptor.as_ref()),
        )?;
        let result = file.write_all(data);
        if result.is_err() {
            mark_for_deletion(&file);
        }
        result
    }
}

fn is_root(path: &Path) -> bool {
    path.as_os_str().is_empty() || path == Path::new(".")
}

fn validate_literal(path: &Path) -> io::Result<()> {
    for component in path.components() {
        let Component::Normal(name) = component else {
            return Err(invalid_path());
        };
        literal_name(name)?;
    }
    Ok(())
}

fn invalid_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "expected a literal path beneath the project root",
    )
}

fn open_directories(
    directories: &mut Vec<File>,
    components: std::path::Components<'_>,
    create: bool,
) -> io::Result<()> {
    for component in components {
        let Component::Normal(name) = component else {
            return Err(invalid_path());
        };
        let parent = directories.last().expect("scope is open");
        let open = || {
            open_child(
                parent,
                name,
                DIRECTORY_ACCESS,
                ChildKind::Directory,
                ChildCreation::Existing,
            )
        };
        let directory = match open() {
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                match open_child(
                    parent,
                    name,
                    DIRECTORY_ACCESS,
                    ChildKind::Directory,
                    ChildCreation::New(None),
                ) {
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => open()?,
                    result => result?,
                }
            }
            result => result?,
        };
        directories.push(directory);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("jait-scoped-files-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_reads_stats_and_lists_windows_scope() {
        let fixture = Fixture::new();
        let scope = ScopedFileRoot::open(&fixture.0).unwrap();
        let path = Path::new(r"docs\note.txt");
        scope.write_file(path, b"native Windows scope").unwrap();
        assert_eq!(scope.read(path).unwrap(), b"native Windows scope");
        assert_eq!(scope.metadata(path).unwrap().len(), 20);
        assert!(scope.metadata(Path::new(".")).unwrap().is_dir());
        assert_eq!(
            scope.list_dir(Path::new(".")).unwrap(),
            [("docs".into(), true)]
        );
        assert_eq!(
            scope.list_dir(Path::new("docs")).unwrap(),
            [("note.txt".into(), false)]
        );

        let attachment = Path::new(r"attachments\private.txt");
        scope.write_new_private(attachment, b"attachment").unwrap();
        assert_eq!(scope.read(attachment).unwrap(), b"attachment");
        assert_eq!(
            scope.write_file(path, b"replacement").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            scope
                .write_existing(path, b"replacement")
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(scope.read(path).unwrap(), b"native Windows scope");
    }

    #[test]
    fn refuses_ambiguous_names_and_hard_link_reads() {
        let fixture = Fixture::new();
        let scope = ScopedFileRoot::open(&fixture.0).unwrap();
        let path = Path::new("note.txt");
        scope.write_file(path, b"private fixture").unwrap();
        for name in [
            r"..\note.txt",
            "note.txt.",
            "note.txt ",
            "note.txt:alternate",
        ] {
            assert!(scope.read(Path::new(name)).is_err(), "allowed {name}");
        }
        assert!(
            scope
                .write_file(Path::new(r"new\note:alternate"), b"content")
                .is_err()
        );
        assert!(!fixture.0.join("new").exists());
        std::fs::hard_link(fixture.0.join(path), fixture.0.join("alias.txt")).unwrap();
        assert!(scope.read(Path::new("alias.txt")).is_err());
        assert!(scope.read(path).is_err());
    }

    #[test]
    fn opens_subdirectories_with_identity_and_checked_private_writes() {
        let fixture = Fixture::new();
        let scope = ScopedFileRoot::open(&fixture.0).unwrap();
        let nested = Path::new(r"attachments\march");
        let directory = scope.ensure_directory(nested).unwrap();
        assert!(directory.metadata().unwrap().is_dir());
        assert!(scope.same_directory(&scope).unwrap());

        let opened = scope.open_directory(nested).unwrap();
        let reopened = scope.open_directory(nested).unwrap();
        assert!(opened.same_directory(&reopened).unwrap());
        assert!(
            !opened
                .same_directory(&scope.open_directory(Path::new("attachments")).unwrap())
                .unwrap()
        );
        assert!(scope.open_directory(Path::new(r"..\outside")).is_err());
        assert!(scope.ensure_directory(Path::new("bad:name")).is_err());

        let mut checked = false;
        scope
            .write_private_checked(
                Path::new(r"attachments\march\note.txt"),
                b"private attachment",
                true,
                || {
                    checked = true;
                    Ok(())
                },
            )
            .unwrap();
        assert!(checked);
        assert_eq!(
            scope
                .write_private_checked(
                    Path::new(r"attachments\march\note.txt"),
                    b"again",
                    true,
                    || Ok(())
                )
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            scope
                .read(Path::new(r"attachments\march\note.txt"))
                .unwrap(),
            b"private attachment"
        );
        assert_eq!(
            scope
                .write_private_checked(
                    Path::new(r"attachments\march\other.txt"),
                    b"replacement",
                    false,
                    || Ok(())
                )
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
    }
}
