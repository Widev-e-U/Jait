//! Handle-relative filesystem operations and private staging on Windows.
use std::{
    ffi::{OsStr, OsString, c_void},
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
            FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{
            LocalFree, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError,
            UNICODE_STRING,
        },
        Globalization::{CSTR_EQUAL, CompareStringOrdinal, lstrlenW},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
            FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
            FileDispositionInfo, GetFinalPathNameByHandleW, GetVolumeInformationByHandleW,
            SYNCHRONIZE, SetFileInformationByHandle, VOLUME_NAME_DOS,
        },
        System::{
            IO::IO_STATUS_BLOCK,
            SystemServices::FILE_PERSISTENT_ACLS,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

pub(super) struct PrivateDirectory {
    file: File,
    path: PathBuf,
    _parent: File,
}

impl PrivateDirectory {
    pub(super) fn create(parent: &Path, name: &str) -> io::Result<Self> {
        let parent = open_directory_path(&parent.canonicalize()?)?;
        require_persistent_acl(&parent)?;
        let descriptor = user_descriptor()?;
        let file = open_child(
            &parent,
            OsStr::new(name),
            DELETE | FILE_READ_ATTRIBUTES,
            ChildKind::Directory,
            ChildCreation::New(Some(&descriptor)),
        )?;
        let path = match directory_path(&file) {
            Ok(path) => path,
            Err(error) => {
                mark_for_deletion(&file);
                return Err(error);
            }
        };
        Ok(Self {
            file,
            path,
            _parent: parent,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        mark_for_deletion(&self.file);
    }
}

pub(super) fn require_persistent_acl(directory: &File) -> io::Result<()> {
    let mut flags = 0;
    // SAFETY: the directory handle and output pointer are live. All unused outputs are null.
    let success = unsafe {
        GetVolumeInformationByHandleW(
            directory.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Staging volume does not support access lists",
        ));
    }
    Ok(())
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: the conversion calls below return allocations owned by LocalFree.
        unsafe { LocalFree(self.0) };
    }
}

pub(super) struct PrivateDescriptor {
    allocation: LocalAllocation,
}

pub(super) fn user_descriptor() -> io::Result<PrivateDescriptor> {
    let mut token = null_mut();
    // SAFETY: the pseudo handle refers to the current process and token is writable.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcessToken returned a live handle owned by the caller.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    const WORDS: usize =
        (size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<usize>());
    let mut buffer = [0usize; WORDS];
    let mut returned = 0;
    // SAFETY: the buffer is aligned and large enough for TOKEN_USER and the maximum SID.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut returned,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetTokenInformation filled the buffer with TOKEN_USER and its SID.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut sid = null_mut();
    // SAFETY: the token SID is live and sid is a writable output pointer.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _sid_allocation = LocalAllocation(sid.cast());
    // SAFETY: sid is a null-terminated string owned by the allocation above.
    let sid = unsafe { std::slice::from_raw_parts(sid, lstrlenW(sid) as usize) };
    let sid = String::from_utf16(sid).map_err(io::Error::other)?;
    // Use the effective user even when its token defaults to assigning a group as owner.
    // The protected access list applies only to this user and is inherited by the input files.
    let sddl: Vec<_> = format!("O:{sid}D:P(A;OICI;FA;;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = null_mut();
    // SAFETY: sddl is null-terminated and descriptor is a writable output pointer.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(PrivateDescriptor {
        allocation: LocalAllocation(descriptor),
    })
}

pub(super) enum ChildKind {
    Any,
    Directory,
    File,
}

pub(super) enum ChildCreation<'a> {
    Existing,
    New(Option<&'a PrivateDescriptor>),
}

pub(super) fn open_directory_path(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    reject_reparse_point(&file)?;
    if !file.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "expected a directory",
        ));
    }
    Ok(file)
}

