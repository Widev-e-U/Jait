//! Optional Artificial Analysis data. Requests contain only an API key and a
//! page number. Publish a snapshot only after the final, same-version page.
use crate::text::js_trim;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Score {
    pub intelligence: f64,
    pub cost: Option<f64>,
}

#[derive(Default)]
pub(super) struct Index(HashMap<String, Option<Score>>);

fn alias(value: &str) -> String {
    static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s._\-\u{feff}]+").unwrap());
    SEPARATOR
        .replace_all(&value.to_lowercase(), "-")
        .into_owned()
}

impl Index {
    pub(super) fn find(&self, id: &str, name: &str) -> Option<Score> {
        static DATE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"-[0-9]{4}-[0-9]{2}-[0-9]{2}$").unwrap());
        let leaf = id.rsplit('/').next().unwrap_or(id);
        let lookup = |key: &str| self.0.get(&alias(key)).copied().flatten();
        lookup(leaf)
            .or_else(|| lookup(name))
            .or_else(|| lookup(&DATE.replace(leaf, "")))
    }
}

#[derive(Deserialize)]
struct Page {
    pagination: Pagination,
    intelligence_index_version: f64,
    data: Vec<Row>,
}
#[derive(Deserialize)]
struct Pagination {
    has_more: bool,
}
#[derive(Deserialize)]
struct Row {
    name: String,
    slug: String,
    #[serde(default)]
    evaluations: Value,
    #[serde(default)]
    artificial_analysis_intelligence_index_cost: Value,
}

#[derive(Default)]
struct Download {
    version: Option<f64>,
    index: Index,
}
impl Download {
    fn append(&mut self, bytes: &[u8]) -> Option<bool> {
        let page: Page = serde_json::from_slice(bytes).ok()?;
        if *self.version.get_or_insert(page.intelligence_index_version)
            != page.intelligence_index_version
        {
            return None;
        }
        for row in page.data {
            let Some(intelligence) = row.evaluations["artificial_analysis_intelligence_index"]
                .as_f64()
                .filter(|v| v.is_finite())
            else {
                continue;
            };
            let cost =
                row.artificial_analysis_intelligence_index_cost["cost_per_task"]["total_cost"]
                    .as_f64()
                    .filter(|n| n.is_finite() && *n >= 0.);
            let mut keys = [alias(&row.slug), alias(&row.name)];
            if keys[0] == keys[1] {
                keys[1].clear();
            }
            for key in keys.into_iter().filter(|s| !s.is_empty()) {
                if key.len() > 512 || self.index.0.len() >= 32_768 {
                    return None;
                }
                self.index
                    .0
                    .entry(key)
                    .and_modify(|score| *score = None)
                    .or_insert(Some(Score { intelligence, cost }));
            }
        }
        Some(page.pagination.has_more)
    }
}

async fn download(key: &str) -> Option<Index> {
    use reqwest::{Client, header::HeaderValue, redirect::Policy};
    let client = Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let mut credential = HeaderValue::from_str(key).ok()?;
    credential.set_sensitive(true);
    let mut download = Download::default();
    let mut remaining = 8_usize * 1024 * 1024;
    for page in 1..=50 {
        let mut response = client
            .get(format!(
                "https://artificialanalysis.ai/api/v2/language/models/free?page={page}"
            ))
            .header("x-api-key", credential.clone())
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            remaining = remaining.checked_sub(chunk.len())?;
            if bytes.len().saturating_add(chunk.len()) > 2 * 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        if !download.append(&bytes)? {
            return (!download.index.0.is_empty()).then_some(download.index);
        }
    }
    None
}

#[derive(Default)]
struct Snapshot {
    index: Arc<Index>,
    updated: Option<Instant>,
    retry: Option<Instant>,
}
type Entry = ([u8; 32], Arc<AsyncMutex<Snapshot>>);
#[derive(Default)]
struct Cache(Mutex<VecDeque<Entry>>);
const DAY: Duration = Duration::from_secs(86400);

