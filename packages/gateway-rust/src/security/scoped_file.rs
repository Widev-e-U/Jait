//! Directory-anchored file operations for the chat file tools.
//! This module does not grant authority, provide consent, or apply the denied-path policy:
//! callers run `PathGuard` first. It does no auditing, backups, or lifecycle.
//! Directory relocation by an untrusted concurrent actor is not prevented. Callers
//! must establish directory isolation separately before enabling writes.
//! Replacement uses a fresh inode and preserves only basic permission bits, not
//! ownership, ACLs, extended attributes, or hard-link identity. This is not yet
//! compatible with the TypeScript surface's in-place write behavior.
#[cfg(target_os = "linux")]
mod linux {
    use crate::security::project_source_restrictions::{ProjectSourceRestrictions, UNVERIFIED};
    use std::{
        ffi::CString,
        fs::File,
        io::{self, Read, Write},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::ffi::OsStrExt,
        },
        path::{Component, Path, PathBuf},
    };

    fn unverified_source() -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, UNVERIFIED)
    }

    fn source_mount(file: &File) -> io::Result<u64> {
        let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))
            .map_err(|_| unverified_source())?;
        info.lines()
            .find_map(|line| line.strip_prefix("mnt_id:"))
            .and_then(|id| id.trim().parse().ok())
            .ok_or_else(unverified_source)
    }

    impl ProjectSourceRestrictions {
        pub(crate) fn check_open_source(&self, expected: &Path, file: &File) -> io::Result<()> {
            if self.is_empty() {
                return Ok(());
            }
            self.check_path(expected)?;
            let metadata = file.metadata()?;
            self.check_identity(&metadata)?;

            // A directory rule is enforceable only on the same mount, while
            // the named directory still resolves to its saved identity.
            let mut directories = self.directories().peekable();
            if directories.peek().is_some() {
                use std::os::unix::fs::MetadataExt;
                if metadata.is_file() && metadata.nlink() != 1 {
                    return Err(unverified_source());
                }
                let mount = source_mount(file)?;
                let filesystem =
                    ScopedFileRoot::open(Path::new("/")).map_err(|_| unverified_source())?;
                for source in directories {
                    let relative = source
                        .path()
                        .strip_prefix("/")
                        .map_err(|_| unverified_source())?;
                    let resolved = filesystem
                        .open_file(relative, libc::O_PATH | libc::O_DIRECTORY, 0)
                        .map_err(|_| unverified_source())?;
                    let identity = resolved.metadata().map_err(|_| unverified_source())?;
                    if !source.matches(&identity) || source_mount(&resolved)? != mount {
                        return Err(unverified_source());
                    }
                }
            }

            // Compare the path of the live descriptor. A renamed or removed
            // entry cannot make an earlier pathname judgment grant a read.
            let opened = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
                .map_err(|_| unverified_source())?;
            if opened != expected {
                return Err(unverified_source());
            }
            Ok(())
        }
    }

    const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
    const RESOLVE_NO_SYMLINKS: u64 = 0x04;
    const RESOLVE_BENEATH: u64 = 0x08;
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }

    /// A project root opened once; path resolution is performed by the kernel.
    pub struct ScopedFileRoot {
        root: File,
        sources: Option<(PathBuf, ProjectSourceRestrictions)>,
    }

    #[derive(PartialEq, Eq)]
    enum PublishMode {
        Preserve,
        PrivateNew,
        PrivateExisting,
    }
    impl ScopedFileRoot {
        pub fn open(root: &Path) -> io::Result<Self> {
            use std::os::unix::fs::OpenOptionsExt;
            let root = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW)
                .open(root)?;
            Ok(Self {
                root,
                sources: None,
            })
        }
        pub(crate) fn open_with_sources(
            root: &Path,
            sources: ProjectSourceRestrictions,
        ) -> io::Result<Self> {
            let mut scope = Self::open_canonical(root).map_err(|_| unverified_source())?;
            scope.sources = Some((root.to_owned(), sources));
            Ok(scope)
        }
        /// Adopt a directory handle supplied by the owning service.
        pub(crate) fn from_directory(root: File) -> io::Result<Self> {
            if !root.metadata()?.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected a directory",
                ));
            }
            Ok(Self {
                root,
                sources: None,
            })
        }
        /// Open a previously authorized absolute root without following a link in any ancestor.
        pub(crate) fn open_canonical(root: &Path) -> io::Result<Self> {
            let path = root.strip_prefix("/").map_err(io::Error::other)?;
            let base = Self::open(Path::new("/"))?;
            if path.as_os_str().is_empty() {
                return Ok(base);
            }
            base.open_directory(path)
        }
        pub(crate) fn open_directory(&self, path: &Path) -> io::Result<Self> {
            self.check_source_path(path)?;
            let root = self.open_file(path, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
            self.check_open_source(path, &root)?;
            Ok(Self {
                root,
                sources: self
                    .sources
                    .as_ref()
                    .map(|(root, sources)| (root.join(path), sources.clone())),
            })
        }
        pub(crate) fn try_clone_directory(&self) -> io::Result<File> {
            self.root.try_clone()
        }
        pub(crate) fn same_directory(&self, other: &Self) -> io::Result<bool> {
            use std::os::unix::fs::MetadataExt;
            let ours = self.root.metadata()?;
            let theirs = other.root.metadata()?;
            Ok((ours.dev(), ours.ino()) == (theirs.dev(), theirs.ino()))
        }
        /// Use only while this handle lives, for a child of this process.
        pub(crate) fn child_working_directory(&self) -> PathBuf {
            PathBuf::from(format!(
                "/proc/{}/fd/{}",
                std::process::id(),
                self.root.as_raw_fd()
            ))
        }
        fn open_file(&self, path: &Path, flags: i32, mode: u64) -> io::Result<File> {
            Self::open_beneath(&self.root, path, flags, mode)
        }
        /// Opens `path` beneath `directory`, which the kernel resolves: no `..` escape, no
        /// symlink and no magic link is followed.
        fn open_beneath(directory: &File, path: &Path, flags: i32, mode: u64) -> io::Result<File> {
            if path.as_os_str().is_empty()
                || !path.components().all(|c| matches!(c, Component::Normal(_)))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected a relative file path",
                ));
            }
            let path = CString::new(path.as_os_str().as_bytes())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "null byte in path"))?;
            let how = OpenHow {
                flags: (flags | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
                mode,
                resolve: RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS,
            };
            // SAFETY: directory is a live directory descriptor, path is NUL terminated,
            // and how points to a correctly sized open_how for this syscall.
            let fd = unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    directory.as_raw_fd(),
                    path.as_ptr(),
                    &how,
                    std::mem::size_of::<OpenHow>(),
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: successful openat2 returns a new descriptor owned by us.
            Ok(unsafe { File::from_raw_fd(fd as i32) })
        }
        fn check_source_path(&self, path: &Path) -> io::Result<()> {
            if let Some((root, sources)) = &self.sources {
                sources.check_path(&root.join(path))?;
            }
            Ok(())
        }

        fn check_open_source(&self, path: &Path, file: &File) -> io::Result<()> {
            match &self.sources {
                Some((root, sources)) => sources.check_open_source(&root.join(path), file),
                None => Ok(()),
            }
        }

        pub(crate) fn open_regular(&self, path: &Path) -> io::Result<File> {
            self.check_source_path(path)?;
            let file = self.open_file(path, libc::O_RDONLY | libc::O_NONBLOCK, 0)?;
            use std::os::unix::fs::MetadataExt;
            let metadata = file.metadata()?;
            if !metadata.is_file() || metadata.nlink() != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "not a regular file",
                ));
            }
            self.check_open_source(path, &file)?;
            Ok(file)
        }
        pub fn metadata(&self, path: &Path) -> io::Result<std::fs::Metadata> {
            let metadata = self.entry_metadata(path)?;
            if metadata.is_symlink() {
                return Err(io::Error::from_raw_os_error(libc::ELOOP));
            }
            Ok(metadata)
        }
        /// Stat an entry without following a final symlink or opening a special file.
        pub(crate) fn entry_metadata(&self, path: &Path) -> io::Result<std::fs::Metadata> {
            self.check_source_path(path)?;
            if path.as_os_str().is_empty() || path == Path::new(".") {
                self.check_open_source(path, &self.root)?;
                return self.root.metadata();
            }
            let file = self.open_file(path, libc::O_PATH, 0)?;
            self.check_open_source(path, &file)?;
            file.metadata()
        }

        pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            let mut data = Vec::new();
            self.open_regular(path)?
                .take(1024 * 1024 + 1)
                .read_to_end(&mut data)?;
            if data.len() > 1024 * 1024 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "file exceeds read limit",
                ));
            }
            Ok(data)
        }
        /// Lists a directory beneath the root (`""` or `"."` is the root). Entries are not followed.
        pub fn list_dir(&self, path: &Path) -> io::Result<Vec<(String, bool)>> {
            if self.sources.is_some() && !path.as_os_str().is_empty() && path != Path::new(".") {
                return self.open_directory(path)?.list_dir(Path::new(""));
            }
            let mut entries = Vec::new();
            self.visit_dir(path, |entry| {
                let name = entry.file_name();
                if self.sources.is_some() && self.metadata(&path.join(&name)).is_err() {
                    return Ok(());
                }
                entries.push((
                    name.to_string_lossy().into_owned(),
                    entry.file_type()?.is_dir(),
                ));
                Ok(())
            })?;
            entries.sort();
            Ok(entries)
        }
        pub(crate) fn visit_dir(
            &self,
            path: &Path,
            mut visit: impl FnMut(std::fs::DirEntry) -> io::Result<()>,
        ) -> io::Result<()> {
            self.check_source_path(path)?;
            let directory = if path.as_os_str().is_empty() || path == Path::new(".") {
                self.root.try_clone()?
            } else {
                self.open_file(path, libc::O_RDONLY | libc::O_DIRECTORY, 0)?
            };
            self.check_open_source(path, &directory)?;
            for entry in std::fs::read_dir(format!("/proc/self/fd/{}", directory.as_raw_fd()))? {
                visit(entry?)?;
            }
            Ok(())
        }
        pub fn write_existing(&self, path: &Path, data: &[u8]) -> io::Result<()> {
            self.write_existing_checked(path, data, || Ok(()))
        }

        pub(crate) fn write_existing_checked(
            &self,
            path: &Path,
            data: &[u8],
            check: impl FnOnce() -> io::Result<()>,
        ) -> io::Result<()> {
            self.publish(path, data, PublishMode::Preserve, check)
        }

        /// Publish only after revalidating the approved target. A concurrent
        /// creator wins when the prompt named a new file.
        pub(crate) fn write_private_checked(
            &self,
            path: &Path,
            data: &[u8],
            create: bool,
            check: impl FnOnce() -> io::Result<()>,
        ) -> io::Result<()> {
            let mode = if create {
                PublishMode::PrivateNew
            } else {
                PublishMode::PrivateExisting
            };
            self.publish(path, data, mode, check)
        }

        fn publish(
            &self,
            path: &Path,
            data: &[u8],
            mode: PublishMode,
            check: impl FnOnce() -> io::Result<()>,
        ) -> io::Result<()> {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            if path.as_os_str().is_empty()
                || !path.components().all(|c| matches!(c, Component::Normal(_)))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected a relative file path",
                ));
            }
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?;
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => {
                    self.open_file(parent, libc::O_RDONLY | libc::O_DIRECTORY, 0)?
                }
                _ => self.root.try_clone()?,
            };
            let permissions = match mode {
                PublishMode::PrivateNew => 0o600,
                PublishMode::PrivateExisting | PublishMode::Preserve => {
                    let metadata = self.open_regular(path)?.metadata()?;
                    if mode == PublishMode::Preserve {
                        metadata.mode() & 0o777
                    } else {
                        0o600
                    }
                }
            };
            let name = CString::new(name.as_bytes())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "null byte in path"))?;
            let temporary = CString::new(format!(".jait-write-{}", uuid::Uuid::new_v4())).unwrap();
            // Create a fresh inode so a concurrent hard link to the old file can never
            // redirect the write. Rename only after the full contents are written.
            let fd = unsafe {
                libc::openat(
                    parent.as_raw_fd(),
                    temporary.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_CLOEXEC
                        | libc::O_NOFOLLOW,
                    0o600,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut file = unsafe { File::from_raw_fd(fd) };
            let result = (|| {
                file.write_all(data)?;
                file.set_permissions(std::fs::Permissions::from_mode(permissions))?;
                if mode != PublishMode::Preserve {
                    file.sync_all()?;
                    let entry = Self::open_beneath(
                        &parent,
                        Path::new(std::ffi::OsStr::from_bytes(temporary.as_bytes())),
                        libc::O_RDONLY | libc::O_NONBLOCK,
                        0,
                    )?
                    .metadata()?;
                    let opened = file.metadata()?;
                    if !entry.is_file()
                        || entry.nlink() != 1
                        || entry.ino() != opened.ino()
                        || entry.dev() != opened.dev()
                    {
                        return Err(io::Error::other("Temporary file changed"));
                    }
                }
                check()?;
                // SAFETY: parent remains open and both names are single
                // components, NUL-terminated and relative to that descriptor.
                let result = unsafe {
                    if mode == PublishMode::PrivateNew {
                        libc::renameat2(
                            parent.as_raw_fd(),
                            temporary.as_ptr(),
                            parent.as_raw_fd(),
                            name.as_ptr(),
                            libc::RENAME_NOREPLACE,
                        )
                    } else {
                        libc::renameat(
                            parent.as_raw_fd(),
                            temporary.as_ptr(),
                            parent.as_raw_fd(),
                            name.as_ptr(),
                        )
                    }
                };
                if result < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            })();
            if result.is_err() {
                unsafe {
                    libc::unlinkat(parent.as_raw_fd(), temporary.as_ptr(), 0);
                }
            }
            result
        }
        /// Creates or replaces the file at `path`. A missing file is created, with any missing
        /// parent directories, beneath the root; an existing file is replaced as `write_existing`
        /// does. Creation uses `O_EXCL | O_NOFOLLOW`, so a symlink or file already at the name is
        /// never followed or overwritten by this path.
        pub fn write_file(&self, path: &Path, data: &[u8]) -> io::Result<()> {
            match self.write_existing(path, data) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match self.create(path, data, 0o666) {
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                            self.write_existing(path, data)
                        }
                        result => result,
                    }
                }
                result => result,
            }
        }
        /// Creates a private file beneath the root without replacing any existing entry.
        pub(crate) fn write_new_private(&self, path: &Path, data: &[u8]) -> io::Result<()> {
            self.create(path, data, 0o600)
        }
        fn create(&self, path: &Path, data: &[u8], mode: libc::mode_t) -> io::Result<()> {
            if path.as_os_str().is_empty()
                || !path.components().all(|c| matches!(c, Component::Normal(_)))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected a relative file path",
                ));
            }
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?;
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => self.ensure_directory(parent)?,
                _ => self.root.try_clone()?,
            };
            let name = CString::new(name.as_bytes())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "null byte in path"))?;
            // SAFETY: parent is a live directory descriptor and name is NUL terminated. O_EXCL with
            // O_NOFOLLOW never opens an existing entry and never follows a symlink at the name.
            let fd = unsafe {
                libc::openat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    mode,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a successful openat returns a new descriptor owned by this function.
            let mut file = unsafe { File::from_raw_fd(fd) };
            let result = file.write_all(data);
            drop(file);
            if result.is_err() {
                // SAFETY: `name` is the entry this call created, relative to `parent`.
                unsafe {
                    libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), 0);
                }
            }
            result
        }
        /// Opens `path` as a directory beneath the root, creating each missing component. Each
        /// component is opened with the same no-symlink resolution, so a symlink planted in the
        /// path is refused rather than followed.
        pub(crate) fn ensure_directory(&self, path: &Path) -> io::Result<File> {
            let mut current = self.root.try_clone()?;
            for component in path.components() {
                let Component::Normal(name) = component else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "expected a relative file path",
                    ));
                };
                let c_name = CString::new(name.as_bytes()).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "null byte in path")
                })?;
                // SAFETY: current is a live directory descriptor and c_name is NUL terminated.
                let made = unsafe { libc::mkdirat(current.as_raw_fd(), c_name.as_ptr(), 0o777) };
                if made < 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() != io::ErrorKind::AlreadyExists {
                        return Err(error);
                    }
                }
                current = Self::open_beneath(
                    &current,
                    Path::new(name),
                    libc::O_RDONLY | libc::O_DIRECTORY,
                    0,
                )?;
            }
            Ok(current)
        }
    }
}
#[cfg(target_os = "linux")]
pub use linux::ScopedFileRoot;
#[cfg(windows)]
#[path = "scoped_file_windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::ScopedFileRoot;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, path::Path};
    #[test]
    fn write_replaces_inode_without_modifying_existing_handles() {
        use std::io::Read;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/scoped-file")
            .join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&root).unwrap();
        let path = root.join("file");
        fs::write(&path, "before").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let mut original = fs::File::open(&path).unwrap();
        let inode = original.metadata().unwrap().ino();
        ScopedFileRoot::open(&root)
            .unwrap()
            .write_existing(Path::new("file"), b"after")
            .unwrap();
        let mut old_contents = String::new();
        original.read_to_string(&mut old_contents).unwrap();
        assert_eq!(old_contents, "before");
        assert_ne!(fs::metadata(&path).unwrap().ino(), inode);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(fs::read(&path).unwrap(), b"after");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn kernel_anchors_access_and_rejects_symlink_escape() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/scoped-file")
            .join(uuid::Uuid::new_v4().to_string());
        let root = base.join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("file"), "before").unwrap();
        fs::write(base.join("outside"), "safe").unwrap();
        symlink(&base, root.join("escape")).unwrap();
        symlink(base.join("outside"), root.join("link")).unwrap();
        fs::hard_link(base.join("outside"), root.join("hardlink")).unwrap();
        let scope = ScopedFileRoot::open(&root).unwrap();
        scope.write_existing(Path::new("file"), b"after").unwrap();
        assert_eq!(scope.read(Path::new("file")).unwrap(), b"after");
        for path in [
            "../outside",
            "escape/outside",
            "link",
            "hardlink",
            "/etc/passwd",
        ] {
            assert!(
                scope.write_existing(Path::new(path), b"bad").is_err(),
                "{path}"
            );
            assert!(scope.read(Path::new(path)).is_err(), "{path}");
        }
        assert_eq!(fs::read(base.join("outside")).unwrap(), b"safe");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn write_file_creates_missing_parents_and_replaces_existing_files() {
        use std::{io::ErrorKind, os::unix::fs::PermissionsExt};
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/scoped-file")
            .join(uuid::Uuid::new_v4().to_string());
        let root = base.join("project");
        fs::create_dir_all(&root).unwrap();
        let scope = ScopedFileRoot::open(&root).unwrap();
        scope
            .write_file(Path::new("notes/deep/new.md"), b"created")
            .unwrap();
        assert_eq!(
            fs::read(root.join("notes/deep/new.md")).unwrap(),
            b"created"
        );
        scope
            .write_file(Path::new("notes/deep/new.md"), b"replaced")
            .unwrap();
        assert_eq!(
            fs::read(root.join("notes/deep/new.md")).unwrap(),
            b"replaced"
        );
        scope.write_file(Path::new("top.txt"), b"top").unwrap();
        assert_eq!(fs::read(root.join("top.txt")).unwrap(), b"top");
        let private = Path::new("private/attachment");
        scope.write_new_private(private, b"attachment").unwrap();
        assert_eq!(
            scope
                .write_new_private(private, b"replaced")
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        let outside = base.join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, root.join("redirect")).unwrap();
        assert!(
            scope
                .write_new_private(Path::new("redirect/attachment"), b"attachment")
                .is_err()
        );
        assert!(!outside.join("attachment").exists());
        assert_eq!(scope.read(private).unwrap(), b"attachment");
        assert_eq!(
            fs::metadata(root.join(private))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn write_file_never_creates_through_symlinks_or_outside_the_root() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/scoped-file")
            .join(uuid::Uuid::new_v4().to_string());
        let root = base.join("project");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(base.join("outside")).unwrap();
        symlink(base.join("outside"), root.join("escape")).unwrap();
        symlink(base.join("outside/victim"), root.join("dangling")).unwrap();
        let scope = ScopedFileRoot::open(&root).unwrap();
        for path in [
            "escape/new.txt",
            "escape/deeper/new.txt",
            "dangling",
            "../created.txt",
            "/tmp/created.txt",
        ] {
            assert!(scope.write_file(Path::new(path), b"bad").is_err(), "{path}");
        }
        assert!(!base.join("outside/new.txt").exists());
        assert!(!base.join("outside/deeper").exists());
        assert!(!base.join("outside/victim").exists());
        assert!(!base.join("created.txt").exists());
        fs::remove_dir_all(base).unwrap();
    }
}
