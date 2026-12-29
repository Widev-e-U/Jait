//! Offline startup diagnostics and owner-scoped manual metadata. Never use these counts to authorize discovery.
use crate::security::{scoped_file::ScopedFileRoot, ssrf_guard::SsrfGuard};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{ErrorKind, Read},
    path::Path,
};

mod config_json;

const LIMIT: u64 = 1024 * 1024;
const MAX_URL_BYTES: usize = 4096;

fn read(dir: &Path) -> Result<Option<Value>, ()> {
    let root = ScopedFileRoot::open(dir).map_err(|_| ())?;
    read_scoped(&root)
}

fn read_scoped(root: &ScopedFileRoot) -> Result<Option<Value>, ()> {
    let file = match root.open_regular(Path::new("utcp-manuals.json")) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let meta = file.metadata().map_err(|_| ())?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != unsafe { libc::geteuid() } || meta.nlink() != 1 || meta.mode() & 0o022 != 0
        {
            return Err(());
        }
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() as u64 > LIMIT {
        return Err(());
    }
    config_json::parse(&bytes).map(Some).map_err(|_| ())
}

// Mirror JaitVaultVariableLoader's constructor without accessing the owner's vault.
fn valid_loader(row: &Value) -> bool {
    use std::sync::LazyLock;
    static OTHER: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\p{C}").unwrap());
    fn identifier(s: &str) -> bool {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }
    row["ownerId"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
        && row["id"].as_str().is_some_and(identifier)
        && row["callTemplate"]["name"] == row["id"]
        && row["vaultVariables"].as_object().is_some_and(|vars| {
            vars.iter().all(|(name, value)| {
                identifier(name)
                    && value.as_str().is_some_and(|key| {
                        !key.is_empty()
                            && key.encode_utf16().count() <= 128
                            && key.trim() == key
                            && !OTHER.is_match(key)
                    })
            })
        })
}

fn http_only(template: &Value) -> bool {
    template["call_template_type"] == "http"
        && template
            .get("allowed_communication_protocols")
            .is_none_or(|p| p == &json!(["http"]))
}

// Deliberately narrow subset of normalizeCallTemplate. No auth or substitutions.
fn plain_get(row: &Value) -> bool {
    reviewable_manual(row)
        && row["vaultVariables"]
            .as_object()
            .is_some_and(|v| v.is_empty())
        && plain_template(&row["callTemplate"], true)
}

fn reviewable_manual(row: &Value) -> bool {
    row.get("enabled").is_none_or(|v| v == true)
        && ["tools", "manual", "pendingToolDigest", "digest"]
            .iter()
            .all(|key| row.get(*key).is_none())
}

fn local_hostname(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost")
}

fn plain_template(template: &Value, allow_loopback: bool) -> bool {
    if !http_only(template)
        || template.get("http_method").is_some_and(|m| m != "GET")
        || !template.as_object().is_some_and(|o| {
            o.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "name"
                        | "call_template_type"
                        | "http_method"
                        | "url"
                        | "allowed_communication_protocols"
                )
            })
        })
    {
        return false;
    }
    let Some(raw) = template["url"].as_str() else {
        return false;
    };
    if raw.len() > MAX_URL_BYTES || raw.contains(['$', '{', '}', '\r', '\n', '\0']) {
        return false;
    }
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(host)) => local_hostname(host),
        _ => false,
    };
    if local {
        return allow_loopback && matches!(url.scheme(), "http" | "https");
    }
    url.scheme() == "https" && SsrfGuard::default().validate(raw).is_ok()
}

