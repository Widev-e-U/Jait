use std::{
    fs::File,
    io::{self, Read, Seek},
    os::fd::FromRawFd,
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

use serde::de::DeserializeOwned;
use serde_json::Value;
use sha1::{Digest, Sha1};

use super::{FLOORPLAN_DIR, read_json_with_optional_bom, resolve_project_root};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};

#[path = "bun_route_tables.rs"]
mod bun_route_tables;
#[path = "csharp_comment_guards.rs"]
mod csharp_comment_guards;
#[path = "express_all_links.rs"]
mod express_all_links;
#[path = "fetch_body_links.rs"]
mod fetch_body_links;
#[path = "nuxt_links.rs"]
mod nuxt_links;
#[path = "serverless_routes.rs"]
mod serverless_routes;
#[path = "typed_module_imports.rs"]
mod typed_module_imports;

const MAX_SCANNED_SOURCE_BYTES: u64 = 128 * 1024;
const MAX_SCAN_BYTES: u64 = 16 * 1024 * 1024;
const BUNDLED_BUILDER: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/build.mjs");
// The bundled filename helper keeps these words uppercase.
const ACRONYMS: &[&str] = &[
    "api", "ui", "ux", "id", "ids", "sku", "skus", "csv", "url", "urls", "http", "db", "sql", "bc",
    "mcp", "pos", "gcs", "s3", "aws", "gcp", "jwt", "pdf", "ai", "llm", "cli", "css", "html",
    "json", "xml", "oauth", "sso", "cdn", "dns", "ip", "io", "qa", "ci", "cd", "crud", "rpc",
    "grpc", "sdk", "ttl", "uuid", "mtg",
];

pub(super) fn private_scan(root: &Path, skill_dir: &Path) -> Option<File> {
    if !Path::new("/proc/self/fd").is_dir() {
        return None;
    }
    // A configured copy of the bundled skill supports the same scan input.
    // Other scripts keep their normal invocation and arguments.
    let skill_dir = resolve_project_root(&root.join(skill_dir));
    let skill = ScopedFileRoot::open_canonical(&skill_dir).ok()?;
    if !matches_script(&skill, "scripts/build.mjs", BUNDLED_BUILDER) {
        return None;
    }

    let project = ScopedFileRoot::open_canonical(root).ok()?;
    let mut scan: Value = read_scoped_json(
        &project,
        &Path::new(FLOORPLAN_DIR).join(".cache/scan.json"),
        MAX_SCAN_BYTES,
    )
    .ok()?;
    if scan["version"].as_u64() != Some(1) || scan.get("blueprint").is_some() {
        return None;
    }

    let mut changed = super::next_pages_screens::restore(&mut scan, &project, &skill);
    for file in scan.get_mut("files")?.as_array_mut()? {
        let Some(file) = file.as_object_mut() else {
            continue;
        };
        if file.contains_key("name") || file.get("category").and_then(Value::as_str) != Some("code")
        {
            continue;
        }
        let Some(label) = file
            .get("path")
            .and_then(Value::as_str)
            .and_then(dotted_label)
        else {
            continue;
        };
        file.insert("name".into(), Value::String(label));
        changed = true;
    }
    changed |= super::supabase_routes::scope(&mut scan, &skill);
    changed |= bun_route_tables::scope(&mut scan, root, &project, &skill);
    changed |= csharp_comment_guards::scope(&mut scan, root, &project, &skill);
    changed |= fetch_body_links::scope(&mut scan, root, &project, &skill);
    changed |= serverless_routes::scope(&mut scan, root, &project, &skill);
    changed |= nuxt_links::scope(&mut scan, root, &project, &skill);
    changed |= typed_module_imports::scope(&mut scan, root, &project, &skill);
    changed |= express_all_links::restore(&mut scan, root, &project, &skill);
    if !changed {
        return None;
    }
    seal_scan(&scan)
}

pub(super) fn serverless_scanner_supports_origin(root: &Path, skill_dir: &Path) -> bool {
    let skill_dir = resolve_project_root(&root.join(skill_dir));
    ScopedFileRoot::open_canonical(&skill_dir)
        .is_ok_and(|skill| serverless_routes::matches_scanner(&skill))
}

