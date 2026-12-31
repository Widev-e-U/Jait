//! Descriptor-relative skill storage. PathGuard remains the outer policy.
//! Native handles prevent following symlinks or reparse points during file operations.
#[cfg(not(windows))]
use crate::security::project_source_restrictions::ProjectSourceRestrictions;
#[cfg(not(windows))]
use std::{io, path::Path};
#[cfg(unix)]
mod native {
    use super::*;
    use std::{
        ffi::{CStr, CString},
        fs::File,
        io::{Read, Write},
        os::fd::{AsRawFd, FromRawFd},
        path::Component,
    };
    pub struct Directory(File);
    // errno is thread-local and its accessor differs across Unix families.
    #[cfg(any(target_os = "linux", target_os = "dragonfly"))]
    fn directory_errno() -> *mut libc::c_int {
        unsafe { libc::__errno_location() }
    }
    #[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
    fn directory_errno() -> *mut libc::c_int {
        unsafe { libc::__error() }
    }
    #[cfg(any(target_os = "android", target_os = "netbsd", target_os = "openbsd"))]
    fn directory_errno() -> *mut libc::c_int {
        unsafe { libc::__errno() }
    }
    fn name(value: &str) -> io::Result<CString> {
        if value.is_empty()
            || value == "."
            || value == ".."
            || value.contains(['/', '\\', ':', '\0'])
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid skill path component",
            ));
        }
        CString::new(value).map_err(io::Error::other)
    }
    fn fd_file(fd: libc::c_int) -> io::Result<File> {
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: successful open/openat/dup transfers a fresh descriptor.
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }
    impl Directory {
        pub fn open(path: &Path) -> io::Result<Self> {
            if !path.is_absolute() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Skill root must be absolute",
                ));
            }
            let guard = crate::security::path_guard::PathGuard::new(path, &[], true)?;
            guard
                .validate(".")
                .map_err(|e| io::Error::other(e.to_string()))?;
            // SAFETY: static null-terminated string and valid flags.
            let mut dir = Self(fd_file(unsafe {
                libc::open(
                    c"/".as_ptr(),
                    libc::O_DIRECTORY | libc::O_RDONLY | libc::O_CLOEXEC,
                )
            })?);
            for c in path.components() {
                match c {
                    Component::RootDir => {}
                    Component::Normal(n) => {
                        let n = n
                            .to_str()
                            .ok_or_else(|| io::Error::other("Non-UTF8 skill root"))?;
                        dir = dir.child(n, false)?;
                    }
                    _ => return Err(io::Error::other("Non-normal skill root")),
                }
            }
            Ok(dir)
        }
        pub(crate) fn check_source(
            &self,
            path: &Path,
            sources: &ProjectSourceRestrictions,
        ) -> io::Result<()> {
            sources.check_open_source(path, &self.0)
        }

        pub fn identity(&self) -> io::Result<(u64, u64)> {
            use std::os::unix::fs::MetadataExt;
            let metadata = self.0.metadata()?;
            Ok((metadata.dev(), metadata.ino()))
        }
        pub fn same_as(&self, other: &Self) -> io::Result<bool> {
            Ok(self.identity()? == other.identity()?)
        }
        pub fn ensure_owned(&self) -> io::Result<()> {
            self.check_owner(true)
        }
        fn check_owner(&self, private: bool) -> io::Result<()> {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let metadata = self.0.metadata()?;
            // SAFETY: geteuid has no arguments or side effects.
            if metadata.uid() != unsafe { libc::geteuid() } {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Skill storage must be owned by the gateway user",
                ));
            }
            if private && metadata.permissions().mode() & 0o022 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Skill staging must not be group/world writable",
                ));
            }
            Ok(())
        }
        pub fn child(&self, child: &str, create: bool) -> io::Result<Self> {
            let n = name(child)?;
            if create {
                // SAFETY: descriptor and C string valid; never follows a link.
                if unsafe { libc::mkdirat(self.0.as_raw_fd(), n.as_ptr(), 0o700) } != 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
            }
            // SAFETY: openat is anchored to the retained directory descriptor.
            let fd = unsafe {
                libc::openat(
                    self.0.as_raw_fd(),
                    n.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                )
            };
            Ok(Self(fd_file(fd)?))
        }
        pub fn create_child(&self, child: &str) -> io::Result<Self> {
            let n = name(child)?;
            // SAFETY: valid descriptor/C string; mkdirat requires a fresh name.
            if unsafe { libc::mkdirat(self.0.as_raw_fd(), n.as_ptr(), 0o700) } != 0 {
                return Err(io::Error::last_os_error());
            }
            self.child(child, false)
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "android",
            target_os = "netbsd",
            target_os = "openbsd"
        )))]
        pub fn names(&self, _: usize) -> io::Result<Vec<String>> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Secure skill directory enumeration is unavailable on this platform",
            ))
        }
        #[cfg(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "android",
            target_os = "netbsd",
            target_os = "openbsd"
        ))]
        pub fn names(&self, limit: usize) -> io::Result<Vec<String>> {
            self.names_with(limit, |stream| unsafe { libc::readdir(stream) })
        }
        #[cfg(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "android",
            target_os = "netbsd",
            target_os = "openbsd"
        ))]
        fn names_with(
            &self,
            limit: usize,
            mut read_entry: impl FnMut(*mut libc::DIR) -> *mut libc::dirent,
        ) -> io::Result<Vec<String>> {
            // Open a fresh file description: dup would share the readdir offset.
            // SAFETY: retained descriptor and static string are valid.
            let fd = unsafe {
                libc::openat(
                    self.0.as_raw_fd(),
                    c".".as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: successful fdopendir takes ownership of this fresh fd.
            let ptr = unsafe { libc::fdopendir(fd) };
            if ptr.is_null() {
                let error = io::Error::last_os_error();
                unsafe {
                    libc::close(fd);
                }
                return Err(error);
            }
            struct Entries(*mut libc::DIR);
            impl Drop for Entries {
                fn drop(&mut self) {
                    unsafe {
                        libc::closedir(self.0);
                    }
                }
            }
            let stream = Entries(ptr);
            let mut names = Vec::new();
            loop {
                // SAFETY: stream owns DIR; each entry is consumed before next read.
                unsafe {
                    *directory_errno() = 0;
                }
                let entry = read_entry(stream.0);
                if entry.is_null() {
                    let errno = unsafe { *directory_errno() };
                    if errno != 0 {
                        return Err(io::Error::from_raw_os_error(errno));
                    }
                    break;
                }
                let raw = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
                if raw.to_bytes() == b"." || raw.to_bytes() == b".." {
                    continue;
                }
                if names.len() >= limit {
                    return Err(io::Error::other("Skill directory entry budget exceeded"));
                }
                let value = raw
                    .to_str()
                    .map_err(|_| io::Error::other("Non-UTF8 skill filename"))?;
                names.push(value.to_owned());
            }
            names.sort();
            Ok(names)
        }
        pub fn read(&self, child: &str, limit: usize) -> io::Result<Vec<u8>> {
            self.read_verified(child, limit, |_| Ok(()))
        }
        pub fn read_single_link(&self, child: &str, limit: usize) -> io::Result<Vec<u8>> {
            self.read_checked(child, limit, true, |_| Ok(()))
        }
        pub(crate) fn read_verified(
            &self,
            child: &str,
            limit: usize,
            verify: impl FnOnce(&File) -> io::Result<()>,
        ) -> io::Result<Vec<u8>> {
            self.read_checked(child, limit, false, verify)
        }
        fn read_checked(
            &self,
            child: &str,
            limit: usize,
            single_link: bool,
            verify: impl FnOnce(&File) -> io::Result<()>,
        ) -> io::Result<Vec<u8>> {
            let file = self.open_regular(child, single_link)?;
            verify(&file)?;
            let mut out = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut out)?;
            if out.len() > limit {
                return Err(io::Error::other("Skill file byte budget exceeded"));
            }
            Ok(out)
        }
        fn open_regular(&self, child: &str, single_link: bool) -> io::Result<File> {
            use std::os::unix::fs::MetadataExt;
            let n = name(child)?;
            // NONBLOCK prevents FIFO/device open from blocking before file-type check.
            let fd = unsafe {
                libc::openat(
                    self.0.as_raw_fd(),
                    n.as_ptr(),
                    libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
                )
            };
            let file = fd_file(fd)?;
            let metadata = file.metadata()?;
            if !metadata.is_file() {
                return Err(io::Error::other("Skill input must be a regular file"));
            }
            if single_link && metadata.nlink() != 1 {
                return Err(io::Error::other("Input must have a single link"));
            }
            Ok(file)
        }
        pub fn write_new(&self, child: &str, bytes: &[u8]) -> io::Result<()> {
            let mut file = self.create_file(child)?;
            file.write_all(bytes)?;
            file.sync_all()
        }
        pub fn stage_replacement(
            &self,
            original: &str,
            staging: &Self,
            staged: &str,
            bytes: &[u8],
        ) -> io::Result<()> {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            self.check_owner(false)?;
            let metadata = self.open_regular(original, true)?.metadata()?;
            if metadata.uid() != unsafe { libc::geteuid() } {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Skill file is owned by a different user",
                ));
            }
            staging.check_private_staging()?;
            let mut file = staging.create_file(staged)?;
            let result = (|| {
                if metadata.gid() != file.metadata()?.gid() {
                    // SAFETY: File owns the live descriptor. An all-ones UID tells fchown to retain the owner.
                    if unsafe { libc::fchown(file.as_raw_fd(), !0, metadata.gid()) } != 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                file.write_all(bytes)?;
                file.set_permissions(std::fs::Permissions::from_mode(metadata.mode() & 0o777))?;
                file.sync_all()
            })();
            if result.is_err() {
                let _ = staging.remove_file(staged);
            }
            result
        }
        /// The staged source remains private even if the destination belongs to
        /// a group-writable worktree. Rename replaces the entry without following it.
        pub fn publish_replacement(
            &self,
            staged: &str,
            destination: &Self,
            to: &str,
        ) -> io::Result<()> {
            self.check_private_staging()?;
            destination.check_owner(false)?;
            self.rename_entry(staged, destination, to, true)
        }
        fn check_private_staging(&self) -> io::Result<()> {
            use std::os::unix::fs::PermissionsExt;
            self.check_owner(false)?;
            if self.0.metadata()?.permissions().mode() & 0o077 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Skill replacement staging must be private",
                ));
            }
            Ok(())
        }
        pub fn remove_empty_staging(&self, child: &str, staging: &Self) -> io::Result<()> {
            if !self.child(child, false)?.same_as(staging)? {
                return Err(io::Error::other("Skill staging directory changed"));
            }
            let n = name(child)?;
            if unsafe { libc::unlinkat(self.0.as_raw_fd(), n.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
        pub fn sync(&self) -> io::Result<()> {
            self.0.sync_all()
        }
        fn create_file(&self, child: &str) -> io::Result<File> {
            self.ensure_owned()?;
            let n = name(child)?;
            let fd = unsafe {
                libc::openat(
                    self.0.as_raw_fd(),
                    n.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_CLOEXEC
                        | libc::O_NOFOLLOW,
                    0o600,
                )
            };
            fd_file(fd)
        }
        pub fn exists(&self, child: &str) -> io::Result<bool> {
            let n = name(child)?;
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            if unsafe {
                libc::fstatat(
                    self.0.as_raw_fd(),
                    n.as_ptr(),
                    stat.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } == 0
            {
                return Ok(true);
            }
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::NotFound {
                Ok(false)
            } else {
                Err(e)
            }
        }
        pub fn rename(
            &self,
            from: &str,
            destination: &Directory,
            to: &str,
            replace: bool,
        ) -> io::Result<()> {
            self.ensure_owned()?;
            destination.ensure_owned()?;
            self.rename_entry(from, destination, to, replace)
        }
        fn rename_entry(
            &self,
            from: &str,
            destination: &Self,
            to: &str,
            replace: bool,
        ) -> io::Result<()> {
            let from = name(from)?;
            let to = name(to)?;
            #[cfg(target_os = "linux")]
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_renameat2,
                    self.0.as_raw_fd(),
                    from.as_ptr(),
                    destination.0.as_raw_fd(),
                    to.as_ptr(),
                    if replace { 0 } else { libc::RENAME_NOREPLACE },
                )
            };
            #[cfg(not(target_os = "linux"))]
            let rc = {
                if !replace {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "Atomic no-replace skill publication requires platform adapter",
                    ));
                }
                unsafe {
                    libc::renameat(
                        self.0.as_raw_fd(),
                        from.as_ptr(),
                        destination.0.as_raw_fd(),
                        to.as_ptr(),
                    ) as libc::c_long
                }
            };
            if rc != 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
        pub fn remove_file(&self, child: &str) -> io::Result<()> {
            let n = name(child)?;
            if unsafe { libc::unlinkat(self.0.as_raw_fd(), n.as_ptr(), 0) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
        pub fn remove_tree(&self, child: &str, budget: &mut usize, depth: usize) -> io::Result<()> {
            if depth > 20 || *budget == 0 {
                return Err(io::Error::other("Skill cleanup budget exceeded"));
            }
            *budget -= 1;
            let dir = self.child(child, false)?;
            dir.ensure_owned()?;
            for n in dir.names(*budget)? {
                if dir.child(&n, false).is_ok() {
                    dir.remove_tree(&n, budget, depth + 1)?;
                } else {
                    if *budget == 0 {
                        return Err(io::Error::other("Skill cleanup budget exceeded"));
                    }
                    *budget -= 1;
                    dir.remove_file(&n)?;
                }
            }
            let n = name(child)?;
            if unsafe { libc::unlinkat(self.0.as_raw_fd(), n.as_ptr(), libc::AT_REMOVEDIR) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    mod directory_read_tests {
        use super::*;
        use std::ptr;

        #[test]
        fn read_failures_reject_partial_names() {
            let directory = Directory(File::open(env!("CARGO_MANIFEST_DIR")).unwrap());
            for errno in [libc::EIO, libc::EINTR] {
                let mut saw_name = false;
                let mut calls_after_name = 0;
                let result = directory.names_with(usize::MAX, |stream| {
                    if saw_name {
                        calls_after_name += 1;
                        unsafe {
                            *directory_errno() = errno;
                        }
                        return ptr::null_mut();
                    }
                    let entry = unsafe { libc::readdir(stream) };
                    assert!(!entry.is_null(), "fixture must contain a non-dot entry");
                    let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
                    if name.to_bytes() != b"." && name.to_bytes() != b".." {
                        saw_name = true;
                    }
                    entry
                });
                assert!(saw_name);
                assert_eq!(calls_after_name, 1);
                assert_eq!(result.unwrap_err().raw_os_error(), Some(errno));
            }
        }
    }
}
#[cfg(unix)]
pub(crate) use native::Directory;
#[cfg(windows)]
#[path = "filesystem_windows.rs"]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Directory;
#[cfg(not(any(unix, windows)))]
pub(crate) struct Directory;
#[cfg(not(any(unix, windows)))]
impl Directory {
    fn unsupported<T>() -> io::Result<T> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Secure skill filesystem requires a platform adapter",
        ))
    }
    pub fn open(_: &Path) -> io::Result<Self> {
        Self::unsupported()
    }
    pub(crate) fn check_source(&self, _: &Path, _: &ProjectSourceRestrictions) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn identity(&self) -> io::Result<(u64, u64)> {
        Self::unsupported()
    }
    pub fn same_as(&self, _: &Self) -> io::Result<bool> {
        Self::unsupported()
    }
    pub fn ensure_owned(&self) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn child(&self, _: &str, _: bool) -> io::Result<Self> {
        Self::unsupported()
    }
    pub fn create_child(&self, _: &str) -> io::Result<Self> {
        Self::unsupported()
    }
    pub fn names(&self, _: usize) -> io::Result<Vec<String>> {
        Self::unsupported()
    }
    pub fn read(&self, _: &str, _: usize) -> io::Result<Vec<u8>> {
        Self::unsupported()
    }
    pub(crate) fn read_verified(
        &self,
        _: &str,
        _: usize,
        _: impl FnOnce(&std::fs::File) -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        Self::unsupported()
    }
    pub fn read_single_link(&self, _: &str, _: usize) -> io::Result<Vec<u8>> {
        Self::unsupported()
    }
    pub fn write_new(&self, _: &str, _: &[u8]) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn stage_replacement(&self, _: &str, _: &Self, _: &str, _: &[u8]) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn publish_replacement(&self, _: &str, _: &Self, _: &str) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn remove_empty_staging(&self, _: &str, _: &Self) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn sync(&self) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn exists(&self, _: &str) -> io::Result<bool> {
        Self::unsupported()
    }
    pub fn rename(&self, _: &str, _: &Self, _: &str, _: bool) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn remove_file(&self, _: &str) -> io::Result<()> {
        Self::unsupported()
    }
    pub fn remove_tree(&self, _: &str, _: &mut usize, _: usize) -> io::Result<()> {
        Self::unsupported()
    }
}