// Presence only. Never resolve a vault key or use this result to grant access.
fn missing_mapping(row: &Value) -> Option<bool> {
    use std::{collections::HashSet, sync::LazyLock};
    static VARIABLE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\$\{([a-zA-Z0-9_]+)\}|\$([a-zA-Z0-9_]+)").unwrap());
    let id = row["id"].as_str()?;
    let prefix = format!("{}_", id.replace('_', "__"));
    let mut keys = HashSet::new();
    for (name, value) in row["vaultVariables"].as_object()? {
        if value.as_str()?.is_empty() {
            return None;
        }
        keys.insert(name.as_str());
        if let Some(short) = name.strip_prefix(&prefix) {
            keys.insert(short);
        }
    }
    let mut missing = false;
    let mut stack = vec![(row.get("callTemplate")?, 0, false)];
    while let Some((value, depth, headers)) = stack.pop() {
        if depth > 32 {
            return None;
        }
        match value {
            Value::Array(items) => stack.extend(items.iter().map(|v| (v, depth + 1, headers))),
            Value::Object(items) => {
                for (key, item) in items {
                    let (field, sensitive) = crate::tools::registry::utcp_input_field(key, headers);
                    if let Some(kind) = item.as_str() {
                        // The stored-config loader rejects plaintext before mapping checks.
                        if sensitive && !kind.is_empty() && !VARIABLE.is_match(kind) {
                            return None;
                        }
                        if field == "auth_type"
                            && !matches!(kind, "api_key" | "basic" | "oauth2_user")
                        {
                            return None;
                        }
                    }
                    stack.push((item, depth + 1, field == "headers"));
                }
            }
            Value::String(s) if !missing && !s.contains("$ref") => {
                missing = VARIABLE.captures_iter(s).any(|m| {
                    let key = m.get(1).or_else(|| m.get(2)).unwrap().as_str();
                    !keys.contains(key)
                });
            }
            _ => {}
        }
    }
    Some(missing)
}

struct StartupPlan<'a> {
    offline: Vec<&'a Value>,
    unsupported: usize,
    missing: usize,
}

fn id_counts(rows: &[Value]) -> HashMap<&str, usize> {
    let mut ids = HashMap::new();
    for row in rows {
        if let Some(id) = row["id"].as_str() {
            *ids.entry(id).or_insert(0usize) += 1;
        }
    }
    ids
}

pub(super) const LIST: &str = "utcp.list_manuals";

pub(super) fn definition() -> &'static Value {
    static DEF: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        json!({
            "name":LIST,"displayName":"List UTCP manuals",
            "description":"List the current user's UTCP manuals and their connection/review status without exposing credentials.",
            "tier":"standard","category":"gateway","source":"builtin","risk":"low",
            "defaultConsentLevel":"none","parameters":{"type":"object","properties":{}}
        })
    });
    &DEF
}

// Metadata only. A matching placeholder grants no vault or network access.
fn listable_template(row: &Value) -> bool {
    plain_template(&row["callTemplate"], true) || vault_header(row, true).is_some()
}

struct VaultHeader<'a> {
    name: &'a str,
    prefix: &'a str,
}

fn vault_header(row: &Value, allow_loopback: bool) -> Option<VaultHeader<'_>> {
    let template = &row["callTemplate"];
    let auth = &template["auth"];
    let name = auth["var_name"].as_str()?;
    let api_key = auth["api_key"].as_str()?;
    let prefix = api_key.strip_suffix("${JAIT_API_KEY}")?;
    if name.len() > 64
        || !name.as_bytes().first()?.is_ascii_alphabetic()
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with("-key")
        || ["sec-", "proxy-", "x-forwarded-", "x-original-"]
            .into_iter()
            .any(|prefix| lower.starts_with(prefix))
    {
        return None;
    }
    if !matches!(prefix, "" | "Bearer ")
        || row["applyApiKeyToTools"] != true
        || !(row["vaultVariables"]["JAIT_API_KEY"].is_string()
            || row["id"].as_str().is_some_and(|id| {
                let key = format!("{}_JAIT_API_KEY", id.replace('_', "__"));
                row["vaultVariables"][key].is_string()
            }))
        || auth != &template["auth_tools"]
        || auth
            != &json!({"auth_type":"api_key","api_key":api_key,
                           "var_name":name,"location":"header"})
    {
        return None;
    }
    let mut source = template.clone();
    let fields = source.as_object_mut()?;
    fields.remove("auth");
    fields.remove("auth_tools");
    plain_template(
        &source,
        allow_loopback && name == "X-API-Key" && prefix.is_empty(),
    )
    .then_some(VaultHeader { name, prefix })
}

