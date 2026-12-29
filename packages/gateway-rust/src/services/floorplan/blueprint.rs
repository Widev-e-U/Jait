use std::{
    collections::HashSet,
    io::{self, BufReader, Read},
    path::Path,
    process::Stdio,
    time::Duration,
};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::OwnedMutexGuard,
};

use super::{FLOORPLAN_DIR, read_capped, read_json_with_optional_bom};
use crate::security::scoped_file::ScopedFileRoot;

const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_SCAN_BYTES: usize = 64 * 1024 * 1024;
const CONVERTER: &str = include_str!("blueprint.mjs");

#[derive(Deserialize)]
struct Graph {
    meta: Option<GraphMeta>,
}

#[derive(Deserialize)]
struct GraphMeta {
    blueprint: Option<Value>,
}

#[derive(Deserialize)]
struct Scan {
    files: Vec<PlannedFile>,
}

#[derive(Deserialize)]
struct PlannedFile {
    path: String,
}

pub(super) struct Blueprint {
    scope: ScopedFileRoot,
    input: Vec<u8>,
}

impl Blueprint {
    pub(super) fn read(root: &Path) -> io::Result<Option<Self>> {
        let scope = match ScopedFileRoot::open_canonical(root) {
            Ok(scope) => scope,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let graph = match scope.open_regular(&Path::new(FLOORPLAN_DIR).join("graph.json")) {
            Ok(graph) => graph,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let graph: Option<Graph> = read_json_with_optional_bom(BufReader::new(graph)).ok();
        let marker = graph.and_then(|graph| graph.meta?.blueprint);
        if !marker.is_some_and(|marker| marker.is_object()) {
            return Ok(None);
        }

        let plan = read_input(&scope, "plan.json")?;
        let architecture = read_input(&scope, "architecture.json")?;
        let input = serde_json::to_vec(&json!({ "plan": plan, "architecture": architecture }))?;
        Ok(Some(Self { scope, input }))
    }

    pub(super) async fn write_scan(
        self,
        node_bin: &Path,
        skill_dir: &Path,
        root: &Path,
        timeout: Duration,
        max_diagnostics: usize,
        guard: OwnedMutexGuard<()>,
    ) -> io::Result<OwnedMutexGuard<()>> {
        let module = std::path::absolute(skill_dir.join("scripts/lib/blueprint.mjs"))?;
        let mut child = Command::new(node_bin)
            .args(["--input-type=module", "--eval", CONVERTER, "--"])
            .arg(module)
            .arg(root)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped converter input");
        let mut stdout = child
            .stdout
            .take()
            .expect("piped converter output")
            .take(MAX_SCAN_BYTES as u64 + 1);
        let mut stderr = child.stderr.take().expect("piped converter diagnostics");
        let convert = async {
            tokio::try_join!(
                async move {
                    stdin.write_all(&self.input).await?;
                    stdin.shutdown().await
                },
                async {
                    let mut scan = Vec::new();
                    stdout.read_to_end(&mut scan).await?;
                    if scan.len() > MAX_SCAN_BYTES {
                        return Err(io::Error::other("Blueprint scan exceeds the output limit"));
                    }
                    Ok(scan)
                },
                async { Ok(read_capped(&mut stderr, max_diagnostics).await) },
                child.wait(),
            )
        };
        let (_, scan, diagnostics, status) =
            tokio::time::timeout(timeout, convert).await.map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "Blueprint conversion timed out")
            })??;
        if !status.success() {
            return Err(io::Error::other(if diagnostics.trim().is_empty() {
                format!("Blueprint conversion failed ({status})")
            } else {
                diagnostics.trim().to_owned()
            }));
        }
        // The commit can outlive a canceled request. Keep the script lock until
        // the scoped replacement has finished.
        tokio::task::spawn_blocking(move || {
            validate_file_identities(&scan)?;
            self.scope
                .write_file(&Path::new(FLOORPLAN_DIR).join(".cache/scan.json"), &scan)?;
            Ok(guard)
        })
        .await
        .map_err(io::Error::other)?
    }
}

fn validate_file_identities(scan: &[u8]) -> io::Result<()> {
    let scan: Scan = serde_json::from_slice(scan)?;
    let mut identities = HashSet::with_capacity(scan.files.len());
    for (index, file) in scan.files.iter().enumerate() {
        let segments: Vec<_> = file
            .path
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
            .collect();
        if !identities.insert(segments) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "files[{index}] ({:?}).path duplicates an earlier file",
                    file.path
                ),
            ));
        }
    }
    Ok(())
}

fn read_input(scope: &ScopedFileRoot, name: &str) -> io::Result<Value> {
    let read = || -> io::Result<Value> {
        let file = scope.open_regular(&Path::new(FLOORPLAN_DIR).join(name))?;
        let mut bytes = Vec::new();
        file.take(MAX_INPUT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(io::Error::other("file exceeds the input limit"));
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        Ok(serde_json::from_slice(bytes)?)
    };
    read().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Cannot read Floorplan {name}: {error}"),
        )
    })
}
