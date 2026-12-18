//! Bounded network history for one uninterrupted grant to a managed preview.
use crate::routes::providers::redact_text;
use crate::security::sandbox_manager::PreviewNetworkGrant;
use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::{sync::Arc, time::SystemTime};
use url::{Origin, Url};

const MAX_ENTRIES: usize = 1000;
const MAX_HISTORY: usize = 4 * 1024 * 1024;
const MAX_BODY: usize = 200_000;
pub(super) const MAX_RESULT: usize = 1024 * 1024;

pub(super) fn definition() -> Value {
    json!({"name":"browser.network","category":"browser","tier":"standard","source":"builtin",
    "description":"Read same-origin requests captured since preview sharing began. URLs omit query strings and fragments. Only selected headers and bounded, redacted JSON bodies are available. Clearing the log also discards pending requests.",
    "parameters":{"type":"object","additionalProperties":false,"properties":{
        "browserId":{"type":"string"},"limit":{"type":"integer","maximum":1000,"minimum":1,"default":50},
        "bodyLimit":{"type":"integer","minimum":0,"maximum":200000,"default":20000},
        "sinceSeq":{"type":"integer","minimum":0},"urlIncludes":{"type":"string","maxLength":2048},
        "urlRegex":{"type":"string","maxLength":512},"method":{"type":"string","maxLength":32},
        "statusAtLeast":{"type":"integer","minimum":0},"includeHeaders":{"type":"boolean","default":false},
        "includeBodies":{"type":"boolean","default":true},"clear":{"type":"boolean","default":false}
    }}})
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct Query {
    #[serde(rename = "browserId")]
    _browser_id: Option<String>,
    limit: Option<usize>,
    body_limit: Option<usize>,
    since_seq: u64,
    url_includes: String,
    url_regex: String,
    method: String,
    status_at_least: u64,
    include_headers: bool,
    include_bodies: Option<bool>,
    clear: bool,
    #[serde(skip)]
    pattern: Option<Regex>,
}

impl Query {
    pub fn parse(input: &Value) -> Option<Self> {
        let mut query: Self = serde_json::from_value(input.clone()).ok()?;
        if query.method.encode_utf16().count() > 32
            || query.url_regex.encode_utf16().count() > 512
            || query.url_includes.encode_utf16().count() > 2048
        {
            return None;
        }
        if !query.url_regex.is_empty() {
            query.pattern = Some(
                RegexBuilder::new(&query.url_regex)
                    .size_limit(256 * 1024)
                    .dfa_size_limit(1024 * 1024)
                    .nest_limit(48)
                    .build()
                    .ok()?,
            );
        }
        Some(query)
    }

    pub fn body_limit(&self) -> usize {
        if self.include_bodies == Some(false) {
            return 0;
        }
        self.body_limit.unwrap_or(20000).min(MAX_BODY)
    }

    fn accepts(&self, entry: &Value) -> bool {
        let url = entry["url"].as_str().unwrap_or_default();
        entry["seq"].as_u64().unwrap_or_default() > self.since_seq
            && (self.method.is_empty()
                || entry["method"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&self.method)))
            && entry["status"].as_u64().unwrap_or_default() >= self.status_at_least
            && url.contains(&self.url_includes)
            && self
                .pattern
                .as_ref()
                .is_none_or(|pattern| pattern.is_match(url))
    }
}

pub(super) fn local_url(raw: &str, origin: &Origin) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    if url.origin() != *origin
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.scheme(), "http" | "https")
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(redact_text(url.as_str()))
}

fn headers(input: &Value) -> Value {
    let mut safe = json!({});
    if let Some(fields) = input.as_object() {
        for (name, value) in fields {
            let key = name.to_ascii_lowercase();
            if matches!(
                key.as_str(),
                "accept"
                    | "content-type"
                    | "content-length"
                    | "cache-control"
                    | "content-encoding"
                    | "transfer-encoding"
            ) && let Some(text) = value.as_str().filter(|s| s.len() <= 256)
            {
                safe[&key] = json!(redact_text(text));
            }
        }
    }
    safe
}

fn is_json(mime: &Value) -> bool {
    mime.as_str()
        .and_then(|s| s.split(';').next())
        .is_some_and(|s| {
            // JS trim semantics (BOM strips, NEL survives), matching the
            // rest of the gateway's string handling.
            let mime = crate::text::js_trim(s).to_ascii_lowercase();
            mime == "application/json" || mime.ends_with("+json")
        })
}