pub(super) fn list(dir: &Path, owner: &str, review: &PendingReview) -> Value {
    if owner.is_empty() {
        return json!({"ok":false,"message":"An authenticated Jait chat is required."});
    }
    let doc = match read(dir) {
        Ok(Some(doc)) => doc,
        Ok(None) => json!({"manuals":[]}),
        Err(_) => return json!({"ok":false,"message":"Could not read UTCP manuals"}),
    };
    let Some(rows) = doc["manuals"].as_array() else {
        return json!({"ok":false,"message":"Could not read UTCP manuals"});
    };
    let ids = id_counts(rows);
    let manuals: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            if row["ownerId"] != owner
                || ids.get(id) != Some(&1)
                || !valid_loader(row)
                || !listable_template(row)
            {
                return None;
            }
            let variables: Vec<_> = row["vaultVariables"].as_object()?.keys().collect();
            let mut item = json!({
                "id":id, "name":row["name"].as_str()?, "status":"disconnected",
                "toolCount":0, "reviewRequired":false, "variables":variables,
                "allowPrivateNetwork":row["allowPrivateNetwork"] == true,
                "approved":row["approvedToolDigest"].as_str().is_some_and(startup::valid_digest)
            });
            if let Some((_, outcome)) = review
                .iter()
                .filter_map(|slot| slot.get())
                .find(|(reviewed, _)| reviewed == row)
            {
                match outcome {
                    startup::ListingOutcome::Active { manual, tools } => {
                        if manual.review_required() {
                            item["status"] = json!("connected");
                            item["reviewRequired"] = json!(true);
                            item["error"] = json!("Tool definitions require review");
                        } else if !manual.is_revoked() {
                            item["status"] = json!("connected");
                            item["toolCount"] = json!(tools.len());
                        }
                    }
                    startup::ListingOutcome::NeedsReview => {
                        item["status"] = json!("connected");
                        item["reviewRequired"] = json!(true);
                        item["error"] = json!("Tool definitions require review");
                    }
                    startup::ListingOutcome::InvalidNames => {
                        item["status"] = json!("error");
                        item["error"] = json!("UTCP manual contains duplicate or empty tool names");
                    }
                    startup::ListingOutcome::DiscoveryFailed => {
                        item["status"] = json!("error");
                        item["error"] = json!("UTCP discovery failed");
                    }
                    startup::ListingOutcome::CredentialUnavailable => {
                        item["status"] = json!("error");
                        item["error"] = json!("UTCP credential unavailable");
                    }
                    startup::ListingOutcome::Collision(message) => {
                        item["status"] = json!("error");
                        item["error"] = json!(message);
                    }
                }
            }
            Some(item)
        })
        .collect();
    json!({"ok":true,"message":format!("Found {} UTCP manual(s)",manuals.len()),"data":{"manuals":manuals}})
}

fn startup_plan(doc: &Value) -> Option<StartupPlan<'_>> {
    // A disabled or malformed sibling still makes ownership ambiguous.
    let rows = doc["manuals"].as_array()?;
    let ids = id_counts(rows);
    let mut offline = Vec::new();
    let mut unsupported = 0;
    let mut missing = 0;
    for row in rows {
        if row["enabled"] == false {
            continue;
        }
        if !valid_loader(row) || row["id"].as_str().and_then(|id| ids.get(id)) != Some(&1) {
            unsupported += 1;
        } else if plain_get(row) {
            offline.push(row);
        } else {
            unsupported += 1;
            if http_only(&row["callTemplate"]) && missing_mapping(row) == Some(true) {
                missing += 1;
            }
        }
    }
    Some(StartupPlan {
        offline,
        unsupported,
        missing,
    })
}

fn counts(doc: &Value) -> Option<(usize, usize, usize)> {
    let plan = startup_plan(doc)?;
    Some((plan.offline.len(), plan.unsupported, plan.missing))
}

