//! Recently observed provider context limits, scoped to a model route and owner.
use crate::contracts::bounded_json::JsonGraph;
use regex::Regex;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{LazyLock, Mutex},
};

const LIFETIME_MS: i64 = 3_600_000;
const MAX_ENTRIES: usize = 512;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const WHITESPACE: &str = r"[\x{0009}-\x{000d}\x{0020}\x{00a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}]";

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Observation {
    pub window: u64,
    pub scale: f64,
    pub expires: i64,
}

/// The key includes the current credential without keeping its plaintext in the cache.
pub fn model_context_key(
    backend: Option<&str>,
    base_url: &str,
    model: &str,
    api_key: Option<&str>,
    owner: Option<&str>,
) -> String {
    let identity = json!([backend, base_url, model, api_key, owner]);
    let text = JsonGraph::from_value(&identity)
        .stringify()
        .expect("model route JSON");
    hex::encode(Sha256::digest(text.as_bytes()))
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ContextRejection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
}

pub fn context_rejection(status: u16, body: &str) -> Option<ContextRejection> {
    if !matches!(status, 400 | 413 | 422) {
        return None;
    }
    static CONTEXT_MESSAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i-u:context[ _-](?:length|window)|(?:prompt|input) (?:is )?too long|too many tokens|maximum number of tokens)"
    ).expect("context response pattern")
    });
    if !CONTEXT_MESSAGE.is_match(body) {
        return None;
    }
    static WINDOW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
        r"(?i-u:max(?:imum)? (?:model )?context[ _-](?:length|window)|context window (?:limit|size)){WHITESPACE}*(?i-u:is|of|[:=])?{WHITESPACE}*([0-9,]+)"
    )).expect("context window pattern")
    });
    static INPUT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
        r"(?i-u:contains|resulted in|has){WHITESPACE}+([0-9,]+){WHITESPACE}+(?i-u:(?:input|prompt) tokens)|([0-9,]+){WHITESPACE}+(?i-u:input tokens|in (?:the )?messages)"
    )).expect("context input pattern")
    });
    let positive_tokens = |count: &str| {
        count
            .replace(',', "")
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=MAX_SAFE_INTEGER).contains(n))
    };
    Some(ContextRejection {
        window: WINDOW
            .captures(body)
            .and_then(|captures| positive_tokens(&captures[1])),
        input: INPUT
            .captures(body)
            .and_then(|captures| captures.get(1).or_else(|| captures.get(2)))
            .and_then(|count| positive_tokens(count.as_str())),
    })
}

#[derive(Default)]
pub struct ModelContextLimits(Mutex<VecDeque<(String, Observation)>>);

impl ModelContextLimits {
    pub fn observed(&self, key: &str, now: i64) -> Option<Observation> {
        let mut entries = self.0.lock().unwrap();
        let index = entries.iter().position(|(id, _)| id == key)?;
        let entry = entries[index].1;
        if entry.expires > now {
            Some(entry)
        } else {
            entries.remove(index);
            None
        }
    }

    pub fn remember(
        &self,
        key: &str,
        now: i64,
        window: u64,
        input: Option<u64>,
        estimate: Option<u64>,
    ) {
        let mut entries = self.0.lock().unwrap();
        let previous = entries
            .iter()
            .position(|(id, _)| id == key)
            .and_then(|index| entries.remove(index))
            .map(|(_, entry)| entry)
            .filter(|entry| entry.expires > now);
        let scale = match (input, estimate) {
            (Some(actual), Some(estimated)) if actual > 0 && estimated > 0 => {
                actual as f64 / estimated as f64
            }
            _ => 1.0,
        };
        entries.push_back((
            key.to_owned(),
            Observation {
                window: previous.map_or(window, |entry| window.min(entry.window)),
                scale: scale.max(previous.map_or(1.0, |entry| entry.scale)),
                expires: now.saturating_add(LIFETIME_MS),
            },
        ));
        if entries.len() > MAX_ENTRIES {
            entries.pop_front();
        }
    }
}

pub(crate) static MODEL_CONTEXT_LIMITS: LazyLock<ModelContextLimits> =
    LazyLock::new(ModelContextLimits::default);

pub fn effective_context_window(configured: f64, observed: Option<u64>) -> f64 {
    if configured > 0.0 {
        observed.map_or(configured, |window| configured.min(window as f64))
    } else {
        observed.unwrap_or_default() as f64
    }
}