fn scrub(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(scrub),
        Value::Object(data) => {
            for (key, value) in data {
                let name = key.to_ascii_lowercase().replace(['-', '_'], "");
                if [
                    "token",
                    "pass",
                    "auth",
                    "session",
                    "secret",
                    "key",
                    "credential",
                    "cookie",
                    "csrf",
                    "signature",
                    "private",
                ]
                .iter()
                .any(|needle| name.contains(needle))
                {
                    *value = json!("[redacted]");
                } else {
                    scrub(value)
                }
            }
        }
        Value::String(s) => *s = redact_text(s),
        _ => {}
    }
}

pub(super) fn json_body(raw: &str, limit: usize) -> Value {
    if raw.len() > MAX_BODY || limit == 0 {
        return Value::Null;
    }
    let Ok(mut body) = serde_json::from_str::<Value>(raw) else {
        return Value::Null;
    };
    if !body.is_array() && !body.is_object() {
        return Value::Null;
    }
    scrub(&mut body);
    // UTF-16 units, matching the TS bodyLimit/clampBody budget.
    json!({"text":crate::text::utf16_truncate(&body.to_string(), limit)})
}

struct Entry {
    data: Value,
    url_digest: [u8; 32],
    bytes: usize,
    allow_body: bool,
}

#[derive(Default)]
pub(super) struct History {
    grant: Option<Arc<PreviewNetworkGrant>>,
    oldest: f64,
    entries: VecDeque<Entry>,
    bytes: usize,
    seq: u64,
}

impl History {
    pub fn revoke(&mut self) {
        *self = Self::default();
    }

    pub fn active(&mut self, grant: Option<Arc<PreviewNetworkGrant>>) -> bool {
        let Some(current) = grant.filter(|g| !g.revoked.is_cancelled()) else {
            self.revoke();
            return false;
        };
        if !self
            .grant
            .as_ref()
            .is_some_and(|prior| Arc::ptr_eq(prior, &current))
        {
            self.revoke();
            self.oldest = epoch(current.started_at);
            self.grant = Some(current);
        }
        true
    }

    pub fn permits_body(&self, selected: &Value) -> bool {
        self.grant
            .as_ref()
            .is_some_and(|g| !g.revoked.is_cancelled())
            && self.entries.iter().rev().any(|entry| {
                entry.allow_body
                    && entry.data["finished"] == true
                    && entry.data["seq"] == selected["seq"]
                    && entry.data["requestId"] == selected["requestId"]
            })
    }