pub(super) fn inspect(dir: &Path) {
    let result = match read(dir) {
        Ok(None) => return,
        Ok(Some(doc)) => counts(&doc),
        Err(()) => None,
    };
    let event = match result {
        Some((0, 0, 0)) => return,
        Some((offline, unsupported, missing)) => {
            let mut event =
                json!({"event":"utcp.offline","offline":offline,"unsupported":unsupported});
            if missing > 0 {
                event["missingMappings"] = json!(missing);
            }
            event
        }
        None => json!({"event":"utcp.invalid-config"}),
    };
    eprintln!("{event}");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utcp_intake_named_loopback_policy() {
        let mut template =
            json!({"call_template_type":"http","url":"https://Tools.Localhost/manual"});
        assert!(plain_template(&template, true));
        assert!(!plain_template(&template, false));
        for host in [
            "notlocalhost",
            "localhost.example",
            "tools.localhost.example",
        ] {
            template["url"] = json!(format!("http://{host}/manual"));
            assert!(!plain_template(&template, true));
        }
    }

    #[test]
    fn utcp_intake_saved_vault_header() {
        let config: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/utcp-header.json")).unwrap();
        let mut row = config["config"].clone();
        let set_header = |row: &mut Value, name: &str| {
            row["callTemplate"]["auth_tools"]["var_name"] = json!(name);
            row["callTemplate"]["auth"] = row["callTemplate"]["auth_tools"].clone();
        };
        let set_key = |row: &mut Value, key: &str| {
            row["callTemplate"]["auth_tools"]["api_key"] = json!(key);
            row["callTemplate"]["auth"] = row["callTemplate"]["auth_tools"].clone();
        };
        let longest = format!("{}-Key", "a".repeat(60));
        for name in ["X-API-Key", "X-Service-Key", &longest] {
            set_header(&mut row, name);
            assert_eq!(
                vault_header(&row, false).map(|header| (header.name, header.prefix)),
                Some((name, ""))
            );
        }
        let too_long = format!("a{longest}");
        for name in [
            "",
            "-Key",
            "X Service-Key",
            "Host",
            "Sec-WebSocket-Key",
            "Proxy-API-Key",
            "X-Forwarded-API-Key",
            "X-Original-API-Key",
            &too_long,
        ] {
            set_header(&mut row, name);
            assert!(vault_header(&row, false).is_none(), "{name}");
        }
        set_header(&mut row, "X-Service-Key");
        row["callTemplate"]["auth_tools"]["var_name"] = json!("X-Other-Key");
        assert!(vault_header(&row, false).is_none());

        set_header(&mut row, "X-Service-Key");
        set_key(&mut row, "Bearer ${JAIT_API_KEY}");
        assert_eq!(
            vault_header(&row, false).map(|header| (header.name, header.prefix)),
            Some(("X-Service-Key", "Bearer "))
        );
        row["callTemplate"]["auth_tools"]["api_key"] = json!("${JAIT_API_KEY}");
        assert!(vault_header(&row, false).is_none());
        for key in [
            "Token ${JAIT_API_KEY}",
            "Bearer\n${JAIT_API_KEY}",
            "Bearer ${OTHER_KEY}",
        ] {
            set_key(&mut row, key);
            assert!(vault_header(&row, false).is_none());
        }

        set_key(&mut row, "${JAIT_API_KEY}");
        row["callTemplate"]["url"] = json!("http://127.0.0.1:19876/manual");
        assert!(vault_header(&row, true).is_none());
        set_header(&mut row, "X-API-Key");
        assert_eq!(
            vault_header(&row, true).map(|header| header.name),
            Some("X-API-Key")
        );
        set_key(&mut row, "Bearer ${JAIT_API_KEY}");
        assert!(vault_header(&row, true).is_none());
    }

    #[test]
    fn utcp_intake_loader_inputs() {
        let mut row = json!({"id":"a_2","ownerId":"owner","callTemplate":{"name":"a_2"},
            "vaultVariables":{"A_9":"🔑".repeat(64)}});
        assert!(valid_loader(&row));
        for key in [
            "",
            " key",
            "key ",
            "a\u{200b}b",
            "a\u{e000}",
            &"🔑".repeat(65),
        ] {
            row["vaultVariables"]["A_9"] = json!(key);
            assert!(!valid_loader(&row));
        }
        row["vaultVariables"] = json!({"bad-key":"key"});
        assert!(!valid_loader(&row));
        row["vaultVariables"] = json!({});
        row["callTemplate"]["name"] = json!("foreign");
        assert!(!valid_loader(&row));
        row["callTemplate"]["name"] = json!("a_2");
        row["ownerId"] = json!(" ");
        assert!(!valid_loader(&row));
    }

    #[test]
    fn utcp_intake_transport_isolation() {
        let mut row = json!({"id":"a","ownerId":"o","vaultVariables":{},"callTemplate":{
            "name":"a","call_template_type":"http","headers":{"X":"$MISSING"}}});
        let check = |row: &Value, expected| {
            assert_eq!(counts(&json!({"manuals":[row]})), Some((0, 1, expected)));
        };
        check(&row, 1);
        row["callTemplate"]["call_template_type"] = json!("cli");
        check(&row, 0);
        row["callTemplate"]["call_template_type"] = json!("http");
        for protocols in [json!([]), json!(["http", "cli"]), json!(["http"])] {
            row["callTemplate"]["allowed_communication_protocols"] = protocols;
            check(
                &row,
                usize::from(
                    row["callTemplate"]["allowed_communication_protocols"] == json!(["http"]),
                ),
            );
        }
        for key in ["authType", "auth-type", "AUTH_TYPE", "auth_type"] {
            for (kind, expected) in [
                ("api_key", 1),
                ("basic", 1),
                ("oauth2_user", 1),
                ("oauth2_client", 0),
                ("API_KEY", 0),
            ] {
                row["callTemplate"]["nested"] = json!([{(key):kind}]);
                check(&row, expected);
            }
        }
    }

    #[test]
    fn utcp_intake_stored_credentials() {
        let doc: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/utcp-stored.json")).unwrap();
        assert_eq!(counts(&doc), Some((1, 2, 1)));
        let mut row = doc["manuals"][1].clone();
        for field in [
            "clientSecret",
            "proxyAuthorization",
            "proxyauthorization",
            "prefix_proxyauthorization",
            "access-token",
        ] {
            row["callTemplate"]["nested"] = json!([{(field):"secret-canary"}]);
            assert_eq!(missing_mapping(&row), None);
        }
        row["callTemplate"]["nested"] = json!({"headers":[{"X-Token-Id":"identifier"}]});
        assert_eq!(missing_mapping(&row), Some(true));
    }

    #[test]
    fn utcp_intake_mapping_boundaries() {
        let mut row = json!({"id":"a_b","vaultVariables":{"A":"one","a__b_B":"two"},
            "callTemplate":{"$KEY":["$A ${B}", "$ref $IGNORE"]}});
        assert_eq!(missing_mapping(&row), Some(false));
        row["callTemplate"] = json!("$A ${B} $C $C");
        for _ in 0..32 {
            row["callTemplate"] = json!([row["callTemplate"]]);
        }
        assert_eq!(missing_mapping(&row), Some(true));
        row["callTemplate"] = json!([row["callTemplate"], "$C"]);
        assert_eq!(missing_mapping(&row), None);
    }

    #[test]
    fn utcp_intake_rejects_ambiguous_owners_and_unsafe_templates() {
        let row = json!({"id":"one","ownerId":"a","vaultVariables":{},"callTemplate":{
            "name":"one","call_template_type":"http","url":"http://127.0.0.1/manual"}});
        let mut other = row.clone();
        other["ownerId"] = json!("b");
        assert_eq!(counts(&json!({"manuals":[row,other]})), Some((0, 2, 0)));
        assert!(plain_get(&row));
        for url in [
            "http://example.org",
            "https://user:pass@example.org",
            "https://example.org/?token=key",
            "https://${HOST}/",
        ] {
            other["callTemplate"]["url"] = json!(url);
            assert!(!plain_get(&other));
        }
        other = row.clone();
        other["callTemplate"]["auth"] = json!({"api_key":"plaintext"});
        assert!(!plain_get(&other));
        assert_eq!(
            counts(&json!({"manuals":[null,{},{"enabled":false}]})),
            Some((0, 2, 0))
        );
    }
}

