use std::{
    ffi::{OsStr, OsString},
    fs::{File, Metadata},
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::{
    Foundation::ERROR_NO_MORE_FILES,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
        FILE_WRITE_DATA, FileFullDirectoryInfo, FileFullDirectoryRestartInfo,
        GetFileInformationByHandle, GetFileInformationByHandleEx,
    },
};

use crate::security::{
    path_guard::PathGuard,
    windows_file::{
        ChildCreation, ChildKind, directory_path, literal_name, mark_for_deletion, open_child,
        open_directory_path, require_persistent_acl, user_descriptor,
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
        let mut components = root.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return Err(invalid_path());
        };
        if !matches!(
            prefix.kind(),
            Prefix::Disk(_)
                | Prefix::VerbatimDisk(_)
                | Prefix::UNC(_, _)
                | Prefix::VerbatimUNC(_, _)
        ) || components.next() != Some(Component::RootDir)
        {
            return Err(invalid_path());
        }
        let mut volume = prefix.as_os_str().to_os_string();
        volume.push("\\");
        let mut directories = vec![open_directory_path(Path::new(&volume))?];
        open_directories(&mut directories, components, false)?;

        let actual_root = directory_path(directories.last().expect("volume is open"))?;
        let guard = PathGuard::new(&actual_root, &[], false)?;
        guard
            .validate("")
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        Ok(Self { directories })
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

    pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let (directories, name) = self.parent(path, false)?;
        let file = open_child(
            directories.last().expect("scope is open"),
            name,
            FILE_READ_ATTRIBUTES | FILE_READ_DATA,
            ChildKind::File,
            ChildCreation::Existing,
        )?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle and writable metadata record are valid for the call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.nNumberOfLinks != 1 || !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular single-link file",
            ));
        }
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
        directory_entries(directories.last().expect("scope is open"))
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

fn directory_entries(directory: &File) -> io::Result<Vec<(String, bool)>> {
    let mut entries = Vec::new();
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
        parse_directory_entries(bytes, &mut entries)?;
        class = FileFullDirectoryInfo;
    }
    entries.sort();
    Ok(entries)
}

fn parse_directory_entries(mut bytes: &[u8], entries: &mut Vec<(String, bool)>) -> io::Result<()> {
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
        let name = OsString::from_wide(&units).to_string_lossy().into_owned();
        if name != "." && name != ".." {
            let flags = field(ATTRIBUTES);
            let directory = flags & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
                == FILE_ATTRIBUTE_DIRECTORY;
            entries.push((name, directory));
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
}