    pub fn observe(&mut self, method: &str, params: &Value, origin: &Origin) {
        if self.grant.as_ref().is_none_or(|g| g.revoked.is_cancelled()) {
            self.revoke();
            return;
        }
        let Some(id) = params["requestId"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 128)
        else {
            return;
        };
        let start = method == "Network.requestWillBeSent";
        if let Some(row) = self
            .entries
            .iter_mut()
            .rev()
            .find(|row| row.data["requestId"] == id && row.data["finished"] == false)
        {
            self.bytes -= row.bytes;
            if start || method == "Network.responseReceived" {
                let response = if start {
                    &params["redirectResponse"]
                } else {
                    &params["response"]
                };
                // Match the exact, unsanitized request without retaining query values.
                row.allow_body = false;
                if let Some(url) = response["url"].as_str().filter(|s| s.len() <= 2048)
                    && <[u8; 32]>::from(Sha256::digest(url.as_bytes())) == row.url_digest
                    && let Some(status) = response["status"]
                        .as_f64()
                        .filter(|s| (100.0..=599.0).contains(s) && s.fract() == 0.0)
                {
                    let status = status as u16;
                    row.data["status"] = json!(status);
                    row.data["statusText"] = short(&response["statusText"]);
                    row.data["mimeType"] = short(&response["mimeType"]);
                    row.data["responseHeaders"] = headers(&response["headers"]);
                    row.allow_body = !start
                        && is_json(&row.data["mimeType"])
                        && !matches!(status, 300..=399 | 401 | 403);
                }
                if start {
                    row.data["finished"] = json!(true);
                    row.allow_body = false;
                }
            } else if method == "Network.loadingFailed" {
                row.data["failed"] = short(&params["errorText"]);
                row.data["finished"] = json!(true);
                row.allow_body = false;
            } else if method == "Network.loadingFinished" {
                row.data["finished"] = json!(true);
                row.allow_body &= params["encodedDataLength"]
                    .as_f64()
                    .is_some_and(|n| (0.0..=MAX_BODY as f64).contains(&n));
            }
            row.bytes = row.data.to_string().len();
            self.bytes += row.bytes;
        }
        if start {
            // CDP reuses the request id across redirects. A later hop must
            // never supply a response body for an earlier URL.
            for previous in self
                .entries
                .iter_mut()
                .rev()
                .filter(|e| e.data["requestId"] == id)
            {
                previous.allow_body = false;
            }
            let request = &params["request"];
            // The pipe can queue events while sharing is off. Only requests
            // Chromium observed after this grant (and the last clear) qualify.
            if let Some(started_at) = params["wallTime"].as_f64().filter(|v| *v >= self.oldest)
                && let Some(raw_url) = request["url"].as_str().filter(|s| s.len() <= 2048)
                && let Some(url) = local_url(raw_url, origin)
                && let Some(verb) = request["method"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 32)
            {
                let safe = headers(&request["headers"]);
                let body = request["postData"]
                    .as_str()
                    .filter(|_| is_json(&safe["content-type"]))
                    .map(|raw| json_body(raw, MAX_BODY));
                self.seq = self.seq.saturating_add(1);
                let data = json!({"seq":self.seq,"requestId":id,"url":url,"method":verb,"resourceType":short(&params["type"]),
                    "status":null,"statusText":null,"mimeType":null,"failed":null,"finished":false,
                    "startedAt":(started_at * 1000.0) as u64,"requestHeaders":safe,"responseHeaders":null,
                    "requestBody":body,"responseBody":null});
                let bytes = data.to_string().len();
                self.bytes += bytes;
                self.entries.push_back(Entry {
                    data,
                    url_digest: Sha256::digest(raw_url.as_bytes()).into(),
                    bytes,
                    allow_body: false,
                });
            }
        }
        while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_HISTORY {
            if let Some(entry) = self.entries.pop_front() {
                self.bytes -= entry.bytes
            } else {
                break;
            }
        }
    }

    pub fn select(&mut self, query: &Query, url: String) -> (Value, Vec<usize>) {
        if query.clear {
            self.entries.clear();
            self.bytes = 0;
            self.seq = 0;
            self.oldest = epoch(SystemTime::now());
            return (
                json!({"url":url,"entries":[],"cleared":true,"nextSeq":0}),
                vec![],
            );
        }
        let mut rows = Vec::new();
        let mut size = url.len() + 256;
        for entry in self
            .entries
            .iter()
            .rev()
            .filter(|e| query.accepts(&e.data))
            .take(query.limit.unwrap_or(50).clamp(1, MAX_ENTRIES))
        {
            let mut data = entry.data.clone();
            if !query.include_headers {
                data["requestHeaders"] = Value::Null;
                data["responseHeaders"] = Value::Null;
            }
            if query.body_limit() == 0 {
                data["requestBody"] = Value::Null;
            } else if let Some(raw) = data["requestBody"]["text"].as_str() {
                // TS read path applies clampBody (UTF-16 units + marker).
                data["requestBody"] = json!({"text":super::playwright_node_bridge::clamp_body(raw, query.body_limit())});
            }
            size += data.to_string().len() + 1;
            if size > MAX_RESULT {
                break;
            }
            rows.push((
                data,
                entry.allow_body && entry.data["finished"] == true && query.body_limit() > 0,
            ));
        }
        rows.reverse();
        let mut bodies = Vec::new();
        let entries: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(i, (data, allowed))| {
                if allowed {
                    bodies.push(i)
                }
                data
            })
            .collect();
        let next = entries
            .last()
            .and_then(|e| e["seq"].as_u64())
            .unwrap_or(query.since_seq);
        (json!({"url":url,"nextSeq":next,"entries":entries}), bodies)
    }
}

fn epoch(time: SystemTime) -> f64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(f64::INFINITY, |d| d.as_secs_f64())
}

