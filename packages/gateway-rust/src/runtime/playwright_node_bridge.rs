//! Native counterparts of the Node Playwright bridge helpers in
//! `surfaces/playwright-node-bridge.cjs`.

use serde_json::{Value, json};

use crate::text::{js_trim, js_whitespace};

use super::browser_cursor::{
    CONSOLE_FLOOD_COOLDOWN_MS, CONSOLE_FLOOD_THRESHOLD, CONSOLE_FLOOD_WINDOW_MS,
    MAX_BROWSER_RUNTIME_EVENTS, NETWORK_BODY_LIMIT,
};

pub(crate) const BRIDGE_OPERATIONS: &[&str] = &[
    "navigate",
    "devToolsTarget",
    "history",
    "reload",
    "reviewClick",
    "click",
    "typeText",
    "scroll",
    "select",
    "waitFor",
    "screenshot",
    "snapshot",
    "getMetrics",
    "diagnose",
    "evaluate",
    "networkLog",
    "cdp",
    "close",
];

pub(crate) fn supports_operation(operation: &str) -> bool {
    BRIDGE_OPERATIONS.contains(&operation)
}

/// Mirror `Number.parseInt(raw, 10)` positivity: leading whitespace and an
/// optional sign, then the longest ASCII digit prefix wins (`"45abc"` → 45,
/// `"4.9"` → 4); no digits, zero, or a negative sign fall back. Digit
/// overflow saturates instead of falling back (TS would yield a huge float).
pub(crate) fn parse_positive_integer_env(raw: Option<&str>, fallback: u64) -> u64 {
    let Some(raw) = raw else { return fallback };
    let trimmed = raw.trim_start_matches(js_whitespace);
    let (negative, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let mut value: u64 = 0;
    let mut seen_digit = false;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        seen_digit = true;
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
    }
    if negative || !seen_digit || value == 0 {
        fallback
    } else {
        value
    }
}

