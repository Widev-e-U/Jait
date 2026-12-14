//! Handle-relative reads from a Windows project, with reparse points refused.

use super::{FileSnapshot, OpenedProjectFile};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            NtCreateFile, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
            FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
        },
    },
    Win32::{
        Foundation::{
            RtlNtStatusToDosError, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, UNICODE_STRING,
        },
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx, GetFileType,
            GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_NAME_NORMALIZED,
            FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ, FILE_SHARE_WRITE,
            FILE_TYPE_DISK, SYNCHRONIZE, VOLUME_NAME_DOS,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

const DIRECTORY_ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES;

pub(super) fn open_scoped(root: &Path, path: &Path) -> io::Result<OpenedProjectFile> {
    // Pin each directory without delete sharing so another process cannot
    // relocate the project or a child directory during the read.
    let mut root = root.components();
    let Some(Component::Prefix(prefix)) = root.next() else {
        return Err(invalid_path());
    };
    if !matches!(
        prefix.kind(),
        Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _)
    ) || root.next() != Some(Component::RootDir)
    {
        return Err(invalid_path());
    }
    let mut volume = prefix.as_os_str().to_os_string();
    volume.push("\\");
    let volume = OpenOptions::new()
        .access_mode(DIRECTORY_ACCESS)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(volume)?;
    reject_reparse_point(&volume)?;
    let name = path.file_name().ok_or_else(invalid_path)?;
    let parent = path.parent().ok_or_else(invalid_path)?;
    let mut directories = vec![volume];
    for component in root.chain(parent.components()) {
        let Component::Normal(name) = component else {
            return Err(invalid_path());
        };
        let directory = open_child(
            directories.last().expect("volume is open"),
            name,
            DIRECTORY_ACCESS,
            FILE_DIRECTORY_FILE,
        )?;
        directories.push(directory);
    }
    let file = open_child(
        directories.last().expect("volume is open"),
        name,
        FILE_READ_ATTRIBUTES | FILE_READ_DATA,
        FILE_NON_DIRECTORY_FILE,
    )?;
    Ok(OpenedProjectFile {
        file,
        _directories: directories,
    })
}

fn invalid_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "expected a literal file inside an absolute project root",
    )
}

// Like the gateway's security/windows_file helper, open one literal name
// using a live parent handle and verify Windows did not resolve an alias.
fn open_child(parent: &File, name: &OsStr, access: u32, kind: u32) -> io::Result<File> {
    let mut units: Vec<_> = name.encode_wide().collect();
    if units.is_empty()
        || matches!(units.last(), Some(0x20 | 0x2e))
        || units.iter().any(|&unit| {
            unit < 0x20 || matches!(unit, 0x22 | 0x2a | 0x2f | 0x3a | 0x3c..=0x3f | 0x5c | 0x7c)
        })
    {
        return Err(invalid_path());
    }
    let length = u16::try_from(size_of_val(units.as_slice())).map_err(io::Error::other)?;
    let name_string = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: units.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name_string,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        SecurityDescriptor: null(),
        SecurityQualityOfService: null(),
    };
    let mut handle = null_mut();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: the valid parent handle, name buffer, and output records remain live for the call.
    let result = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attributes,
            &mut status,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_OPEN,
            kind | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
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
    // SAFETY: the successful call returned a new owned handle.
    let file = unsafe { File::from_raw_handle(handle) };
    reject_reparse_point(&file)?;
    let expected: Vec<_> = actual_path(parent)?
        .join(name)
        .as_os_str()
        .encode_wide()
        .collect();
    let actual: Vec<_> = actual_path(&file)?.as_os_str().encode_wide().collect();
    // SAFETY: each UTF-16 buffer is live and its size is within the Windows path limit.
    let equal = unsafe {
        CompareStringOrdinal(
            expected.as_ptr(),
            expected.len() as i32,
            actual.as_ptr(),
            actual.len() as i32,
            1,
        )
    } == CSTR_EQUAL;
    if !equal {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file name resolved to an alias",
        ));
    }
    Ok(file)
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

fn actual_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0_u16; 32_768];
    // SAFETY: the handle and writable path buffer are valid for the call.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length >= buffer.len() {
        return Err(invalid_path());
    }
    Ok(OsString::from_wide(&buffer[..length]).into())
}

pub(super) fn snapshot(file: &File) -> Result<FileSnapshot, String> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut basic = FILE_BASIC_INFO::default();
    let handle = file.as_raw_handle();
    // SAFETY: the live handle and writable records match the respective Win32 declarations.
    unsafe {
        if GetFileType(handle) != FILE_TYPE_DISK {
            return Err("Choose a regular file within the active project.".into());
        }
        if GetFileInformationByHandle(handle, &mut info) == 0
            || GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&mut basic as *mut FILE_BASIC_INFO).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
        {
            return Err(io::Error::last_os_error().to_string());
        }
    }
    if info.nNumberOfLinks != 1
        || !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
    {
        return Err("Choose a regular file within the active project.".into());
    }
    let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
    let revision = format!(
        "{}:{}:{}:{}:{}:{}:{}",
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.nNumberOfLinks,
        size,
        basic.LastWriteTime,
        basic.ChangeTime
    );
    Ok(FileSnapshot { size, revision })
}