fn short(value: &Value) -> Value {
    value
        .as_str()
        .filter(|s| s.len() <= 256)
        .map_or(Value::Null, |s| json!(redact_text(s)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const URL: &str = "https://project.test/check?token=omit-query";

    fn origin() -> Origin {
        Url::parse(URL).unwrap().origin()
    }

    fn grant() -> Arc<PreviewNetworkGrant> {
        Arc::new(PreviewNetworkGrant {
            started_at: SystemTime::UNIX_EPOCH + Duration::from_secs(10),
            revoked: Default::default(),
        })
    }

    fn shared() -> History {
        let mut history = History::default();
        assert!(history.active(Some(grant())));
        history
    }

    fn start(log: &mut History, id: &str, url: &str, at: f64) {
        log.observe("Network.requestWillBeSent", &json!({"wallTime":at,"requestId":id,"type":"Fetch",
            "request":{"url":url,"method":"POST","headers":{"Content-Type":"application/json; charset=utf-8",
                "Authorization":"omit-auth", "cookie":"omit-cookie", "X-Token":"omit-header"},
                "postData":r#"{"safe":1,"values":[{"passWord":"omit-pwd","access_token":"omit-token"}]}"#}}), &origin());
    }

    fn finish(log: &mut History, id: &str, url: &str, status: f64) {
        log.observe("Network.responseReceived", &json!({"requestId":id,"response":{"url":url,"status":status,
            "headers":{"Set-Cookie":"omit-cookie","Content-Length":"42"},"mimeType":"application/problem+json"}}), &origin());
        log.observe(
            "Network.loadingFinished",
            &json!({"requestId":id, "encodedDataLength":42}),
            &origin(),
        );
    }

    fn read(log: &mut History, input: Value) -> (Value, Vec<usize>) {
        log.select(
            &Query::parse(&input).unwrap(),
            "https://project.test/".into(),
        )
    }

    #[test]
    fn sensitive_fields_are_removed_before_retention_and_output_is_selective() {
        let mut log = shared();
        start(&mut log, "1", URL, 10.25);
        finish(&mut log, "1", URL, 201.0);
        assert!(!log.entries[0].data.to_string().contains("omit-"));
        let (output, bodies) = read(
            &mut log,
            json!({"includeHeaders":true,"urlIncludes":"/check", "urlRegex":"check$", "method":"post", "statusAtLeast":201}),
        );
        assert_eq!(bodies, [0]);
        let entry = &output["entries"][0];
        assert_eq!(entry["url"], "https://project.test/check");
        assert_eq!(entry["startedAt"], 10250);
        assert_eq!(entry["status"], 201);
        assert_eq!(
            entry["requestHeaders"],
            json!({"content-type":"application/json; charset=utf-8"})
        );
        assert_eq!(entry["responseHeaders"], json!({"content-length":"42"}));
        let body: Value =
            serde_json::from_str(entry["requestBody"]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"safe":1,"values":[{"passWord":"[redacted]","access_token":"[redacted]"}]})
        );
        assert_eq!(output["nextSeq"], 1);
        for input in [
            json!({"sinceSeq":1}),
            json!({"method":"get"}),
            json!({"statusAtLeast":202}),
            json!({"urlIncludes":"omit-query"}),
            json!({"urlRegex":"nomatch$"}),
        ] {
            assert_eq!(read(&mut log, input).0["entries"], json!([]));
        }
        for input in [json!({"includeBodies":false}), json!({"bodyLimit":0})] {
            let (output, bodies) = read(&mut log, input);
            assert!(bodies.is_empty());
            let row = &output["entries"][0];
            for field in [
                "requestHeaders",
                "responseHeaders",
                "requestBody",
                "responseBody",
            ] {
                assert!(row[field].is_null());
            }
        }
        // Read-path truncation uses the shared clampBody (UTF-16 units + marker).
        let clamped =
            read(&mut log, json!({"bodyLimit":2})).0["entries"][0]["requestBody"]["text"]
                .as_str()
                .unwrap()
                .to_string();
        assert!(clamped.starts_with("{\""), "{clamped}");
        assert!(clamped.contains("[truncated"), "{clamped}");
    }

    #[test]
    fn delayed_events_do_not_cross_sharing_or_clear_boundaries() {
        let mut log = History::default();
        start(&mut log, "0", URL, 20.0);
        assert!(log.entries.is_empty());
        let first = grant();
        assert!(log.active(Some(first.clone())));
        start(&mut log, "0", URL, 9.99);
        assert!(log.entries.is_empty());
        start(&mut log, "1", URL, 10.5);
        finish(&mut log, "1", URL, 200.0);
        let entry = &read(&mut log, json!({})).0["entries"][0];
        assert!(log.permits_body(entry));
        first.revoked.cancel();
        assert!(!log.permits_body(entry));
        assert!(!log.active(Some(first)));
        assert!(log.entries.is_empty());
        assert!(log.active(Some(grant())));
        start(&mut log, "2", URL, 12.0);
        assert!(log.active(Some(grant())));
        finish(&mut log, "2", URL, 200.0);
        assert!(log.entries.is_empty());
        start(&mut log, "3", URL, 15.0);
        assert_eq!(read(&mut log, json!({"clear":true})).0["cleared"], true);
        start(&mut log, "4", URL, 20.0);
        finish(&mut log, "3", URL, 200.0);
        assert!(log.entries.is_empty());
        assert_eq!(log.bytes, 0);
        assert!(!log.active(None));
    }

    #[test]
    fn bodies_require_matching_completed_responses_in_the_original_origin() {
        let mut log = shared();
        for url in [
            "https://other.test/",
            "https://user:pass@project.test/",
            "https://project.test:8443/",
            "file:///private",
        ] {
            start(&mut log, "x", url, 12.0);
        }
        start(&mut log, "", URL, 12.0);
        start(&mut log, &"x".repeat(129), URL, 12.0);
        assert!(log.entries.is_empty());
        for (i, (url, status)) in [
            ("https://project.test/check?other", 200.0),
            (URL, 401.0),
            (URL, 302.0),
            (URL, 500.2),
        ]
        .iter()
        .enumerate()
        {
            let id = i.to_string();
            start(&mut log, &id, URL, 12.0);
            finish(&mut log, &id, url, *status);
        }
        start(&mut log, "last", URL, 13.0);
        assert!(read(&mut log, json!({})).1.is_empty());
        finish(&mut log, "last", URL, 200.0);
        let (page, bodies) = read(&mut log, json!({"limit":1}));
        assert_eq!(bodies, [0]);
        let selected = &page["entries"][0];
        assert!(log.permits_body(selected));
        start(&mut log, "last", "https://other.test/", 14.0);
        assert!(!log.permits_body(selected));
        assert!(read(&mut log, json!({})).1.is_empty());
        assert!(!page.to_string().contains("omit-"));
    }

    #[test]
    fn filters_and_structured_bodies_are_bounded() {
        for input in [
            json!({"urlRegex":"["}),
            json!({"urlRegex":"a".repeat(513)}),
            json!({"method":"a".repeat(33)}),
            json!({"urlIncludes":"a".repeat(2049)}),
            json!({"requestId":"forged"}),
            json!({"includeBodies":1}),
            json!({"sinceSeq":-1}),
        ] {
            assert!(Query::parse(&input).is_none());
        }
        assert_eq!(
            Query::parse(&json!({"bodyLimit":999999}))
                .unwrap()
                .body_limit(),
            MAX_BODY
        );
        for raw in [
            "invalid",
            "42",
            r#""a credential""#,
            &" ".repeat(MAX_BODY + 1),
        ] {
            assert!(json_body(raw, 256).is_null());
        }
        assert_eq!(json_body(r#"["✓test"]"#, 3)["text"], "[\"✓");
        let safe = json_body(
            r#"[{"cookie":"omit","privateKey":"omit","deep":{"secret":"omit"}}]"#,
            512,
        );
        assert!(!safe.to_string().contains("omit"));
        assert!(safe.to_string().contains("[redacted]"));
    }

    #[test]
    fn oldest_entries_are_evicted_and_read_limits_take_the_latest_in_order() {
        let mut log = shared();
        for i in 0..MAX_ENTRIES + 3 {
            start(&mut log, &i.to_string(), URL, 12.0);
        }
        assert_eq!(log.entries.len(), MAX_ENTRIES);
        assert_eq!(log.entries[0].data["seq"], 4);
        let (page, _) = read(&mut log, json!({"limit":2}));
        assert_eq!(page["entries"][0]["seq"], MAX_ENTRIES + 2);
        assert_eq!(page["entries"][1]["seq"], MAX_ENTRIES + 3);
        assert_eq!(
            log.bytes,
            log.entries.iter().map(|e| e.bytes).sum::<usize>()
        );
    }

    #[test]
    fn json_mime_match_uses_js_trim() {
        // BOM is JS whitespace and strips; NEL is not and survives.
        assert!(is_json(&json!("\u{feff}application/json")));
        assert!(!is_json(&json!("\u{85}application/json")));
        assert!(is_json(&json!(" application/json ; charset=utf-8")));
        assert!(is_json(&json!("application/problem+json")));
        assert!(!is_json(&json!("text/plain")));
    }
}
