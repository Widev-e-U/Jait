//! Read-only FTS history search. Execute on the bounded database worker.
use super::chat_traces::{limit, rows};
use super::thread_router::personal_recall;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionSearchOptions {
    pub query: String,
    /// Explicit opt-in for reviewing the user's own dated statements.
    /// Ordinary keyword search retains its existing ranking and sources.
    pub user_evidence: bool,
    pub limit: Option<f64>,
    pub user_id: Option<String>,
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub include_messages: Option<bool>,
    pub include_thread_activities: Option<bool>,
}
// Retain code units through JSON serialization, including a sliced surrogate.
pub use crate::contracts::bounded_json::Utf16Text;
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchResult {
    pub source: &'static str,
    pub id: String,
    pub session_id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_name: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_title: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Personal review carries just the matching excerpt in `snippet`.
    #[serde(skip_serializing_if = "empty_content")]
    pub content: Utf16Text,
    pub snippet: Utf16Text,
    pub created_at: String,
    pub score: f64,
}
fn empty_content(value: &Utf16Text) -> bool {
    value.0.is_empty()
}

pub fn build_fts_query(query: &str) -> Option<String> {
    static TERMS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new("[a-z0-9_]+").expect("static regex"));
    quoted_terms(query, &TERMS, &[])
}

// Personal questions can contain names, places and preferences in the
// user's language. A match for "to" alone is not evidence about the topic.
fn evidence_query(query: &str) -> Option<String> {
    static TERMS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[\p{L}\p{M}\p{N}_]+").expect("static evidence terms"));
    const STOP: &[&str] = &[
        "what", "how", "why", "where", "when", "am", "is", "are", "the", "my", "me", "you", "have",
        "do", "did", "to", "of", "in", "on", "and", "about", "should", "would", "was", "wer",
        "wie", "wo", "wann", "ich", "du", "bin", "habe", "mir", "mich", "mein", "meine", "meinen",
        "meinem", "der", "die", "das", "den", "dem", "zu", "und", "im", "auf", "has", "know",
        "remember", "tell", "told", "as", "dir", "über", "ueber", "weißt", "weisst", "erzählt",
        "erzaehlt", "gesagt", "als",
    ];
    quoted_terms(
        personal_recall::stated_topic(query).unwrap_or(query),
        &TERMS,
        STOP,
    )
}

