use std::{fs::File, io, os::windows::io::AsRawHandle};

use windows_sys::Win32::{
    Foundation::ERROR_NO_MORE_FILES,
    Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FULL_DIR_INFO,
        FileFullDirectoryInfo, FileFullDirectoryRestartInfo, GetFileInformationByHandleEx,
    },
};

pub(crate) fn visit_directory_entries(
    directory: &File,
    mut visit: impl FnMut(&[u16], bool) -> io::Result<()>,
) -> io::Result<()> {
    // Directory records contain 64-bit fields and start at aligned offsets.
    let mut buffer = vec![0u64; 4096];
    let mut class = FileFullDirectoryRestartInfo;
    loop {
        // SAFETY: the handle is live and buffer has room for the declared output size.
        let found = unsafe {
            GetFileInformationByHandleEx(
                directory.as_raw_handle(),
                class,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer.as_slice()) as u32,
            )
        };
        if found == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                break;
            }
            return Err(error);
        }
        // SAFETY: all bytes of the buffer were initialized and remain live for parsing.
        let bytes = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size_of_val(buffer.as_slice()))
        };
        parse_directory_entries(bytes, &mut visit)?;
        class = FileFullDirectoryInfo;
    }
    Ok(())
}

fn parse_directory_entries(
    mut bytes: &[u8],
    visit: &mut impl FnMut(&[u16], bool) -> io::Result<()>,
) -> io::Result<()> {
    const NAME: usize = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
    const NEXT: usize = std::mem::offset_of!(FILE_FULL_DIR_INFO, NextEntryOffset);
    const ATTRIBUTES: usize = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileAttributes);
    const NAME_LENGTH: usize = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileNameLength);
    let malformed = || io::Error::new(io::ErrorKind::InvalidData, "invalid directory record");
    loop {
        if bytes.len() < NAME {
            return Err(malformed());
        }
        let field = |offset| u32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let name_length = field(NAME_LENGTH) as usize;
        let end = NAME.checked_add(name_length).ok_or_else(malformed)?;
        if name_length == 0 || name_length % 2 != 0 {
            return Err(malformed());
        }
        let name = bytes.get(NAME..end).ok_or_else(malformed)?;
        let units: Vec<u16> = name
            .chunks_exact(2)
            .map(|p| u16::from_ne_bytes([p[0], p[1]]))
            .collect();
        if units != [u16::from(b'.')] && units != [u16::from(b'.'); 2] {
            let flags = field(ATTRIBUTES);
            let directory = flags & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
                == FILE_ATTRIBUTE_DIRECTORY;
            visit(&units, directory)?;
        }
        let next = field(NEXT) as usize;
        if next == 0 {
            return Ok(());
        }
        if next < end {
            return Err(malformed());
        }
        bytes = bytes.get(next..).ok_or_else(malformed)?;
    }
}
