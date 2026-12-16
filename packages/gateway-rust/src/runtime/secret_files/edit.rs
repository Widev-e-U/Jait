//! Prepare a precise destination without putting its contents in errors or
//! tool results. Commit through the same pinned directory after confirmation.
use super::Input;
use crate::{
    execution::process_runner::ProcessCancellation,
    security::{path_guard::PathGuard, scoped_file::ScopedFileRoot},
};
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const LIMIT: usize = 1024 * 1024;
#[derive(PartialEq, Eq)]
struct Snapshot {
    text: String,
    identity: (u64, u64, i64, i64, i64, i64),
}

fn snapshot(directory: &ScopedFileRoot, name: &Path) -> Option<Option<Snapshot>> {
    let file = match directory.open_regular(name) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(None),
        _ => return None,
    };
    let before = file.metadata().ok()?;
    if before.len() > LIMIT as u64 {
        return None;
    }
    let mut text = String::new();
    (&file)
        .take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    let version = |m: &std::fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.ctime(),
            m.ctime_nsec(),
            m.mtime(),
            m.mtime_nsec(),
        )
    };
    let identity = version(&before);
    if text.len() as u64 != before.len() || version(&file.metadata().ok()?) != identity {
        return None;
    }
    Some(Some(Snapshot { text, identity }))
}

enum Edit {
    Whole,
    Marker {
        at: usize,
        len: usize,
    },
    Field {
        document: Value,
        segments: Vec<String>,
    },
}

fn field<'a>(mut document: &'a mut Value, segments: &[String]) -> Option<&'a mut Value> {
    let (key, parents) = segments.split_last()?;
    for part in parents {
        document = match document {
            Value::Array(items) => {
                let index = part.parse::<usize>().ok()?;
                if index.to_string() != *part {
                    return None;
                }
                items.get_mut(index)?
            }
            Value::Object(map) => map.entry(part.clone()).or_insert_with(|| json!({})),
            _ => return None,
        };
    }
    let item = document
        .as_object_mut()?
        .entry(key.clone())
        .or_insert(Value::Null);
    (item.is_null() || item.is_string()).then_some(item)
}

impl Edit {
    fn prepare(input: &Input, text: Option<&str>) -> Option<(Self, String)> {
        if let Some(id) = &input.mcp_server_id {
            let mut document = serde_json::from_str::<Value>(text?).ok()?;
            let (segments, label) = super::super::external_mcp::header_destination(
                &mut document,
                id,
                input.mcp_header.as_deref()?,
            )?;
            field(&mut document, &segments)?;
            return Some((Self::Field { document, segments }, label));
        }
        if let Some(pointer) = &input.json_pointer {
            let segments: Vec<_> = pointer
                .strip_prefix('/')?
                .split('/')
                .map(|s| s.replace("~1", "/").replace("~0", "~"))
                .collect();
            // The result must remain readable by the gateway's JSON parser.
            if segments.len() > 100 {
                return None;
            }
            let mut document = serde_json::from_str(text.unwrap_or("{}")).ok()?;
            field(&mut document, &segments)?;
            return Some((
                Self::Field { document, segments },
                format!("JSON field {pointer}"),
            ));
        }
        if let Some(marker) = &input.marker {
            let text = text?;
            let at = text.find(marker)?;
            if text.rfind(marker)? != at {
                return None;
            }
            return Some((
                Self::Marker {
                    at,
                    len: marker.len(),
                },
                format!("Text marker {marker}"),
            ));
        }
        text.is_none().then_some((Self::Whole, "New file".into()))
    }

    fn render(self, before: Option<&Snapshot>, secret: String) -> Option<String> {
        match self {
            Self::Whole => Some(secret),
            Self::Marker { at, len } => {
                let mut text = before?.text.clone();
                text.replace_range(at..at + len, &secret);
                Some(text)
            }
            Self::Field {
                mut document,
                segments,
            } => {
                *field(&mut document, &segments)? = Value::String(secret);
                let mut rendered = serde_json::to_string_pretty(&document).ok()?;
                rendered.push('\n');
                Some(rendered)
            }
        }
    }
}

pub(super) struct Target {
    path: PathBuf,
    parent: ScopedFileRoot,
    name: PathBuf,
    before: Option<Snapshot>,
    edit: Edit,
    pub prompt: String,
}

impl Target {
    pub fn prepare(input: &Input, root: &Path, config: PathBuf) -> Option<Self> {
        let path = if input.mcp_server_id.is_some() {
            config
        } else {
            let target = PathGuard::new(root, &[".git".into()], true)
                .ok()?
                .validate(input.path.as_deref()?)
                .ok()?;
            if target == config
                || target
                    .strip_prefix(root)
                    .ok()?
                    .components()
                    .any(|c| c.as_os_str() == ".git")
            {
                return None;
            }
            target
        };
        let parent = ScopedFileRoot::open_canonical(path.parent()?).ok()?;
        let name = PathBuf::from(path.file_name()?);
        let before = snapshot(&parent, &name)?;
        let (edit, description) = Edit::prepare(input, before.as_ref().map(|b| b.text.as_str()))?;
        let prompt = format!(
            "Write to {}\n{description}. The key will be stored as plaintext in this file, with owner-only permissions.",
            path.to_str()?
        );
        Some(Self {
            path,
            parent,
            name,
            before,
            edit,
            prompt,
        })
    }

    pub fn commit(self, secret: String, stop: &ProcessCancellation) -> Option<()> {
        let Self {
            path,
            parent,
            name,
            before,
            edit,
            ..
        } = self;
        let text = edit.render(before.as_ref(), secret)?;
        if text.len() > LIMIT {
            return None;
        }
        let current = || {
            let live = ScopedFileRoot::open_canonical(path.parent()?).ok()?;
            (parent.same_directory(&live).ok()?
                && snapshot(&parent, &name)? == before
                && !stop.is_cancelled())
            .then_some(())
        };
        current()?;
        parent
            .write_private_checked(&name, text.as_bytes(), before.is_none(), || {
                current().ok_or_else(|| io::Error::other("Destination changed"))
            })
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_file_json_pointer_preserves_other_values_and_checks_parents() {
        let mut doc = json!({"servers":[{"id":"test"}],"locked":false});
        let path = ["servers", "0", "headers", "X-Auth"].map(String::from);
        *field(&mut doc, &path).unwrap() = json!("fixture");
        assert_eq!(
            doc["servers"][0],
            json!({"id":"test","headers":{"X-Auth":"fixture"}})
        );
        assert!(field(&mut doc, &["servers".into(), "00".into(), "id".into()]).is_none());
        assert!(field(&mut doc, &["locked".into()]).is_none());
        assert!(field(&mut doc, &["servers".into(), "1".into()]).is_none());
        let marker = Input {
            marker: Some("aba".into()),
            ..Input::default()
        };
        assert!(Edit::prepare(&marker, Some("ababa")).is_none());
    }
}