fn quoted_terms(query: &str, terms_regex: &regex::Regex, stop: &[&str]) -> Option<String> {
    let lower = query.to_lowercase();
    let mut terms = vec![];
    for found in terms_regex
        .find_iter(&lower)
        .filter(|m| m.as_str().len() >= 2 && !stop.contains(&m.as_str()))
        .take(12)
    {
        if !terms.contains(&found.as_str()) {
            terms.push(found.as_str());
        }
    }
    (!terms.is_empty()).then(|| {
        terms
            .iter()
            .map(|v| format!("\"{v}\""))
            .collect::<Vec<_>>()
            .join(" OR ")
    })
}
fn whitespace(c: char) -> bool {
    crate::text::js_whitespace(c)
}
fn normalize(text: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in text.chars() {
        if whitespace(c) {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    out
}
fn content(text: &str) -> Utf16Text {
    let mut units: Vec<_> = normalize(text).encode_utf16().collect();
    if units.len() > 2000 {
        units.truncate(1997);
        units.extend([46, 46, 46]);
    }
    Utf16Text(units)
}
// SQLite limits snippets by word count, but a single word can contain
// thousands of characters. Keep the match even after a long identifier.
// The search index marks matches locally. Do not send those markers on.
fn evidence_excerpt(raw: &str) -> Utf16Text {
    const MATCH: char = '\u{1}';
    const LIMIT: usize = 320;
    let prefix = raw.split_once(MATCH).map_or("", |(before, _)| before);
    let start = prefix.char_indices().rev().nth(95).map_or(0, |(i, _)| i);
    let mut chars = raw[start..].chars().filter(|c| *c != MATCH);
    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('…');
    }
    excerpt.extend(chars.by_ref().take(LIMIT - 1 - usize::from(start > 0)));
    if chars.next().is_some() {
        excerpt.push('…');
    }
    Utf16Text::from(normalize(&excerpt))
}

fn snippet(text: Option<&str>, fallback: &str) -> Utf16Text {
    if let Some(text) = text {
        let text = normalize(text);
        if !text.is_empty() {
            return Utf16Text(text.encode_utf16().collect());
        }
    }
    let units: Vec<_> = fallback.encode_utf16().take(240).collect();
    // Trim ECMAScript whitespace without decoding an incomplete final pair.
    let is_space = |unit: &u16| char::from_u32(*unit as u32).is_some_and(whitespace);
    let start = units
        .iter()
        .position(|v| !is_space(v))
        .unwrap_or(units.len());
    let end = units
        .iter()
        .rposition(|v| !is_space(v))
        .map(|n| n + 1)
        .unwrap_or(start);
    Utf16Text(units[start..end].to_vec())
}
fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().expect("non-null text column")
}
enum ProjectMatches<'a> {
    Any,
    In(&'a str),
    Outside(&'a str),
}

pub struct SessionSearchService<'a> {
    db: &'a Connection,
}
impl<'a> SessionSearchService<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }
    pub fn search(
        &self,
        options: &SessionSearchOptions,
    ) -> rusqlite::Result<Vec<SessionSearchResult>> {
        self.search_prefer_project(options, None, None)
    }

    pub(crate) fn search_prefer_project(
        &self,
        options: &SessionSearchOptions,
        project_id: Option<&str>,
        bound_session: Option<&str>,
    ) -> rusqlite::Result<Vec<SessionSearchResult>> {
        let query = if options.user_evidence {
            if options.user_id.as_deref().is_none_or(str::is_empty)
                || options.thread_id.is_some()
                || options.include_messages == Some(false)
            {
                return Ok(vec![]);
            }
            personal_recall::detect(&options.query)
                .map(|question| question.evidence_terms())
                .or_else(|| evidence_query(&options.query))
        } else {
            build_fts_query(&options.query)
        };
        let Some(query) = query else {
            return Ok(vec![]);
        };
        let limit = if options.user_evidence {
            limit(options.limit, 5, 10)
        } else {
            limit(options.limit, 10, 50)
        };
        let Some(project_id) = project_id else {
            return self.search_group(
                options,
                &query,
                limit,
                ProjectMatches::Any,
                0,
                bound_session,
            );
        };
        let mut results = self.search_group(
            options,
            &query,
            limit,
            ProjectMatches::In(project_id),
            0,
            bound_session,
        )?;
        let remaining = limit - results.len() as u32;
        if remaining > 0 {
            results.extend(self.search_group(
                options,
                &query,
                remaining,
                ProjectMatches::Outside(project_id),
                results.len(),
                bound_session,
            )?);
        }
        Ok(results)
    }

    fn search_group(
        &self,
        options: &SessionSearchOptions,
        query: &str,
        limit: u32,
        project_matches: ProjectMatches<'_>,
        rank_offset: usize,
        bound_session: Option<&str>,
    ) -> rusqlite::Result<Vec<SessionSearchResult>> {
        let (project_id, in_project) = match project_matches {
            ProjectMatches::Any => (None, false),
            ProjectMatches::In(project) => (Some(project), true),
            ProjectMatches::Outside(project) => (Some(project), false),
        };
        let mut results = vec![];
        // Snippets come from the index. Require the current source and the same
        // text projection as the indexing triggers before applying either limit.
        if options.include_messages != Some(false) {
            let messages = rows(
                self.db,
                "SELECT m.id,m.session_id AS sessionId,m.role,m.created_at AS createdAt,
                        CASE WHEN ?8 THEN NULL ELSE s.name END AS sessionName,
                        CASE WHEN ?8 THEN NULL ELSE m.content END AS content,
                        CASE WHEN ?8 THEN snippet(messages_fts,0,char(1),'','...',24)
                             ELSE snippet(messages_fts,0,'[',']','...',24) END AS snippet
                   FROM messages_fts JOIN messages m ON m.id=messages_fts.message_id
                   JOIN sessions s ON s.id=m.session_id AND s.id NOT GLOB 'thread-run-*'
                  WHERE messages_fts MATCH ?1 AND (?2 IS NULL OR s.user_id=?2)
                    AND messages_fts.session_id=m.session_id AND messages_fts.role=m.role
                    AND messages_fts.created_at=m.created_at AND messages_fts.body=m.content
                    AND (?3 IS NULL OR m.session_id=?3)
                    AND (?5 IS NULL OR (s.project_id IS ?5)=?6)
                    AND (s.isolated_context=0 OR s.id=?7)
                    AND (?8=0 OR m.role='user')
                  ORDER BY CASE WHEN ?8 THEN m.created_at END DESC,
                           bm25(messages_fts),m.created_at DESC,m.id LIMIT ?4",
                params![
                    query,
                    options.user_id,
                    options.session_id,
                    limit,
                    project_id,
                    in_project,
                    bound_session,
                    options.user_evidence
                ],
            )?;
            for (index, row) in messages.into_iter().enumerate() {
                let (body, excerpt) = if options.user_evidence {
                    (
                        Utf16Text(Vec::new()),
                        evidence_excerpt(text(&row, "snippet")),
                    )
                } else {
                    let body = text(&row, "content");
                    (content(body), snippet(row["snippet"].as_str(), body))
                };
                results.push(SessionSearchResult {
                    source: "message",
                    id: text(&row, "id").into(),
                    session_id: row["sessionId"].clone(),
                    session_name: (!options.user_evidence).then(|| row["sessionName"].clone()),
                    thread_id: None,
                    thread_title: None,
                    role: Some(text(&row, "role").into()),
                    kind: None,
                    content: body,
                    snippet: excerpt,
                    created_at: text(&row, "createdAt").into(),
                    score: 1.0 / (61.0 + (rank_offset + index) as f64),
                });
            }
        }
        if !options.user_evidence && options.include_thread_activities != Some(false) {
            let activities = rows(
                self.db,
                "SELECT a.id,t.session_id AS sessionId,a.thread_id AS threadId,t.title AS threadTitle,
                        a.kind,a.summary,a.payload,snippet(agent_thread_activities_fts,0,'[',']','...',24) AS snippet,
                        a.created_at AS createdAt
                   FROM agent_thread_activities_fts
                   JOIN agent_thread_activities a ON a.id=agent_thread_activities_fts.activity_id
                   JOIN agent_threads t ON t.id=a.thread_id
                  WHERE agent_thread_activities_fts MATCH ?1 AND a.kind IN ('message','tool.result','tool.error','error')
                    AND (?2 IS NULL OR t.user_id=?2) AND (?3 IS NULL OR t.session_id=?3)
                    AND agent_thread_activities_fts.thread_id=a.thread_id
                    AND agent_thread_activities_fts.kind=a.kind
                    AND agent_thread_activities_fts.created_at=a.created_at
                    AND agent_thread_activities_fts.body=(a.summary ||
                         CASE WHEN a.payload IS NOT NULL AND a.payload != '' THEN ' ' || a.payload ELSE '' END)
                    AND (?4 IS NULL OR a.thread_id=?4)
                    AND (?6 IS NULL OR EXISTS(
                        SELECT 1 FROM sessions s
                         WHERE s.id=t.session_id AND s.user_id=?2 AND s.project_id=?6
                    )=?7)
                    AND (t.session_id=?8 OR NOT EXISTS(
                        SELECT 1 FROM sessions s WHERE s.id=t.session_id AND s.isolated_context=1
                    ))
                  ORDER BY bm25(agent_thread_activities_fts),a.created_at DESC,a.id LIMIT ?5",
                params![
                    query,
                    options.user_id,
                    options.session_id,
                    options.thread_id,
                    limit,
                    project_id,
                    in_project,
                    bound_session,
                ],
            )?;
            for (index, row) in activities.into_iter().enumerate() {
                let summary = text(&row, "summary");
                let payload = row["payload"].as_str().filter(|v| !v.is_empty());
                let merged = payload
                    .map(|p| format!("{summary}\n{p}"))
                    .unwrap_or_else(|| summary.into());
                results.push(SessionSearchResult {
                    source: "thread_activity",
                    id: text(&row, "id").into(),
                    session_id: row["sessionId"].clone(),
                    session_name: None,
                    thread_id: Some(text(&row, "threadId").into()),
                    thread_title: Some(row["threadTitle"].clone()),
                    role: None,
                    kind: Some(text(&row, "kind").into()),
                    content: content(&merged),
                    snippet: snippet(row["snippet"].as_str(), &merged),
                    created_at: text(&row, "createdAt").into(),
                    score: 1.0 / (61.0 + (rank_offset + index) as f64),
                });
            }
        }
        // ISO database timestamps compare in the same order as localeCompare.
        // Stable sorting preserves message-before-activity ties from flatMap.
        results.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| b.created_at.cmp(&a.created_at))
        });
        results.truncate(limit as usize);
        Ok(results)
    }
}