impl Cache {
    fn slot(&self, key: &str) -> Option<Arc<AsyncMutex<Snapshot>>> {
        let hash: [u8; 32] = Sha256::digest(key).into();
        let mut slots = self.0.lock().ok()?;
        if let Some((_, entry)) = slots.iter().find(|(k, _)| *k == hash) {
            return Some(entry.clone());
        }
        if slots.len() >= 64 {
            let idle = slots.iter().position(|(_, v)| Arc::strong_count(v) == 1)?;
            slots.remove(idle);
        }
        let entry = Arc::new(AsyncMutex::new(Snapshot::default()));
        slots.push_back((hash, entry.clone()));
        Some(entry)
    }
    async fn get(
        &self,
        key: &str,
        now: Instant,
        load: impl Future<Output = Option<Index>>,
    ) -> Arc<Index> {
        if key.is_empty() {
            return Arc::default();
        }
        let Some(entry) = self.slot(key) else {
            return Arc::default();
        };
        // The per-key lock also coalesces concurrent requests. Cancelling a
        // refresh drops the lock and leaves the previous complete index intact.
        let mut state = entry.lock().await;
        if state.retry.is_none_or(|retry| now >= retry) {
            if let Some(index) = load.await {
                state.index = Arc::new(index);
                state.updated = Some(now);
                state.retry = Some(now + DAY);
            } else {
                state.retry = Some(now + Duration::from_secs(300));
            }
        }
        if state
            .updated
            .is_some_and(|at| now.saturating_duration_since(at) < DAY * 7)
        {
            state.index.clone()
        } else {
            Arc::default()
        }
    }
}
pub(super) async fn benchmarks(key: Option<&String>) -> Arc<Index> {
    static CACHE: LazyLock<Cache> = LazyLock::new(Cache::default);
    let key = key.map(|s| js_trim(s)).unwrap_or_default();
    CACHE
        .get(key, Instant::now(), async {
            tokio::time::timeout(Duration::from_secs(8), download(key))
                .await
                .ok()
                .flatten()
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    const PAGE:&[u8]=br#"{"pagination":{"has_more":true},"intelligence_index_version":4,"data":[
        {"slug":"abc-20b","name":"ABC 20B","evaluations":{"artificial_analysis_intelligence_index":42},"artificial_analysis_intelligence_index_cost":{"cost_per_task":{"total_cost":1.25}}},
        {"slug":"abc-7b","name":"Small","evaluations":{"artificial_analysis_intelligence_index":15}},
        {"slug":"duplicate","name":"Small","evaluations":{"artificial_analysis_intelligence_index":21}}
    ]}"#;

    #[test]
    fn exact_aliases_do_not_confuse_siblings_or_mix_versions() {
        let mut download = Download::default();
        assert_eq!(download.append(PAGE), Some(true));
        let index = &download.index;
        assert_eq!(
            index.find("vendor/abc_20b-2026-03-14", "Other"),
            Some(Score {
                intelligence: 42.,
                cost: Some(1.25)
            })
        );
        assert_eq!(index.find("unknown", "ABC.7b").unwrap().cost, None);
        assert!(index.find("abc-7b-reasoning", "Small").is_none());
        assert_eq!(
            download.append(
                br#"{"pagination":{"has_more":false},"intelligence_index_version":5,"data":[]}"#
            ),
            None
        );
        assert_eq!(download.append(br#"{"data":[]}"#), None);
    }
    #[tokio::test]
    async fn refreshes_are_coalesced_scoped_and_expire_even_after_failures() {
        let cache = Cache::default();
        let now = Instant::now();
        let first = cache.get("key", now, async {
            tokio::task::yield_now().await;
            let mut download = Download::default();
            download.append(PAGE)?;
            Some(download.index)
        });
        let second = cache.get("key", now, async { panic!("duplicate refresh") });
        let (one, two) = tokio::join!(biased;first,second);
        assert!(Arc::ptr_eq(&one, &two));
        assert!(cache.get("other", now, async { None }).await.0.is_empty());
        assert!(
            cache
                .get("", now, async { panic!("missing key") })
                .await
                .0
                .is_empty()
        );
        assert!(Arc::ptr_eq(
            &one,
            &cache.get("key", now + DAY, async { None }).await
        ));
        assert!(Arc::ptr_eq(
            &one,
            &cache
                .get("key", now + DAY + Duration::from_secs(60), async {
                    panic!("in backoff")
                })
                .await
        ));
        assert!(
            cache
                .get("key", now + DAY * 7, async { None })
                .await
                .0
                .is_empty()
        );
    }
}
