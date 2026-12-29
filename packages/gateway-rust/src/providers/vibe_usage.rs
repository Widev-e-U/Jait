//! Best-effort token counters for root and linked child journals beneath an isolated Vibe account.
use super::{account_process::AccountScope, openai_stream::ReportedTokens, usage::parse_acp_usage};
use crate::{runtime::blocking::BlockingLane, security::scoped_file::ScopedFileRoot};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    num::NonZeroU16,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::LazyLock,
};

const MAX_ENTRIES: usize = 64;
const MAX_TURN_BYTES_PER_FILE: u64 = 256 * 1024;
static READS: LazyLock<BlockingLane> =
    LazyLock::new(|| BlockingLane::new(NonZeroU16::new(2).unwrap()));

type FileIdentity = (u64, u64);
type Positions = HashMap<FileIdentity, u64>;

// The provider sees only this container-local account path. Never resolve a
// configured journal against the host filesystem or a project's working tree.
fn unified_path(env: &[(String, String)]) -> Option<PathBuf> {
    let custom = env
        .iter()
        .rev()
        .find(|(k, _)| k == "VIBE_HOME")
        .map(|(_, v)| v.as_str())
        .filter(|v| !crate::text::js_trim(v).is_empty());
    let base = match custom {
        Some(dir) => Path::new(dir).strip_prefix("/home/agent").ok()?,
        None => Path::new(".vibe"),
    };
    if !base
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    Some(base.join("logs/session/unified"))
}

pub(crate) struct TurnJournal {
    account: AccountScope,
    session: String,
    baseline: Baseline,
}

impl TurnJournal {
    pub(crate) async fn start(
        account: AccountScope,
        session: String,
        env: &[(String, String)],
        prior: Option<Progress>,
    ) -> Option<Self> {
        let path = unified_path(env)?;
        let scope = account.clone();
        let id = session.clone();
        let baseline = READS
            .run(move || scope.with_home(|home| Baseline::begin(&home, path, &id, prior)))
            .await
            .ok()??;
        Some(Self {
            account,
            session,
            baseline,
        })
    }
}

/// Keep only cursors and one-way action fingerprints with the parked ACP
/// transport. No handles, prompt text or provider data survive a turn here.
#[derive(Default)]
pub(crate) struct Progress {
    root: Option<FileIdentity>,
    directories: HashMap<String, FileIdentity>,
    offsets: Positions,
    seen: HashSet<[u8; 32]>,
}

pub(crate) async fn fallback(
    reported: Option<Value>,
    protocol_usage: &Value,
    journal: Option<TurnJournal>,
) -> (Option<Value>, Option<Progress>) {
    let Some(TurnJournal {
        account,
        session,
        baseline,
    }) = journal
    else {
        return (reported, None);
    };
    // A provider can alternate protocol and journal accounting. Advance even
    // when the protocol wins so a repeated action cannot be billed next turn.
    let result = READS
        .run(move || account.with_home(|home| baseline.finish(&home, &session)))
        .await
        .ok()
        .flatten();
    let Some((counts, progress)) = result else {
        return (reported, None);
    };
    let chosen = if reported.is_some() || parse_acp_usage(protocol_usage, "prompt").is_some() {
        reported
    } else {
        counts
    };
    (chosen, Some(progress))
}

const MAX_CHILDREN: usize = 64;
const MAX_SESSION_ENTRIES: usize = 4096;
const MAX_FILES: usize = 512;
const MAX_TURN_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SUMMARY_BYTES: u64 = 64 * 1024;
const MAX_ACTIONS: usize = 8192;

struct Baseline {
    path: PathBuf,
    unified: ScopedFileRoot,
    root: ScopedFileRoot,
    children: HashMap<String, Option<ScopedFileRoot>>,
    progress: Progress,
}

fn identity(info: &Metadata) -> FileIdentity {
    (info.dev(), info.ino())
}

fn directory_id(root: &ScopedFileRoot) -> Option<FileIdentity> {
    Some(identity(&root.metadata(Path::new(".")).ok()?))
}