/// One directory handle and one literal component. The kernel never resolves an ancestor supplied
/// by the request. Existing entries are checked against the normalized path to reject short names.
pub(super) fn open_child(
    directory: &File,
    name: &OsStr,
    access: u32,
    kind: ChildKind,
    creation: ChildCreation<'_>,
) -> io::Result<File> {
    let mut units = literal_name(name)?;
    let length = u16::try_from(size_of_val(units.as_slice())).map_err(io::Error::other)?;
    let name_string = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: units.as_mut_ptr(),
    };
    let (disposition, descriptor, reparse) = match creation {
        ChildCreation::Existing => (FILE_OPEN, null(), FILE_OPEN_REPARSE_POINT),
        ChildCreation::New(descriptor) => (
            FILE_CREATE,
            descriptor.map_or(null(), |descriptor| descriptor.allocation.0.cast()),
            0,
        ),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: directory.as_raw_handle(),
        ObjectName: &name_string,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        SecurityDescriptor: descriptor,
        SecurityQualityOfService: null(),
    };
    let kind = match kind {
        ChildKind::Any => 0,
        ChildKind::Directory => FILE_DIRECTORY_FILE,
        ChildKind::File => FILE_NON_DIRECTORY_FILE,
    };
    let mut handle = null_mut();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: the parent handle and optional descriptor remain live. Name, attributes and outputs
    // match their ABI and last for the synchronous call.
    let result = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attributes,
            &mut status,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            disposition,
            kind | reparse | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if result < 0 {
        // SAFETY: result is an NTSTATUS returned by NtCreateFile.
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(result) } as i32,
        ));
    }
    // SAFETY: a successful NtCreateFile returned a new owned handle.
    let file = unsafe { File::from_raw_handle(handle) };
    if disposition == FILE_OPEN {
        reject_reparse_point(&file)?;
        let requested = directory_path(directory)?.join(name);
        let actual = directory_path(&file)?;
        if !same_windows_path(&requested, &actual) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "file name resolved to an alias",
            ));
        }
    }
    Ok(file)
}

pub(super) fn literal_name(name: &OsStr) -> io::Result<Vec<u16>> {
    let units: Vec<_> = name.encode_wide().collect();
    if units.is_empty()
        || matches!(units.last(), Some(0x20 | 0x2e))
        || units.iter().any(|&unit| {
            unit < 0x20 || matches!(unit, 0x22 | 0x2a | 0x2f | 0x3a | 0x3c..=0x3f | 0x5c | 0x7c)
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a literal file name",
        ));
    }
    Ok(units)
}

fn reject_reparse_point(file: &File) -> io::Result<()> {
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file is a reparse point",
        ));
    }
    Ok(())
}

fn same_windows_path(requested: &Path, actual: &Path) -> bool {
    let requested: Vec<u16> = requested.as_os_str().encode_wide().collect();
    let actual: Vec<u16> = actual.as_os_str().encode_wide().collect();
    // SAFETY: both UTF-16 buffers are live and their sizes are below the Windows path limit.
    let comparison = unsafe {
        CompareStringOrdinal(
            requested.as_ptr(),
            requested.len() as i32,
            actual.as_ptr(),
            actual.len() as i32,
            1,
        )
    };
    comparison == CSTR_EQUAL
}

pub(super) fn directory_path(directory: &File) -> io::Result<PathBuf> {
    // The maximum extended Windows path length is 32,767 UTF-16 units.
    let mut path = vec![0u16; 32_768];
    // SAFETY: the handle and writable path buffer are live for the call.
    let written = unsafe {
        GetFinalPathNameByHandleW(
            directory.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if written == 0 {
        return Err(io::Error::last_os_error());
    }
    if written >= path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Staging path is too long",
        ));
    }
    Ok(OsString::from_wide(&path[..written]).into())
}

pub(super) fn mark_for_deletion(directory: &File) {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the handle was opened with DELETE access. The disposition lives for the call.
    unsafe {
        SetFileInformationByHandle(
            directory.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        );
    }
}