pub(crate) fn parse_csv_env(raw: Option<&str>, fallback: &[&str]) -> Vec<String> {
    let values: Vec<String> = raw
        .unwrap_or("")
        .split(',')
        .map(js_trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if values.is_empty() {
        fallback.iter().map(|value| (*value).to_string()).collect()
    } else {
        values
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LaunchStrategy {
    pub label: String,
    pub channel: Option<String>,
    pub headless: bool,
    pub timeout_ms: u64,
}

pub(crate) fn build_launch_strategies(
    preferred_channel: Option<&str>,
    fallback_channels: Option<&str>,
    headless: bool,
    timeout_ms: u64,
) -> Vec<LaunchStrategy> {
    let mut strategies = Vec::new();
    let preferred = preferred_channel
        .map(js_trim)
        .filter(|value| !value.is_empty());
    let push = |strategies: &mut Vec<LaunchStrategy>, label: String, channel: Option<String>| {
        if strategies
            .iter()
            .any(|existing| existing.channel == channel)
        {
            return;
        }
        strategies.push(LaunchStrategy {
            label,
            channel,
            headless,
            timeout_ms,
        });
    };
    if let Some(channel) = preferred {
        push(
            &mut strategies,
            format!("channel={channel}"),
            Some(channel.to_string()),
        );
    }
    push(&mut strategies, "default".to_string(), None);
    for channel in parse_csv_env(fallback_channels, &["chromium", "chrome", "msedge"]) {
        if Some(channel.as_str()) == preferred {
            continue;
        }
        push(
            &mut strategies,
            format!("fallback channel={channel}"),
            Some(channel),
        );
    }
    strategies
}

const SEARCH_START_PAGES: &[&str] = &[
    "https://start.duckduckgo.com/",
    "https://www.bing.com/chrome/newtab",
    "https://search.brave.com/chrome_newtab",
    "https://www.ecosia.org/newtab/",
    "https://www.privacywall.org/newtab/",
    "https://www.qwant.com/newtab?client=cs-chrome-newtab",
    "chrome://new-tab-page-third-party/",
];

pub(crate) fn is_reusable_bootstrap_page_url(url: &str) -> bool {
    let normalized = js_trim(url).to_lowercase();
    matches!(
        normalized.as_str(),
        "about:blank" | "chrome://newtab/" | "chrome://new-tab-page/" | "edge://newtab/"
    ) || SEARCH_START_PAGES.contains(&normalized.as_str())
}

/// `selectInitialPage` from the TS bridge: first non-closed tab (context
/// order) whose URL is a reusable bootstrap/start page; `None` means the
/// caller opens a fresh page. An unreadable URL (`None`) never matches,
/// and an ordinary page is never adopted through this path.
pub(crate) fn select_initial_page(tabs: &[(String, Option<String>, bool)]) -> Option<String> {
    tabs.iter()
        .filter(|(_, _, closed)| !closed)
        .find(|(_, url, _)| url.as_deref().is_some_and(is_reusable_bootstrap_page_url))
        .map(|(id, _, _)| id.clone())
}

/// `selectVisiblePage` from the TS bridge: order candidates
/// `[fallback, ...others]` minus closed tabs; a single candidate needs no
/// probe. With several, prefer the first visible+focused (fallback first,
/// so ties keep the most recently adopted page), else the first visible,
/// else the fallback. `state` is the page's `(visible, focused)` probe,
/// `None` when the tab could not be inspected.
pub(crate) fn select_visible_page(
    fallback: &str,
    tabs: &[(String, Option<(bool, bool)>, bool)],
) -> String {
    let candidates: Vec<&(String, Option<(bool, bool)>, bool)> = tabs
        .iter()
        .filter(|(id, _, _)| id == fallback)
        .chain(tabs.iter().filter(|(id, _, _)| id != fallback))
        .filter(|(_, _, closed)| !closed)
        .collect();
    if candidates.len() <= 1 {
        return candidates
            .first()
            .map(|(id, _, _)| id.clone())
            .unwrap_or_else(|| fallback.to_string());
    }
    if let Some(index) = candidates
        .iter()
        .position(|(_, state, _)| matches!(state, Some((true, true))))
    {
        return candidates[index].0.clone();
    }
    if let Some(index) = candidates
        .iter()
        .position(|(_, state, _)| matches!(state, Some((true, _))))
    {
        return candidates[index].0.clone();
    }
    fallback.to_string()
}

/// Choose among the opening browser context's current tabs after a close.
/// Recent tab IDs are ordered by use, oldest first. Tabs are in context order.
pub(crate) fn select_page_after_close(
    closed_id: &str,
    recent: &[String],
    tabs: &[(String, Option<String>, bool)],
) -> Option<String> {
    let mut usable = tabs
        .iter()
        .filter(|(id, _, closed)| id != closed_id && !closed);
    for id in recent.iter().rev() {
        if usable.clone().any(|(open_id, _, _)| open_id == id) {
            return Some(id.clone());
        }
    }
    usable
        .clone()
        .find(|(_, url, _)| !url.as_deref().is_some_and(is_reusable_bootstrap_page_url))
        .or_else(|| usable.next())
        .map(|(id, _, _)| id.clone())
}

/// `rememberPage`: most-recently-used order for [`select_page_after_close`]
/// consumers — re-remembering moves the id to the end (no-op when already
/// last), and the list is capped at 20 entries, evicting the oldest.
pub(crate) fn remember_page(recent: &mut Vec<String>, page_id: &str) {
    if recent.last().is_some_and(|last| last == page_id) {
        return;
    }
    recent.retain(|id| id != page_id);
    recent.push(page_id.to_owned());
    if recent.len() > 20 {
        recent.remove(0);
    }
}

/// `navigateHistory` hop budget and redirect-bounce window from
/// `browser-cursor.cjs` (8 hops; a further navigation within 400 ms of
/// landing counts as a bounce hop).
pub(crate) const HISTORY_MAX_HOPS: usize = 8;
pub(crate) const HISTORY_BOUNCE_WINDOW_MS: u64 = 400;

/// One `navigateHistory` target selection (`browser-cursor.cjs:52-55`):
/// step from the current entry, skipping entries already rejected this
/// traversal (`skip_ids`) and entries showing the current URL; a missing
/// entry or a lone `about:blank` start entry yields no navigation. The
/// live hop loop (CDP navigation, same-view and bounce detection) stays
/// with the staged browser driver; this is its pure selection core.
pub(crate) fn history_target_index(
    entries: &[(i64, String)],
    current_index: usize,
    step: i64,
    skip_ids: &[i64],
) -> Option<usize> {
    // TS derives step solely from direction (-1 for back, +1 otherwise);
    // a zero step would never advance the scan, so refuse it outright.
    if step == 0 {
        return None;
    }
    let current_url = entries.get(current_index)?.1.as_str();
    let mut target = current_index as i64 + step;
    while let Some((id, url)) = usize::try_from(target)
        .ok()
        .and_then(|index| entries.get(index))
    {
        if !skip_ids.contains(id) && url != current_url {
            break;
        }
        target += step;
    }
    let index = usize::try_from(target).ok()?;
    let (_, url) = entries.get(index)?;
    if url == "about:blank" {
        return None;
    }
    Some(index)
}

/// TS `clampBody`: lengths and the slice are UTF-16 code units
/// (`value.length`, `value.slice(0, limit)`), and the elided count is in
/// units. A character straddling the bound is dropped whole rather than
/// split into a lone surrogate.
pub(crate) fn clamp_body(text: &str, limit: usize) -> String {
    let count = text.encode_utf16().count();
    if count <= limit {
        return text.to_string();
    }
    let mut head = String::new();
    let mut units = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if units + width > limit {
            break;
        }
        units += width;
        head.push(ch);
    }
    format!("{head}…[truncated {} chars]", count - limit)
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeEvent {
    pub id: u64,
    pub value: Value,
}

#[derive(Debug, Default)]
pub(crate) struct RuntimeEventBuffer {
    pub events: Vec<RuntimeEvent>,
    pub next_id: u64,
}

impl RuntimeEventBuffer {
    /// Append an event and keep the same bounded window as the Node bridge.
    pub(crate) fn push(&mut self, payload: Value) -> RuntimeEvent {
        self.next_id += 1;
        let event = RuntimeEvent {
            id: self.next_id,
            value: payload,
        };
        self.events.push(event.clone());
        if self.events.len() > MAX_BROWSER_RUNTIME_EVENTS {
            let excess = self.events.len() - MAX_BROWSER_RUNTIME_EVENTS;
            self.events.drain(0..excess);
        }
        event
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ConsoleFloodGuard {
    window_ms: u64,
    threshold: usize,
    cooldown_ms: u64,
    recent: Vec<u64>,
    resumes_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ConsoleDecision {
    Allow,
    Notice(Value),
    Drop(Option<Value>),
}

impl ConsoleFloodGuard {
    pub(crate) fn from_env(env: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            window_ms: parse_positive_integer_env(
                env("BROWSER_CONSOLE_FLOOD_WINDOW_MS").as_deref(),
                CONSOLE_FLOOD_WINDOW_MS,
            ),
            threshold: parse_positive_integer_env(
                env("BROWSER_CONSOLE_FLOOD_THRESHOLD").as_deref(),
                CONSOLE_FLOOD_THRESHOLD as u64,
            ) as usize,
            cooldown_ms: parse_positive_integer_env(
                env("BROWSER_CONSOLE_FLOOD_COOLDOWN_MS").as_deref(),
                CONSOLE_FLOOD_COOLDOWN_MS,
            ),
            recent: Vec::new(),
            resumes_at: None,
        }
    }

    /// Peek without mutating, mirroring the TS guard's exposed `isPaused`
    /// (`resumesAt !== null && at < resumesAt`): checking after the
    /// cooldown expires must not consume the resume notice `record`
    /// emits on the next message.
    pub(crate) fn is_paused(&self, at: u64) -> bool {
        self.resumes_at.is_some_and(|resumes| at < resumes)
    }

    /// Clearing check used by `record` (TS internal `isPaused`): expires
    /// a finished pause, then reports whether one is still in effect.
    fn still_paused(&mut self, at: u64) -> bool {
        match self.resumes_at {
            Some(resumes) if at >= resumes => {
                self.resumes_at = None;
                false
            }
            Some(_) => true,
            None => false,
        }
    }

    pub(crate) fn record(&mut self, at: u64) -> ConsoleDecision {
        let was_paused = self.resumes_at.is_some();
        if self.still_paused(at) {
            return ConsoleDecision::Drop(None);
        }
        if was_paused {
            return ConsoleDecision::Notice(json!({
                "type": "console",
                "level": "info",
                "text": "Console capture resumed after flood pause.",
            }));
        }
        self.recent
            .retain(|seen| at.saturating_sub(*seen) <= self.window_ms);
        self.recent.push(at);
        if self.recent.len() >= self.threshold {
            self.recent.clear();
            // Saturate: TS floats never overflow here (an absurd env
            // cooldown just pauses effectively forever); wrapping would
            // resume immediately and debug builds would panic.
            self.resumes_at = Some(at.saturating_add(self.cooldown_ms));
            return ConsoleDecision::Drop(Some(json!({
                "type": "console",
                "level": "warn",
                "text": format!(
                    "Console capture paused for {}s — the page emitted {} console messages in the last {}s (flood detected). New console messages are skipped until the cooldown expires.",
                    // TS uses Math.round(ms / 1000); positive values round
                    // half-up, i.e. (ms + 500) / 1000.
                    self.cooldown_ms.saturating_add(500) / 1000,
                    self.threshold,
                    self.window_ms.saturating_add(500) / 1000,
                ),
            })));
        }
        ConsoleDecision::Allow
    }
}

#[derive(Debug, Clone)]
pub(crate) struct NetworkEntry {
    pub seq: u64,
    pub request_id: String,
    pub url: Option<String>,
    pub method: Option<String>,
    pub resource_type: Option<String>,
    pub request_body: Option<String>,
    pub status: Option<u16>,
    pub finished: bool,
    pub failed: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct NetworkRecorder {
    entries: Vec<NetworkEntry>,
    limit: usize,
    next_seq: u64,
}

impl NetworkRecorder {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            entries: Vec::new(),
            limit: limit.max(1),
            next_seq: 0,
        }
    }

    pub(crate) fn request(
        &mut self,
        request_id: &str,
        url: Option<&str>,
        method: Option<&str>,
        body: Option<&str>,
    ) {
        if request_id.is_empty() {
            return;
        }
        // TS seq is a monotonic counter incremented per request and never
        // reused after trimming; deriving it from the buffer length would
        // repeat the same value forever once the buffer is full.
        self.next_seq += 1;
        let seq = self.next_seq;
        self.entries.push(NetworkEntry {
            seq,
            request_id: request_id.to_string(),
            url: url.map(ToOwned::to_owned),
            method: method.map(ToOwned::to_owned),
            resource_type: None,
            request_body: body.map(|text| clamp_body(text, NETWORK_BODY_LIMIT)),
            status: None,
            finished: false,
            failed: None,
        });
        if self.entries.len() > self.limit {
            let excess = self.entries.len() - self.limit;
            self.entries.drain(0..excess);
        }
    }

    pub(crate) fn entries(&self) -> &[NetworkEntry] {
        &self.entries
    }

    /// TS `response()` only patches response metadata; load completion is
    /// signalled separately by `finished()`/`fail()` (CDP
    /// `loadingFinished`), so `finished` must stay false here.
    pub(crate) fn response(&mut self, request_id: &str, status: u16) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| entry.request_id == request_id)
        {
            entry.status = Some(status);
        }
    }

    pub(crate) fn finish(&mut self, request_id: &str) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| entry.request_id == request_id)
        {
            entry.finished = true;
        }
    }

    pub(crate) fn fail(&mut self, request_id: &str, error: &str) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| entry.request_id == request_id)
        {
            entry.finished = true;
            entry.failed = Some(error.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_integer_env_mirrors_parse_int_prefix() {
        assert_eq!(parse_positive_integer_env(None, 7), 7);
        assert_eq!(parse_positive_integer_env(Some(""), 7), 7);
        assert_eq!(parse_positive_integer_env(Some("0"), 7), 7);
        assert_eq!(parse_positive_integer_env(Some("-3"), 7), 7);
        assert_eq!(parse_positive_integer_env(Some("abc"), 7), 7);
        assert_eq!(parse_positive_integer_env(Some(" 42 "), 7), 42);
        assert_eq!(parse_positive_integer_env(Some("45abc"), 7), 45);
        assert_eq!(parse_positive_integer_env(Some("4.9"), 7), 4);
        assert_eq!(parse_positive_integer_env(Some("  +12s"), 7), 12);
        assert_eq!(parse_positive_integer_env(Some("\u{feff}+12s"), 7), 12);
        assert_eq!(parse_positive_integer_env(Some("\u{85}12"), 7), 7);
        assert_eq!(
            parse_positive_integer_env(Some("99999999999999999999999"), 7),
            u64::MAX
        );
    }

    #[test]
    fn bridge_advertises_all_node_operations() {
        assert_eq!(BRIDGE_OPERATIONS.len(), 18);
        assert!(supports_operation("reviewClick"));
        assert!(supports_operation("networkLog"));
        assert!(!supports_operation("unknown"));
    }

    #[test]
    fn launch_strategies_match_node_deduplication_order() {
        let strategies = build_launch_strategies(Some("chrome"), None, true, 45_000);
        assert_eq!(strategies[0].label, "channel=chrome");
        assert_eq!(strategies[1].label, "default");
        assert_eq!(
            strategies
                .iter()
                .filter(|item| item.channel.as_deref() == Some("chrome"))
                .count(),
            1
        );
        assert_eq!(strategies.len(), 4);
        assert!(strategies.iter().skip(2).all(|item| item.headless));

        let strategies = build_launch_strategies(
            Some("\u{feff}chrome"),
            Some("chrome, \u{feff}msedge, \u{feff}"),
            false,
            1_200,
        );
        assert_eq!(
            strategies
                .iter()
                .map(|item| item.channel.as_deref())
                .collect::<Vec<_>>(),
            vec![Some("chrome"), None, Some("msedge")]
        );
    }

    #[test]
    fn bootstrap_page_detection_matches_node_rules() {
        assert!(is_reusable_bootstrap_page_url("about:blank"));
        assert!(is_reusable_bootstrap_page_url("\u{feff}about:blank"));
        assert!(!is_reusable_bootstrap_page_url("\u{85}about:blank"));
        assert!(is_reusable_bootstrap_page_url(
            " https://START.DuckDuckGo.com/ "
        ));
        assert!(is_reusable_bootstrap_page_url("chrome://newtab/"));
        assert!(!is_reusable_bootstrap_page_url("https://example.test/"));
    }

    #[test]
    fn page_after_close_uses_most_recent_open_tab() {
        let tabs = vec![
            ("old".to_string(), None, false),
            ("closed".to_string(), None, true),
            ("recent".to_string(), None, false),
        ];
        let recent = vec!["old".to_owned(), "closed".to_owned(), "recent".to_owned()];
        assert_eq!(
            select_page_after_close("new", &recent, &tabs).as_deref(),
            Some("recent")
        );
        assert_eq!(
            select_page_after_close("recent", &recent, &tabs).as_deref(),
            Some("old")
        );
    }

    #[test]
    fn popup_close_prefers_recent_open_tab_then_first_content_tab() {
        let tabs = vec![
            ("start".into(), Some("edge://newtab/".into()), false),
            ("opener".into(), Some("https://example.test/".into()), false),
            ("other".into(), Some("https://other.test/".into()), false),
            ("popup".into(), None, false),
            ("closed".into(), None, true),
        ];
        let recent = vec![
            "opener".into(),
            "popup".into(),
            "closed".into(),
            "gone".into(),
        ];
        assert_eq!(
            select_page_after_close("popup", &recent, &tabs).as_deref(),
            Some("opener")
        );
        assert_eq!(
            select_page_after_close("popup", &[], &tabs).as_deref(),
            Some("opener")
        );
        assert_eq!(
            select_page_after_close("popup", &[], &tabs[..1]).as_deref(),
            Some("start")
        );
        assert_eq!(select_page_after_close("popup", &recent, &tabs[3..]), None);
        assert_eq!(
            select_page_after_close("popup", &["start".into()], &tabs).as_deref(),
            Some("start")
        );
    }

    #[test]
    fn select_initial_page_reuses_first_bootstrap_tab_else_none() {
        // TS `selectInitialPage` (playwright-node-bridge.cjs:236-248):
        // first non-closed reusable-bootstrap tab in context order; an
        // ordinary page is never adopted, unreadable URLs never match.
        let tabs: Vec<(String, Option<String>, bool)> = vec![
            (
                "ordinary".into(),
                Some("https://example.test/".into()),
                false,
            ),
            ("start".into(), Some("about:blank".into()), false),
            (
                "search".into(),
                Some("https://start.duckduckgo.com/".into()),
                false,
            ),
        ];
        assert_eq!(select_initial_page(&tabs).as_deref(), Some("start"));
        // No reusable tab -> caller opens a fresh page.
        assert_eq!(select_initial_page(&tabs[..1]), None);
        // Closed reusable tabs are skipped.
        assert_eq!(
            select_initial_page(&[
                ("start".into(), Some("about:blank".into()), true),
                (
                    "search".into(),
                    Some("https://start.duckduckgo.com/".into()),
                    false
                ),
            ])
            .as_deref(),
            Some("search")
        );
        // Unreadable URL (page.url() throws in TS) never matches.
        assert_eq!(select_initial_page(&[("broken".into(), None, false)]), None);
        assert_eq!(select_initial_page(&[]), None);
    }

    #[test]
    fn select_visible_page_prefers_focused_then_visible_then_fallback() {
        // TS `selectVisiblePage` (playwright-node-bridge.cjs:304-317).
        let tabs: Vec<(String, Option<(bool, bool)>, bool)> = vec![
            ("a".into(), Some((true, false)), false),
            ("b".into(), Some((true, true)), false),
            ("c".into(), None, false),
        ];
        // Fallback-ordered candidates: b (fallback) first, then a, c.
        assert_eq!(select_visible_page("b", &tabs), "b");
        // No focused tab: first visible in candidate order (fallback first).
        let tabs: Vec<(String, Option<(bool, bool)>, bool)> = vec![
            ("a".into(), Some((true, false)), false),
            ("b".into(), Some((false, false)), false),
        ];
        assert_eq!(select_visible_page("b", &tabs), "a");
        // Nothing visible/readable: fallback wins.
        let tabs: Vec<(String, Option<(bool, bool)>, bool)> = vec![
            ("a".into(), Some((false, true)), false),
            ("b".into(), None, false),
        ];
        assert_eq!(select_visible_page("b", &tabs), "b");
        // Single candidate needs no probe; closed tabs never candidate.
        assert_eq!(select_visible_page("b", &tabs[..1]), "a");
        // Empty candidate set returns the (closed) fallback itself.
        assert_eq!(select_visible_page("b", &[]), "b");
    }

    #[test]
    fn remember_page_moves_to_end_dedupes_and_caps_at_twenty() {
        // TS `rememberPage` (`browser.ts:995-1001`): identity dedupe with
        // move-to-end, already-last is a no-op, cap 20 evicting oldest.
        let mut recent: Vec<String> = Vec::new();
        for id in ["a", "b", "c"] {
            remember_page(&mut recent, id);
        }
        remember_page(&mut recent, "a");
        assert_eq!(recent, ["b", "c", "a"]);
        remember_page(&mut recent, "a");
        assert_eq!(recent, ["b", "c", "a"]);

        let mut recent: Vec<String> = Vec::new();
        for i in 0..25 {
            remember_page(&mut recent, &format!("p{i}"));
        }
        assert_eq!(recent.len(), 20);
        assert_eq!(recent.first().map(String::as_str), Some("p5"));
        assert_eq!(recent.last().map(String::as_str), Some("p24"));
    }

    #[test]
    fn history_target_skips_current_url_skipped_and_blank_entries_like_ts() {
        let entries: Vec<(i64, String)> = [
            (1, "about:blank"),
            (2, "https://a.test/"),
            (3, "https://b.test/"),
            (4, "https://b.test/"),
            (5, "https://c.test/"),
        ]
        .iter()
        .map(|(id, url)| (*id, url.to_string()))
        .collect();
        // Back from index 3 (b): index 2 shows the same URL, so it is skipped.
        assert_eq!(history_target_index(&entries, 3, -1, &[]), Some(1));
        // Explicitly skipping id 3 lands on the same entry.
        assert_eq!(history_target_index(&entries, 3, -1, &[3]), Some(1));
        // Same-URL entries are skipped: forward from 2 lands past 3 (same URL as current? current is b at 2; entry 3 also b) on 4.
        assert_eq!(history_target_index(&entries, 2, 1, &[]), Some(4));
        // A lone about:blank entry is never a navigation target.
        assert_eq!(history_target_index(&entries, 1, -1, &[]), None);
        // Exhaustion in both directions yields no navigation.
        assert_eq!(history_target_index(&entries, 0, -1, &[]), None);
        assert_eq!(history_target_index(&entries, 4, 1, &[]), None);
        // A zero step never advances the scan in TS's derivation (step is
        // always ±1 from direction); refuse it instead of looping.
        assert_eq!(history_target_index(&entries, 2, 0, &[]), None);
        assert_eq!(HISTORY_MAX_HOPS, 8);
        assert_eq!(HISTORY_BOUNCE_WINDOW_MS, 400);
    }

    #[test]
    fn runtime_events_are_bounded() {
        let mut buffer = RuntimeEventBuffer::default();
        for index in 0..(MAX_BROWSER_RUNTIME_EVENTS + 5) {
            buffer.push(json!({"n": index}));
        }
        assert_eq!(buffer.events.len(), MAX_BROWSER_RUNTIME_EVENTS);
        assert_eq!(buffer.events[0].value["n"], json!(5));
        assert_eq!(
            buffer.events.last().unwrap().id,
            (MAX_BROWSER_RUNTIME_EVENTS + 5) as u64
        );
    }

    #[test]
    fn console_flood_guard_pauses_and_resumes() {
        let mut guard = ConsoleFloodGuard::from_env(|_| None);
        for index in 0..(CONSOLE_FLOOD_THRESHOLD - 1) {
            assert_eq!(guard.record(1_000 + index as u64), ConsoleDecision::Allow);
        }
        assert!(matches!(
            guard.record(1_100),
            ConsoleDecision::Drop(Some(_))
        ));
        assert!(matches!(guard.record(2_000), ConsoleDecision::Drop(None)));
        assert!(matches!(
            guard.record(1_100 + CONSOLE_FLOOD_COOLDOWN_MS),
            ConsoleDecision::Notice(_)
        ));
        assert_eq!(
            guard.record(1_100 + CONSOLE_FLOOD_COOLDOWN_MS + 1),
            ConsoleDecision::Allow
        );
    }

    #[test]
    fn console_flood_guard_huge_cooldown_saturates_instead_of_wrapping() {
        // Saturating env parse + saturating resume arithmetic: an
        // absurd cooldown pauses effectively forever (TS floats never
        // overflow) instead of wrapping into an immediate resume.
        let mut guard = ConsoleFloodGuard::from_env(|name| match name {
            "BROWSER_CONSOLE_FLOOD_THRESHOLD" => Some("1".to_string()),
            "BROWSER_CONSOLE_FLOOD_COOLDOWN_MS" => Some("99999999999999999999999".to_string()),
            _ => None,
        });
        assert!(matches!(
            guard.record(1_000),
            ConsoleDecision::Drop(Some(_))
        ));
        assert!(guard.is_paused(2_000));
        assert!(matches!(guard.record(2_000), ConsoleDecision::Drop(None)));
    }

    #[test]
    fn network_recorder_trims_and_updates() {
        let mut recorder = NetworkRecorder::new(2);
        recorder.request("1", Some("https://one"), Some("GET"), None);
        recorder.request("2", Some("https://two"), Some("POST"), Some("body"));
        recorder.request("3", Some("https://three"), Some("GET"), None);
        assert_eq!(
            recorder.entries().len(),
            crate::runtime::browser_cursor::NETWORK_LOG_LIMIT.min(2)
        );
        let first = &recorder.entries()[0];
        assert_eq!(first.seq, 2);
        assert_eq!(first.request_id, "2");
        assert_eq!(first.url.as_deref(), Some("https://two"));
        assert_eq!(first.method.as_deref(), Some("POST"));
        assert_eq!(first.resource_type, None);
        assert_eq!(first.request_body.as_deref(), Some("body"));
        recorder.response("3", 204);
        assert_eq!(recorder.entries()[1].status, Some(204));
        // TS response() patches metadata only; completion is separate.
        assert!(!recorder.entries()[1].finished);
        recorder.finish("3");
        assert!(recorder.entries()[1].finished);
        recorder.fail("3", "net::ERR_FAILED");
        assert_eq!(
            recorder.entries()[1].failed.as_deref(),
            Some("net::ERR_FAILED")
        );
        // Seq stays monotonic after trimming instead of repeating at the cap.
        recorder.request("4", Some("https://four"), Some("GET"), None);
        assert_eq!(recorder.entries()[1].seq, 4);
    }

    #[test]
    fn body_truncation_counts_characters() {
        assert_eq!(clamp_body("héllo", 3), "hél…[truncated 2 chars]");
    }

    #[test]
    fn body_truncation_counts_utf16_units_like_ts() {
        // 4 astral chars = 8 units; limit 4 keeps 2 chars, elides 4 units.
        assert_eq!(
            clamp_body(&"\u{1F600}".repeat(4), 4),
            format!("{}…[truncated 4 chars]", "\u{1F600}".repeat(2))
        );
        // Odd limit drops the straddling character whole: 3 units hold
        // one emoji (2 units), the next would exceed the bound.
        assert_eq!(
            clamp_body(&"\u{1F600}".repeat(4), 3),
            format!("{}…[truncated 5 chars]", "\u{1F600}".to_string())
        );
    }

    #[test]
    fn flood_guard_peek_preserves_resume_notice_and_rounds_seconds() {
        let mut guard = ConsoleFloodGuard::from_env(|key| match key {
            "BROWSER_CONSOLE_FLOOD_WINDOW_MS" => Some("1500".into()),
            "BROWSER_CONSOLE_FLOOD_THRESHOLD" => Some("2".into()),
            "BROWSER_CONSOLE_FLOOD_COOLDOWN_MS" => Some("1500".into()),
            _ => None,
        });
        assert_eq!(guard.record(0), ConsoleDecision::Allow);
        match guard.record(100) {
            ConsoleDecision::Drop(Some(notice)) => {
                let text = notice["text"].as_str().unwrap();
                // Math.round(1500 / 1000) = 2, not the floored 1.
                assert!(text.contains("paused for 2s"), "{text}");
                assert!(text.contains("last 2s"), "{text}");
            }
            other => panic!("expected flood notice, got {other:?}"),
        }
        // Peeking after expiry must not consume the resume notice.
        assert!(!guard.is_paused(1_600));
        assert!(matches!(guard.record(1_600), ConsoleDecision::Notice(_)));
        assert_eq!(guard.record(1_601), ConsoleDecision::Allow);
    }
}
