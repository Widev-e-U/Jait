//! Windows ownership of the SQLite file while the composed gateway is running.
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
};
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
    Storage::FileSystem::{
        FILE_SHARE_READ, FILE_SHARE_WRITE, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
        LockFileEx, SYNCHRONIZE, UnlockFileEx,
    },
    System::{
        IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0},
        Threading::{OpenProcess, WaitForSingleObject},
    },
};

pub(super) fn prevent_delete(options: &mut OpenOptions) {
    options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
}

fn ownership_range() -> OVERLAPPED {
    // SQLite's database and lock bytes are all below 2^48. A one-byte lock at
    // this offset coordinates gateways on the same file without blocking SQLite I/O.
    OVERLAPPED {
        Anonymous: OVERLAPPED_0 {
            Anonymous: OVERLAPPED_0_0 {
                Offset: 0,
                OffsetHigh: 1 << 16,
            },
        },
        ..OVERLAPPED::default()
    }
}

pub(super) fn try_lock(file: &File) -> io::Result<()> {
    // SAFETY: the live file handle uses synchronous I/O and LockFileEx returns
    // immediately with this flag. The writable record lives for the full call.
    let locked = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut ownership_range(),
        )
    };
    if locked == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn unlock(file: &File) {
    // SAFETY: the owner holds this live file handle and the exact range until drop.
    unsafe { UnlockFileEx(file.as_raw_handle(), 0, 1, 0, &mut ownership_range()) };
}

pub(super) fn process_has_exited(pid: u32) -> bool {
    if pid == 0 {
        // OpenProcess also returns ERROR_INVALID_PARAMETER for the idle process.
        return false;
    }
    // SAFETY: opens only a waitable handle and does not send a signal to the process.
    let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32);
    }
    // SAFETY: the successful call returned a new handle owned by this process.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    // SAFETY: the process handle is live and a zero timeout checks without waiting.
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Read, Seek, Write},
        path::PathBuf,
    };

    #[test]
    fn database_ownership_excludes_an_alias_and_leaves_database_bytes_available() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("windows-db-ownership-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let database = root.join("database.sqlite");
        let alias = root.join("database-alias.sqlite");
        fs::write(&database, b"").unwrap();
        fs::hard_link(&database, &alias).unwrap();
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        prevent_delete(&mut options);
        let owner = options.open(&database).unwrap();
        let mut other = options.open(&alias).unwrap();

        try_lock(&owner).unwrap();
        assert!(try_lock(&other).is_err());
        assert!(fs::rename(&database, root.join("moved.sqlite")).is_err());
        other.write_all(b"database bytes").unwrap();
        other.rewind().unwrap();
        let mut read = Vec::new();
        other.read_to_end(&mut read).unwrap();
        assert_eq!(read, b"database bytes");
        other.set_len(0).unwrap();
        assert!(try_lock(&other).is_err());

        unlock(&owner);
        try_lock(&other).unwrap();
        drop(other);
        try_lock(&owner).unwrap();
        drop(owner);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn live_process_cannot_be_treated_as_an_expired_lease() {
        assert!(!process_has_exited(std::process::id()));
        assert!(!process_has_exited(0));
    }
}
