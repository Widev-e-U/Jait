//! Bounded, project-relative file reads for the paired desktop bridge.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::{
    fs::Metadata,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::Path,
};

mod scoped_open;

// Four MiB remains below the gateway's eight MiB WebSocket limit after base64.
const CHUNK_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;

#[derive(Serialize)]
pub struct ProjectBinaryChunk {
    content: String,
    offset: u64,
    size: u64,
    revision: String,
}

/// Reopen within the same root for each chunk so the desktop retains no file
/// handles or transfer state after a gateway timeout, cancellation, or disconnect.
pub fn read_chunk(
    root: &Path,
    path: &str,
    offset: u64,
    expected_revision: Option<&str>,
) -> Result<ProjectBinaryChunk, String> {
    if path.encode_utf16().count() > 2048
        || path.contains(':')
        || path.chars().any(|ch| ch.is_control())
        || path
            .split(['/', '\\'])
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return Err("Use a relative file path within the active project.".into());
    }
    let valid_offset = match (offset, expected_revision) {
        (0, None) => true,
        (offset, Some(value)) => {
            offset != 0 && offset % CHUNK_BYTES == 0 && !value.is_empty() && value.len() <= 160
        }
        _ => false,
    };
    if !valid_offset {
        return Err("Invalid project file chunk request.".into());
    }

    let path = path.replace('\\', "/");
    let mut file = scoped_open::open_scoped(root, Path::new(&path))
        .map_err(|error| format!("Cannot open file within the active project: {error}"))?;
    let info = file.metadata().map_err(|error| error.to_string())?;
    if !info.is_file() || info.nlink() != 1 {
        return Err("Choose a regular file within the active project.".into());
    }
    let size = info.len();
    if size > MAX_FILE_BYTES {
        return Err("Choose a project file up to 25 MiB.".into());
    }
    let revision = file_revision(&info);
    if expected_revision.is_some_and(|expected| expected != revision) {
        return Err("Project file changed during the attachment transfer.".into());
    }
    if offset != 0 && offset >= size {
        return Err("Invalid project file chunk offset.".into());
    }
    let mut bytes = vec![0; (size - offset).min(CHUNK_BYTES) as usize];
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.read_exact(&mut bytes))
        .map_err(|error| format!("Cannot read project file chunk: {error}"))?;
    let after = file.metadata().map_err(|error| error.to_string())?;
    if file_revision(&after) != revision {
        return Err("Project file changed during the attachment transfer.".into());
    }
    Ok(ProjectBinaryChunk {
        content: STANDARD.encode(bytes),
        offset,
        size,
        revision,
    })
}

fn file_revision(info: &Metadata) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        info.dev(),
        info.ino(),
        info.nlink(),
        info.len(),
        info.mtime(),
        info.mtime_nsec(),
        info.ctime(),
        info.ctime_nsec(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        ffi::CString,
        fs,
        os::unix::{ffi::OsStrExt, fs::symlink},
        path::PathBuf,
    };

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("jait-project-binary-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn refuses_links_directories_and_pipes_inside_the_project() {
        let fixture = Fixture::new();
        let root = fixture.0.join("project");
        fs::create_dir(&root).unwrap();
        fs::write(fixture.0.join("outside"), b"outside data").unwrap();
        symlink(fixture.0.join("outside"), root.join("symbolic")).unwrap();
        symlink(&fixture.0, root.join("directory-link")).unwrap();
        symlink(&root, fixture.0.join("root-link")).unwrap();
        fs::hard_link(fixture.0.join("outside"), root.join("hard")).unwrap();
        fs::create_dir(root.join("directory")).unwrap();
        let pipe = CString::new(root.join("pipe").as_os_str().as_bytes()).unwrap();
        // SAFETY: pipe points to a live, NUL-terminated test path.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        for path in [
            "symbolic",
            "directory-link/outside",
            "hard",
            "directory",
            "pipe",
        ] {
            assert!(read_chunk(&root, path, 0, None).is_err(), "allowed {path}");
        }
        fs::write(root.join("file"), b"ordinary project data").unwrap();
        assert!(read_chunk(&root, "file", 0, None).is_ok());
        assert!(read_chunk(&fixture.0.join("root-link"), "file", 0, None).is_err());
    }

    #[test]
    fn accepts_empty_files_and_enforces_exact_attachment_limit() {
        let fixture = Fixture::new();
        let file = fs::File::create(fixture.0.join("attachment")).unwrap();
        let empty = read_chunk(&fixture.0, "attachment", 0, None).unwrap();
        assert!(empty.content.is_empty());
        assert_eq!(empty.size, 0);
        file.set_len(MAX_FILE_BYTES).unwrap();
        assert_eq!(
            read_chunk(&fixture.0, "attachment", 0, None).unwrap().size,
            MAX_FILE_BYTES
        );
        file.set_len(MAX_FILE_BYTES + 1).unwrap();
        assert!(read_chunk(&fixture.0, "attachment", 0, None).is_err());
    }
}
