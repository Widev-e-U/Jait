//! Best-effort token counters for root journals beneath an isolated Vibe account.
use super::{account_process::AccountScope, openai_stream::ReportedTokens, usage::parse_acp_usage};
use crate::{runtime::blocking::BlockingLane, security::scoped_file::ScopedFileRoot};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    num::NonZeroU16,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::LazyLock,
};

const MAX_ENTRIES: usize = 64;
const MAX_TURN_BYTES_PER_FILE: u64 = 256 * 1024;
static READS: LazyLock<BlockingLane> =
    LazyLock::new(|| BlockingLane::new(NonZeroU16::new(2).unwrap()));

type FileIdentity = (u64, u64);
type Positions = HashMap<FileIdentity, u64>;

pub(crate) fn uses_default_home(env: &[(String, String)]) -> bool {
    env.iter()
        .rev()
        .find(|(key, _)| key == "VIBE_HOME")
        .is_none_or(|(_, value)| value.trim().is_empty() || value == "/home/agent/.vibe")
}

pub(crate) struct TurnJournal {
    account: AccountScope,
    session: String,
    baseline: Baseline,
}

impl TurnJournal {
    pub(crate) async fn start(account: AccountScope, session: String) -> Option<Self> {
        let scope = account.clone();
        let id = session.clone();
        let baseline = READS
            .run(move || scope.with_home(|home| Baseline::capture(&home, &id)))
            .await
            .ok()??;
        Some(Self {
            account,
            session,
            baseline,
        })
    }
}

pub(crate) async fn fallback(
    reported: Option<Value>,
    protocol_usage: &Value,
    journal: Option<TurnJournal>,
) -> Option<Value> {
    if reported.is_some() || parse_acp_usage(protocol_usage, "prompt").is_some() {
        return reported;
    }
    let TurnJournal {
        account,
        session,
        baseline,
    } = journal?;
    READS
        .run(move || account.with_home(|home| baseline.usage(&home, &session)))
        .await
        .ok()?
}

struct Baseline {
    journal: ScopedFileRoot,
    positions: Positions,
}

impl Baseline {
    fn capture(home: &ScopedFileRoot, session: &str) -> Option<Self> {
        let journal = open_journal(home, session)?;
        let positions = journal_names(&journal)?
            .into_iter()
            .filter_map(|name| {
                let info = journal
                    .open_regular(Path::new(&name))
                    .ok()?
                    .metadata()
                    .ok()?;
                Some((identity(&info), info.len()))
            })
            .collect();
        Some(Self { journal, positions })
    }

    fn usage(self, home: &ScopedFileRoot, session: &str) -> Option<Value> {
        let journal = open_journal(home, session)?;
        if !self.journal.same_directory(&journal).ok()? {
            return None;
        }
        let mut totals = ReportedTokens::default();
        let mut seen = HashSet::new();
        for name in journal_names(&journal)? {
            let Ok(file) = journal.open_regular(Path::new(&name)) else {
                continue;
            };
            let Ok(info) = file.metadata() else { continue };
            let offset = self.positions.get(&identity(&info)).copied().unwrap_or(0);
            let Some(bytes) = appended_lines(file, offset, info.len()) else {
                continue;
            };
            for line in bytes.split_inclusive(|byte| *byte == b'\n') {
                if line.last() != Some(&b'\n') {
                    break;
                }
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
                    .filter(|id| !id.is_empty())
                else {
                    continue;
                };
                if !seen.contains(id)
                    && let Some(counts) = parse_acp_usage(&result["result"]["usage"], id)
                {
                    seen.insert(id.to_owned());
                    totals.add_counts(&counts);
                }
            }
        }
        totals.stream_usage()
    }
}

fn identity(info: &Metadata) -> FileIdentity {
    (info.dev(), info.ino())
}

fn open_journal(home: &ScopedFileRoot, session: &str) -> Option<ScopedFileRoot> {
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
    home.open_directory(
        &Path::new(".vibe/logs/session/unified")
            .join(session)
            .join("journal"),
    )
    .ok()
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

fn appended_lines(mut file: File, offset: u64, size: u64) -> Option<Vec<u8>> {
    let added = size.checked_sub(offset)?;
    if added == 0 || added > MAX_TURN_BYTES_PER_FILE {
        return None;
    }
    let mut boundary = [b'\n'];
    if offset > 0 {
        file.seek(SeekFrom::Start(offset - 1)).ok()?;
        file.read_exact(&mut boundary).ok()?;
    }
    let mut bytes = Vec::new();
    file.take(added).read_to_end(&mut bytes).ok()?;
    if boundary[0] != b'\n' {
        // The existing partial record began before this turn.
        let first = bytes.iter().position(|byte| *byte == b'\n')?;
        bytes.drain(..=first);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, io::Write as _, path::PathBuf};

    const SESSION: &str = "123e4567-e89b-42d3-a456-426614174000";

    struct Fixture {
        home: PathBuf,
        scope: ScopedFileRoot,
        journal: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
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

    fn line(id: &str, input: u32) -> String {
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
        let baseline = Baseline::capture(&f.scope, SESSION).unwrap();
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
            baseline.usage(&f.scope, SESSION),
            Some(json!({"prompt_tokens": 15, "completion_tokens": 4, "total_tokens": 19})),
        );
        assert!(Baseline::capture(&f.scope, "../other").is_none());
    }

    #[test]
    fn vibe_usage_rejects_replaced_journal_directory() {
        let f = Fixture::new();
        let baseline = Baseline::capture(&f.scope, SESSION).unwrap();
        fs::rename(&f.journal, f.journal.with_file_name("previous")).unwrap();
        fs::create_dir(&f.journal).unwrap();
        fs::write(f.journal.join("replacement.jsonl"), line("replacement", 10)).unwrap();
        assert_eq!(baseline.usage(&f.scope, SESSION), None);
    }

    #[tokio::test]
    async fn vibe_usage_keeps_protocol_totals() {
        let reported = json!({"prompt_tokens": 8, "completion_tokens": 2, "total_tokens": 10});
        let protocol = json!({"inputTokens": 8, "outputTokens": 2});
        assert_eq!(
            fallback(Some(reported.clone()), &protocol, None).await,
            Some(reported)
        );
    }
}
