use super::*;
use std::{io::Read, path::Path, sync::LazyLock};

pub(super) fn valid(source: &Value) -> bool {
    static PATH: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"^(?:[a-zA-Z0-9_ -][a-zA-Z0-9_. -]*/)*[a-zA-Z0-9_ -][a-zA-Z0-9_. -]*\.json$",
        )
        .unwrap()
    });
    let label = |s: &str| !s.is_empty() && s.encode_utf16().count() <= 128;
    source["path"]
        .as_str()
        .is_some_and(|s| s.len() <= 512 && PATH.is_match(s))
        && match source["type"].as_str() {
            Some("file") => source.as_object().unwrap().len() == 2,
            Some("json") => {
                source.as_object().unwrap().len() == 5
                    && source["collection"].as_str().is_some_and(label)
                    && source["unit"].as_str().is_some_and(|s| {
                        !s.trim().is_empty() && s.trim().encode_utf16().count() <= 32
                    })
                    && source["completedWhen"].as_object().is_some_and(|m| {
                        !m.is_empty()
                            && m.iter().all(|(k, v)| {
                                label(k)
                                    && v.as_str().is_some_and(|s| s.encode_utf16().count() <= 128)
                            })
                    })
            }
            _ => false,
        }
}
fn read(root: &Path, source: &Value) -> Option<LoopMeasurement> {
    if !root.is_absolute() || !valid(source) {
        return None;
    }
    let path = crate::security::path_guard::PathGuard::new(root, &[], true)
        .ok()?
        .validate_with_symlink_check(source["path"].as_str()?)
        .ok()?;
    if path.canonicalize().ok()? != path {
        return None;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(&path).ok()?;
    let stat = file.metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if stat.nlink() != 1 {
            return None;
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        if std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()? != path {
            return None;
        }
    }
    if !stat.is_file() || stat.len() > 4194304 {
        return None;
    }
    let mut bytes = Vec::new();
    if file.take(4194305).read_to_end(&mut bytes).ok()? as u64 != stat.len() {
        return None;
    }
    let data: Value = serde_json::from_slice(&bytes).ok()?;
    let mut result = json!({"workId":"automatic","total":data["total"],"completed":data["completed"],"unit":data["unit"]});
    if source["type"] == "json" {
        let rows = data[source["collection"].as_str()?].as_array()?;
        if !rows.iter().all(Value::is_object) {
            return None;
        }
        let fields = source["completedWhen"].as_object()?;
        result = json!({"workId":"automatic","unit":source["unit"],"total":rows.len(),"completed":rows.iter().filter(|row| fields.iter().all(|(k,v)| row[k]==*v)).count()});
    }
    measurement(&result)
}
impl ChatLoopService<'_> {
    pub fn set_progress(
        &self,
        id: &str,
        user: Option<&str>,
        input: &Value,
        root: Option<&Path>,
    ) -> Result<ChatLoop, String> {
        // Mirrors the reference guard: every failure here is the same error,
        // and a root mismatch only rejects when the loop already has one.
        const ERR: &str = "Check the current loop revision and project";
        let mut state = self.get(id, user)?.ok_or(ERR)?;
        let src = input.get("progressSource").ok_or(ERR)?;
        let session = SessionService::new(self.db)
            .get(id, user)
            .map_err(|e| e.to_string())?
            .ok_or("Missing session")?;
        let meta: Value = serde_json::from_str(session.metadata.as_deref().unwrap_or_default())
            .map_err(|e| e.to_string())?;
        let existing_root = meta["loop"]["workspaceRoot"]
            .as_str()
            .filter(|s| !s.is_empty());
        let root_str = root.and_then(Path::to_str);
        if input["revision"].as_f64() != Some(state.revision)
            || (!src.is_null() && !valid(src))
            || existing_root.is_some_and(|existing| Some(existing) != root_str)
        {
            return Err(ERR.into());
        }
        state.progress_source = (!src.is_null()).then(|| src.clone());
        state.progress_snapshot = None;
        state.measurement = None;
        let workspace_root = root_str
            .map(String::from)
            .map(|s| serde_json::to_string(&s).unwrap_or_default());
        self.save(id, state, user, LoopWrite::Configure { workspace_root })
    }
    pub fn refresh_progress(&self) -> Result<(), String> {
        let mut stmt=self.db.prepare("SELECT id,metadata FROM sessions WHERE status='active' AND instr(metadata,'\"progressSource\"')>0").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        for (id, raw) in rows {
            if let Some(state) = read_chat_loop(Some(&raw))
                && state.status == "running"
                && state.progress_source.is_some()
            {
                let _ = self.save(&id, state, None, LoopWrite::Observe);
            }
        }
        Ok(())
    }
    pub(super) fn observe(
        &self,
        state: &mut ChatLoop,
        raw: Option<&str>,
        project: Option<&str>,
        write: &LoopWrite,
    ) -> Result<bool, String> {
        let Some(source) = &state.progress_source else {
            return Ok(false);
        };
        let meta: Value = raw
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let (root, node) = match write {
            LoopWrite::Replace {
                workspace_root,
                execution_node_id,
                ..
            } => (
                workspace_root
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<String>(s).ok()),
                execution_node_id
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<String>(s).ok()),
            ),
            LoopWrite::Configure { workspace_root } => (
                workspace_root
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<String>(s).ok()),
                meta["loop"]["executionNodeId"].as_str().map(String::from),
            ),
            _ => (
                meta["loop"]["workspaceRoot"].as_str().map(String::from),
                meta["loop"]["executionNodeId"].as_str().map(String::from),
            ),
        };
        let observed = root
            .filter(|s| Some(s.as_str()) == project && node.is_none_or(|n| n == "gateway"))
            .and_then(|s| read(Path::new(&s), source));
        let status = if observed.is_some() {
            "current"
        } else if state.measurement.is_some() {
            "stale"
        } else {
            "error"
        };
        let next = observed.or_else(|| state.measurement.clone());
        let prev = state.progress_snapshot.as_ref();
        if prev.is_some_and(|p| p["status"] == status) && json!(next) == json!(state.measurement) {
            return Ok(false);
        }
        state.measurement = next;
        state.progress_snapshot = Some(
            json!({"sequence":prev.and_then(|p|p["sequence"].as_u64()).unwrap_or(0).saturating_add(1),"status":status,"observedAt":iso((self.runtime.clock)())?}),
        );
        Ok(true)
    }
}
#[test]
fn progress_sources() {
    let dir = std::env::temp_dir().join(format!("loop-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("data.json");
    let src = json!({"type":"json","path":"data.json","collection":"rows","completedWhen":{"status":"done"},"unit":"rows"});
    assert!(read(&dir, &src).is_none());
    std::fs::write(&path, r#"{"rows":[{"status":"done"},{}]}"#).unwrap();
    assert_eq!(read(&dir, &src).unwrap().completed, 1);
    assert!(!valid(&json!({"type":"file","path":"../data.json"})));
    std::fs::write(&path, r#"{"completed":2,"total":3,"unit":"tasks"}"#).unwrap();
    assert_eq!(
        read(&dir, &json!({"type":"file","path":"data.json"}))
            .unwrap()
            .total,
        3
    );
    for invalid in [
        r#"{"rows":[{}, null]}"#,
        r#"{"rows":[[]]}"#,
        r#"{"rows":{}}"#,
        "{",
    ] {
        std::fs::write(&path, invalid).unwrap();
        assert!(read(&dir, &src).is_none());
    }
    let mut multi = src.clone();
    multi["completedWhen"]["scope"] = json!("local");
    std::fs::write(
        &path,
        r#"{"rows":[{"status":"done","scope":"local"},{"status":"done"},{"scope":"local"}]}"#,
    )
    .unwrap();
    assert_eq!(read(&dir, &multi).unwrap().completed, 1);
    #[cfg(unix)]
    {
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        multi["path"] = json!("link.json");
        assert!(read(&dir, &multi).is_none());
        std::fs::hard_link(&path, dir.join("second.json")).unwrap();
        assert!(read(&dir, &src).is_none());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