pub(super) fn matches_script(scope: &ScopedFileRoot, path: &str, expected: &[u8]) -> bool {
    scope.open_regular(Path::new(path)).is_ok_and(|file| {
        let mut bytes = Vec::new();
        file.take(expected.len() as u64 + 1)
            .read_to_end(&mut bytes)
            .is_ok()
            && bytes == expected
    })
}

fn read_scanned_source(
    path: &str,
    file: &Value,
    project: &ScopedFileRoot,
    guard: &PathGuard,
    remaining: &mut u64,
) -> Option<String> {
    if file.get("category")?.as_str()? != "code" {
        return None;
    }
    let expected = file.get("h")?.as_str()?;
    let bytes = read_scanned_bytes(path, file, project, guard, remaining)?;
    // This is the bundled scanner's content identifier. A different source
    // snapshot cannot supply evidence for these route lines.
    if hex::encode(&Sha1::digest(&bytes)[..6]) != expected {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn read_scanned_bytes(
    path: &str,
    file: &Value,
    project: &ScopedFileRoot,
    guard: &PathGuard,
    remaining: &mut u64,
) -> Option<Vec<u8>> {
    let relative = Path::new(path);
    if file.get("tooLarge").is_some()
        || !relative.components().all(|part| matches!(
            part, Component::Normal(name) if name.to_str().is_some_and(|name|
                !name.starts_with('.') && !matches!(name, "node_modules" | "venv" | "site-packages" | "__pycache__"))
        ))
        || !guard.is_allowed(path)
    {
        return None;
    }

    let size = file.get("bytes")?.as_u64()?;
    if size == 0 || size > MAX_SCANNED_SOURCE_BYTES || size > *remaining {
        return None;
    }
    let file = project.open_regular(relative).ok()?;
    *remaining -= size;
    let metadata = file.metadata().ok()?;
    if metadata.len() != size || metadata.nlink() != 1 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(size + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == size).then_some(bytes)
}

pub(super) fn read_scoped_json<T: DeserializeOwned>(
    scope: &ScopedFileRoot,
    path: &Path,
    max_bytes: u64,
) -> io::Result<T> {
    let file = scope.open_regular(path)?;
    if file.metadata()?.len() > max_bytes {
        return Err(io::Error::other("Floorplan input exceeds the size limit"));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::other("Floorplan input exceeds the size limit"));
    }
    read_json_with_optional_bom(bytes.as_slice())
}

fn dotted_label(path: &str) -> Option<String> {
    let name = Path::new(path).file_name()?.to_str()?;
    let (stem, extension) = name.rsplit_once('.')?;
    if name.len() > 255 || !stem.contains('.') || !simple_word(extension) {
        return None;
    }

    let mut label = String::with_capacity(stem.len());
    for word in stem.split('.') {
        if !simple_word(word) || matches!(word, "test" | "spec") {
            return None;
        }
        if !label.is_empty() {
            label.push(' ');
        }
        if ACRONYMS.contains(&word) {
            label.push_str(&word.to_ascii_uppercase());
        } else {
            label.push_str(word);
        }
    }
    label.get_mut(..1)?.make_ascii_uppercase();
    Some(label)
}

fn simple_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn seal_scan(scan: &Value) -> Option<File> {
    // SAFETY: the name is a constant C string. CLOEXEC protects other subprocesses.
    let fd = unsafe {
        libc::memfd_create(
            c"jait-floorplan-scan".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: memfd_create returned a new descriptor owned by this File.
    let mut file = unsafe { File::from_raw_fd(fd) };
    if fd <= libc::STDERR_FILENO {
        return None;
    }
    File::open(format!("/proc/self/fd/{fd}")).ok()?;
    serde_json::to_writer(&mut file, scan).ok()?;
    if file.metadata().ok()?.len() > MAX_SCAN_BYTES {
        return None;
    }
    file.rewind().ok()?;
    let seals = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    // SAFETY: the descriptor belongs to file and the arguments are valid seals.
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) } < 0 {
        return None;
    }
    Some(file)
}