fn root_journal(unified: &ScopedFileRoot, session: &str) -> Option<ScopedFileRoot> {
    let valid = session.len() == 36
        && session.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
    if !valid {
        return None;
    }
    unified
        .open_directory(&Path::new(session).join("journal"))
        .ok()
}

fn child_names(unified: &ScopedFileRoot) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut count = 0;
    unified
        .visit_dir(Path::new("."), |entry| {
            count += 1;
            if count > MAX_SESSION_ENTRIES {
                return Err(io::Error::other("Too many Vibe sessions"));
            }
            let Ok(name) = entry.file_name().into_string() else {
                return Ok(());
            };
            let Some((kind, key)) = name.split_once('-') else {
                return Ok(());
            };
            if kind.eq_ignore_ascii_case("child")
                && (16..=64).contains(&key.len())
                && key.bytes().all(|v| v.is_ascii_hexdigit())
                && entry.file_type()?.is_dir()
            {
                if names.len() == MAX_CHILDREN {
                    return Err(io::Error::other("Too many Vibe child sessions"));
                }
                names.push(name);
            }
            Ok(())
        })
        .ok()?;
    names.sort();
    Some(names)
}

fn linked_journal(unified: &ScopedFileRoot, name: &str, session: &str) -> Option<ScopedFileRoot> {
    let child = unified.open_directory(Path::new(name)).ok()?;
    let file = child.open_regular(Path::new("listing-summary.json")).ok()?;
    if file.metadata().ok()?.len() > MAX_SUMMARY_BYTES {
        return None;
    }
    let mut bytes = vec![];
    file.take(MAX_SUMMARY_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_SUMMARY_BYTES {
        return None;
    }
    let document: Value = serde_json::from_slice(&bytes).ok()?;
    let linked = ["session", "identity"].iter().any(|&field| {
        let value = &document["entry"][field];
        value["rootSessionId"].as_str() == Some(session)
            || value["root_session_id"].as_str() == Some(session)
    });
    if !linked {
        return None;
    }
    child.open_directory(Path::new("journal")).ok()
}

impl Baseline {
    fn begin(
        home: &ScopedFileRoot,
        path: PathBuf,
        session: &str,
        prior: Option<Progress>,
    ) -> Option<Self> {
        let unified = home.open_directory(&path).ok()?;
        let root = root_journal(&unified, session)?;
        let root_id = directory_id(&root)?;
        let mut progress = prior
            .filter(|p| p.root == Some(root_id))
            .unwrap_or_default();
        progress.root = Some(root_id);
        let old_dirs = std::mem::take(&mut progress.directories);
        let old_offsets = std::mem::take(&mut progress.offsets);
        let mut capture = |name: &str, dir: &ScopedFileRoot| -> Option<()> {
            let current = directory_id(dir)?;
            let previous = old_dirs.get(name) == Some(&current);
            progress.directories.insert(name.to_owned(), current);
            for name in journal_names(dir)? {
                let Ok(file) = dir.open_regular(Path::new(&name)) else {
                    continue;
                };
                let meta = file.metadata().ok()?;
                let key = identity(&meta);
                let mut offset = meta.len();
                if previous && let Some(&next) = old_offsets.get(&key) {
                    offset = next;
                }
                if progress.offsets.len() >= MAX_FILES {
                    return None;
                }
                progress.offsets.insert(key, offset);
            }
            Some(())
        };
        capture(session, &root)?;
        let mut children = HashMap::new();
        for name in child_names(&unified)? {
            let child = linked_journal(&unified, &name, session);
            if let Some(dir) = &child {
                capture(&name, dir)?;
            }
            children.insert(name, child);
        }
        Some(Self {
            path,
            unified,
            root,
            children,
            progress,
        })
    }

    fn finish(mut self, home: &ScopedFileRoot, session: &str) -> Option<(Option<Value>, Progress)> {
        let unified = home.open_directory(&self.path).ok()?;
        let root = root_journal(&unified, session)?;
        if !self.unified.same_directory(&unified).ok()? || !self.root.same_directory(&root).ok()? {
            return None;
        }
        let mut budget = MAX_TURN_BYTES;
        let mut totals = ReportedTokens::default();
        let offsets = std::mem::take(&mut self.progress.offsets);
        self.progress.directories.clear();
        let mut scan = |name: &str, dir: &ScopedFileRoot| -> Option<()> {
            self.progress
                .directories
                .insert(name.to_owned(), directory_id(dir)?);
            for name in journal_names(dir)? {
                let Ok(file) = dir.open_regular(Path::new(&name)) else {
                    continue;
                };
                let info = file.metadata().ok()?;
                let file_id = identity(&info);
                let start = offsets.get(&file_id).copied().unwrap_or(0);
                if self.progress.offsets.len() >= MAX_FILES {
                    return None;
                }
                let (bytes, next) = appended_lines(file, start, info.len(), &mut budget)?;
                self.progress.offsets.insert(file_id, next);
                for line in bytes.split(|byte| *byte == b'\n').filter(|l| !l.is_empty()) {
                    let Ok(record) = serde_json::from_slice::<Value>(line) else {
                        continue;
                    };
                    if record["type"] != "action_result" {
                        continue;
                    }
                    let payload = &record["payload"];
                    let result = &payload["result"];
                    let Some(id) = result["action_id"]
                        .as_str()
                        .or_else(|| payload["action_id"].as_str())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let key: [u8; 32] = Sha256::digest(id.as_bytes()).into();
                    if self.progress.seen.len() < MAX_ACTIONS
                        && !self.progress.seen.contains(&key)
                        && let Some(counts) = parse_acp_usage(&result["result"]["usage"], id)
                    {
                        self.progress.seen.insert(key);
                        totals.add_counts(&counts);
                    }
                }
            }
            Some(())
        };
        scan(session, &root)?;
        for name in child_names(&unified)? {
            let Some(dir) = linked_journal(&unified, &name, session) else {
                continue;
            };
            match self.children.get(&name) {
                Some(Some(previous)) if !previous.same_directory(&dir).ok()? => continue,
                // Never replay an existing directory merely relabelled as a child.
                Some(None) => continue,
                _ => {}
            }
            scan(&name, &dir)?;
            if !dir
                .same_directory(&linked_journal(&unified, &name, session)?)
                .ok()?
            {
                return None;
            }
        }
        if !self
            .unified
            .same_directory(&home.open_directory(&self.path).ok()?)
            .ok()?
            || !self
                .root
                .same_directory(&root_journal(&unified, session)?)
                .ok()?
        {
            return None;
        }
        Some((totals.stream_usage(), self.progress))
    }
}

fn journal_names(journal: &ScopedFileRoot) -> Option<Vec<std::ffi::OsString>> {
    let mut names = Vec::new();
    let mut entries = 0;
    journal
        .visit_dir(Path::new("."), |entry| {
            entries += 1;
            if entries > MAX_ENTRIES {
                return Err(io::Error::other(
                    "Vibe journal directory exceeds entry limit",
                ));
            }
            if entry.file_type()?.is_file()
                && entry.path().extension().is_some_and(|ext| ext == "jsonl")
            {
                names.push(entry.file_name());
            }
            Ok(())
        })
        .ok()?;
    names.sort();
    Some(names)
}

fn appended_lines(
    mut file: File,
    offset: u64,
    size: u64,
    budget: &mut u64,
) -> Option<(Vec<u8>, u64)> {
    let start = if size < offset { 0 } else { offset };
    let added = size - start;
    if added == 0 || added > MAX_TURN_BYTES_PER_FILE {
        return Some((Vec::new(), size));
    }
    *budget = budget.checked_sub(added)?;
    let mut boundary = *b"\n";
    if start > 0 {
        file.seek(SeekFrom::Start(start - 1)).ok()?;
        file.read_exact(&mut boundary).ok()?;
    }
    let mut bytes = Vec::new();
    file.take(added).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != added {
        return None;
    }
    let Some(last) = bytes.iter().rposition(|b| *b == b'\n') else {
        return Some((vec![], start));
    };
    bytes.truncate(last + 1);
    let next = start + bytes.len() as u64;
    if boundary[0] != b'\n' {
        // This fragment started before the first turn we observed.
        let first = bytes.iter().position(|b| *b == b'\n')?;
        bytes.drain(..=first);
    }
    Some((bytes, next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, io::Write as _};

    pub(super) const SESSION: &str = "123e4567-e89b-42d3-a456-426614174000";

    pub(super) struct Fixture {
        pub(super) home: PathBuf,
        pub(super) scope: ScopedFileRoot,
        pub(super) journal: PathBuf,
    }

    impl Fixture {
        pub(super) fn new() -> Self {
            let home = std::env::temp_dir().join(format!("vibe-usage-{}", uuid::Uuid::new_v4()));
            let journal = home
                .join(".vibe/logs/session/unified")
                .join(SESSION)
                .join("journal");
            fs::create_dir_all(&journal).unwrap();
            let scope = ScopedFileRoot::open(&home).unwrap();
            Self {
                home,
                scope,
                journal,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    pub(super) fn line(id: &str, input: u32) -> String {
        format!(
            "{}\n",
            json!({
                "type": "action_result",
                "payload": {
                    "action_id": id,
                    "result": { "result": { "usage": {"input_tokens": input, "output_tokens": 2} } }
                }
            })
        )
    }

    #[test]
    fn vibe_usage_reads_only_new_complete_unique_scoped_records() {
        let f = Fixture::new();
        let old = f.journal.join("old.jsonl");
        fs::write(
            &old,
            format!("{}{}", line("old", 100), &line("partial", 40)[..8]),
        )
        .unwrap();
        let baseline =
            Baseline::begin(&f.scope, unified_path(&[]).unwrap(), SESSION, None).unwrap();
        let moved = f.journal.join("renamed.jsonl");
        fs::rename(old, &moved).unwrap();
        write!(
            fs::OpenOptions::new().append(true).open(moved).unwrap(),
            "{}{}",
            &line("partial", 40)[8..],
            line("new", 10)
        )
        .unwrap();
        fs::write(
            f.journal.join("rotation.jsonl"),
            format!(
                "not JSON\n{}{}{}",
                line("new", 10),
                line("other", 5),
                line("unfinished", 100).trim_end()
            ),
        )
        .unwrap();

        let external = f.home.join("unrelated.jsonl");
        fs::write(&external, line("unrelated", 1000)).unwrap();
        fs::hard_link(&external, f.journal.join("hard.jsonl")).unwrap();
        std::os::unix::fs::symlink(&external, f.journal.join("soft.jsonl")).unwrap();
        let oversized = File::create(f.journal.join("large.jsonl")).unwrap();
        oversized.set_len(MAX_TURN_BYTES_PER_FILE + 1).unwrap();

        assert_eq!(
            baseline.finish(&f.scope, SESSION).and_then(|v| v.0),
            Some(json!({"prompt_tokens": 15, "completion_tokens": 4, "total_tokens": 19})),
        );
        assert!(Baseline::begin(&f.scope, unified_path(&[]).unwrap(), "../other", None).is_none());
    }

    #[test]
    fn vibe_usage_rejects_replaced_journal_directory() {
        let f = Fixture::new();
        let baseline =
            Baseline::begin(&f.scope, unified_path(&[]).unwrap(), SESSION, None).unwrap();
        fs::rename(&f.journal, f.journal.with_file_name("previous")).unwrap();
        fs::create_dir(&f.journal).unwrap();
        fs::write(f.journal.join("replacement.jsonl"), line("replacement", 10)).unwrap();
        assert_eq!(baseline.finish(&f.scope, SESSION).and_then(|v| v.0), None);
    }

    #[tokio::test]
    async fn vibe_usage_keeps_protocol_totals() {
        let reported = json!({"prompt_tokens": 8, "completion_tokens": 2, "total_tokens": 10});
        let protocol = json!({"inputTokens": 8, "outputTokens": 2});
        assert_eq!(
            fallback(Some(reported.clone()), &protocol, None).await.0,
            Some(reported)
        );
    }
}

#[cfg(test)]
#[path = "vibe_usage_tests.rs"]
mod reference_tests;