mod digest;
mod discovery;
mod startup;
pub(super) use startup::{ActiveTool, PendingReview, start_review};

pub(super) fn active_for_owner(
    review: &PendingReview,
    owner: &str,
) -> Vec<std::sync::Arc<ActiveTool>> {
    review
        .iter()
        .filter_map(|slot| slot.get())
        .filter_map(|(_, outcome)| match outcome {
            startup::ListingOutcome::Active { manual, tools }
                if manual.owner() == owner && manual.current() =>
            {
                Some(tools)
            }
            _ => None,
        })
        .flatten()
        .cloned()
        .collect()
}

pub(super) fn discovery_policy<'a>(
    disabled: &'a std::collections::HashSet<String>,
    tools: &[std::sync::Arc<ActiveTool>],
    context: &crate::security::consent_executor::ToolExecutionContext,
) -> std::borrow::Cow<'a, std::collections::HashSet<String>> {
    let mut disabled = std::borrow::Cow::Borrowed(disabled);
    let mut current = std::collections::HashMap::new();
    for tool in tools {
        let manual = &tool.manual;
        if !tool.allows(context)
            || !*current
                .entry(std::sync::Arc::as_ptr(manual))
                .or_insert_with(|| manual.current())
        {
            disabled.to_mut().insert(tool.name().into());
        }
    }
    disabled
}
