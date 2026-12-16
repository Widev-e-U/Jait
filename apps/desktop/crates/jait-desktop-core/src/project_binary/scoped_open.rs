//! Open a file beneath a project root without following symbolic links.

use super::{FileSnapshot, OpenedProjectFile};
use std::{
    ffi::{CStr, CString},
    fs::{File, OpenOptions},
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Component, Path},
};

pub(super) fn open_scoped(root: &Path, relative_path: &Path) -> io::Result<OpenedProjectFile> {
    let root_relative = root.strip_prefix("/").map_err(|_| invalid_path())?;
    if relative_path.as_os_str().is_empty()
        || !relative_path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        || !root_relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(invalid_path());
    }
    let filesystem_root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open("/")?;
    let project_root = if root_relative.as_os_str().is_empty() {
        filesystem_root
    } else {
        open_beneath(
            &filesystem_root,
            root_relative,
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?
    };
    let file = open_beneath(
        &project_root,
        relative_path,
        libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
    )?;
    Ok(OpenedProjectFile { file })
}

fn invalid_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "expected a relative file inside an absolute project root",
    )
}

fn open_beneath(directory: &File, path: &Path, flags: i32) -> io::Result<File> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| invalid_path())?;
    let fd = open_at(directory, &path, flags | libc::O_CLOEXEC | libc::O_NOFOLLOW);
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful call returned a new descriptor owned by this function.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(target_os = "linux")]
fn open_at(directory: &File, path: &CStr, flags: i32) -> i32 {
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
    const RESOLVE_NO_SYMLINKS: u64 = 0x04;
    const RESOLVE_BENEATH: u64 = 0x08;
    let how = OpenHow {
        flags: flags as u64,
        mode: 0,
        resolve: RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS,
    };
    // SAFETY: directory, path, and the correctly sized open_how remain live during the syscall.
    unsafe {
        libc::syscall(
            libc::SYS_openat2,
            directory.as_raw_fd(),
            path.as_ptr(),
            &how,
            std::mem::size_of::<OpenHow>(),
        ) as i32
    }
}

#[cfg(target_os = "macos")]
fn open_at(directory: &File, path: &CStr, flags: i32) -> i32 {
    // SAFETY: the path is relative, has no parent components, and is NUL terminated.
    // The open is relative to the live descriptor and refuses links at every component.
    unsafe {
        libc::openat(
            directory.as_raw_fd(),
            path.as_ptr(),
            flags | libc::O_NOFOLLOW_ANY,
        )
    }
}

pub(super) fn snapshot(file: &File) -> Result<FileSnapshot, String> {
    let info = file.metadata().map_err(|error| error.to_string())?;
    if !info.is_file() || info.nlink() != 1 {
        return Err("Choose a regular file within the active project.".into());
    }
    let revision = format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        info.dev(),
        info.ino(),
        info.nlink(),
        info.len(),
        info.mtime(),
        info.mtime_nsec(),
        info.ctime(),
        info.ctime_nsec()
    );
    Ok(FileSnapshot {
        size: info.len(),
        revision,
    })
}
