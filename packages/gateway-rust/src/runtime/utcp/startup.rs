//! Restore reviewed manuals and run explicitly selected local checks.
use super::{
    discovery::{Discovery, Review, Target},
    read,
};
use crate::{
    execution::process_runner::ProcessCancellation, routes::auth::AuthState,
    services::users::UserService,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

mod live;
use live::ActiveManual;
pub(in crate::runtime) use live::ActiveTool;

pub(crate) enum ListingOutcome {
    Active {
        manual: Arc<ActiveManual>,
        tools: Vec<Arc<ActiveTool>>,
    },
    NeedsReview,
    CredentialUnavailable,
    DiscoveryFailed,
    InvalidNames,
    Collision(String),
}

const MAX_LOCAL_SELECTORS: usize = 8;
const MAX_PUBLIC_APPROVED: usize = 16;
const MAX_PUBLIC_UNAPPROVED: usize = 16;
type Slot = OnceLock<(Value, ListingOutcome)>;
pub(crate) type PendingReview = Arc<[Slot; MAX_PUBLIC_APPROVED + MAX_PUBLIC_UNAPPROVED]>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    manuals: Vec<Selector>,
}

fn selections(raw: &str) -> Option<Vec<Selector>> {
    let rows = match serde_json::from_str::<Selector>(raw) {
        Ok(one) => vec![one],
        Err(_) => serde_json::from_str::<Batch>(raw).ok()?.manuals,
    };
    let owner = &rows.first()?.owner_id;
    if rows.len() > MAX_LOCAL_SELECTORS || owner.trim().is_empty() {
        return None;
    }
    for (i, row) in rows.iter().enumerate() {
        row.target()?;
        if &row.owner_id != owner
            || row.id.trim().is_empty()
            || rows[..i].iter().any(|prior| prior.id == row.id)
        {
            return None;
        }
    }
    Some(rows)
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Selector {
    owner_id: String,
    id: String,
    url: String,
    #[serde(default, deserialize_with = "selected_digest")]
    approved_tool_digest: Option<String>,
}

// An explicit null must not act like an omitted approval.
fn selected_digest<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let digest = String::deserialize(d)?;
    if !valid_digest(&digest) {
        return Err(serde::de::Error::custom("invalid approval digest"));
    }
    Ok(Some(digest))
}

pub(super) fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

impl Selector {
    fn saved_public(row: &Value) -> Option<Self> {
        let approved_tool_digest = match row.get("approvedToolDigest") {
            None => None,
            Some(Value::String(digest)) if valid_digest(digest) => Some(digest.clone()),
            Some(_) => return None,
        };
        if row["name"].as_str().is_none_or(|s| s.trim().is_empty())
            || row.get("allowPrivateNetwork").is_some_and(|v| v != false)
        {
            return None;
        }
        Discovery::for_public_selection(row)?;
        Some(Self {
            owner_id: row["ownerId"].as_str()?.to_owned(),
            id: row["id"].as_str()?.to_owned(),
            url: row["callTemplate"]["url"].as_str()?.to_owned(),
            approved_tool_digest,
        })
    }

    async fn load(&self, dir: &Path) -> Option<Value> {
        let selector = self.clone();
        let dir = dir.to_owned();
        tokio::task::spawn_blocking(move || {
            let doc = read(&dir).ok()??;
            selector.select(&doc).cloned()
        })
        .await
        .ok()?
    }

    fn target(&self) -> Option<SocketAddr> {
        local_target(&self.url)
    }

    fn select<'a>(&self, doc: &'a Value) -> Option<&'a Value> {
        let row = unique_manual(doc, &self.id)?;
        if row["ownerId"] != self.owner_id
            || row["callTemplate"]["url"] != self.url
            || row["name"].as_str().is_none_or(|s| s.trim().is_empty())
            || row.get("allowPrivateNetwork").is_some_and(|v| v != false)
            || !super::valid_loader(row)
            || !match &self.approved_tool_digest {
                Some(digest) => row["approvedToolDigest"].as_str() == Some(digest.as_str()),
                None => row.get("approvedToolDigest").is_none(),
            }
        {
            return None;
        }
        let plain =
            super::plain_get(row) && row.get("applyApiKeyToTools").is_none_or(|v| v == false);
        // An explicit local vault review requires a saved approval.
        let vault_auth = super::reviewable_manual(row)
            && super::vault_header(row, self.approved_tool_digest.is_some()).is_some();
        (plain || vault_auth).then_some(row)
    }
}

fn local_target(raw: &str) -> Option<SocketAddr> {
    let url = url::Url::parse(raw).ok()?;
    let port = url.port()?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || port < 1024
        || raw != format!("http://127.0.0.1:{port}{}", url.path())
    {
        return None;
    }
    Some(([127, 0, 0, 1], port).into())
}

#[derive(Clone, Copy)]
enum StartupMode {
    Review,
    Activate,
}

fn unique_manual<'a>(doc: &'a Value, id: &str) -> Option<&'a Value> {
    let rows = doc["manuals"].as_array()?;
    let mut matches = rows.iter().filter(|row| row["id"] == id);
    let row = matches.next()?;
    matches.next().is_none().then_some(row)
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct VaultCheck {
    owner_id: String,
    id: String,
    url: String,
}

impl VaultCheck {
    fn select<'a>(&self, doc: &'a Value) -> Option<&'a Value> {
        let row = unique_manual(doc, &self.id)?;
        (row["ownerId"] == self.owner_id
            && row["callTemplate"]["url"] == self.url
            && row.get("enabled").is_none_or(|v| v == true)
            && row["name"].as_str().is_some_and(|s| !s.trim().is_empty())
            && row["callTemplate"]["auth"].is_object()
            && super::valid_loader(row)
            && super::listable_template(row))
        .then_some(row)
    }

    async fn load(&self, dir: &Path) -> Option<Value> {
        let check = self.clone();
        let dir = dir.to_owned();
        tokio::task::spawn_blocking(move || check.select(&read(&dir).ok()??).cloned())
            .await
            .ok()?
    }

    async fn run(
        self,
        dir: PathBuf,
        auth: AuthState,
        pending: PendingReview,
        stop: ProcessCancellation,
    ) {
        let Some(row) = self.load(&dir).await else {
            return;
        };
        if stop.is_cancelled() {
            return;
        }
        let config = row.clone();
        let owner = self.owner_id.clone();
        let key = auth.signing_secret();
        // get_value records last use. Keep the decrypted value inside the primary worker.
        let result = auth
            .with_database(move |db| {
                if !UserService::new(db).exists(&owner)? {
                    return Ok(None);
                }
                let vault = crate::services::user_secrets::UserSecretService::new(&key);
                Ok(Some(super::discovery::vault::header_available(
                    db, &vault, &config, &owner,
                )))
            })
            .await;
        let Ok(Some(available)) = result else { return };
        if self.load(&dir).await.as_ref() != Some(&row) || stop.is_cancelled() {
            return;
        }
        if !available {
            let _ = pending[0].set((row, ListingOutcome::CredentialUnavailable));
        }
        eprintln!("{}", serde_json::json!({"event":"utcp.vault-checked"}));
    }
}

struct PlannedReview {
    selector: Selector,
    target: Target,
    snapshot: Value,
}

fn planned_reviews(doc: &Value, selectors: Option<&[Selector]>) -> Option<Vec<PlannedReview>> {
    let rows = doc["manuals"].as_array()?;
    let ids = super::id_counts(rows);
    let mut remaining_reviews = if selectors.is_some() {
        MAX_LOCAL_SELECTORS
    } else {
        MAX_PUBLIC_APPROVED
    };
    let mut remaining_discoveries = MAX_PUBLIC_UNAPPROVED;
    Some(
        rows.iter()
            .filter_map(|row| {
                if ids.get(row["id"].as_str()?) != Some(&1) {
                    return None;
                }
                let (selector, target) = match selectors {
                    Some(selectors) => {
                        let selector = selectors.iter().find(|s| row["id"] == s.id)?;
                        if selector.select(doc) != Some(row) {
                            return None;
                        }
                        (selector.clone(), Target::Local(selector.target()?))
                    }
                    None => (Selector::saved_public(row)?, Target::Public),
                };
                let remaining = if matches!(target, Target::Public)
                    && selector.approved_tool_digest.is_none()
                {
                    &mut remaining_discoveries
                } else {
                    &mut remaining_reviews
                };
                *remaining = remaining.checked_sub(1)?;
                Some(PlannedReview {
                    selector,
                    target,
                    snapshot: row.clone(),
                })
            })
            .collect(),
    )
}

pub(crate) fn start_review(
    dir: PathBuf,
    auth: AuthState,
    pending: PendingReview,
    stop: ProcessCancellation,
) -> Option<tokio::task::JoinHandle<()>> {
    let vault = std::env::var_os("JAIT_RUST_UTCP_VAULT_CHECK");
    let review = std::env::var_os("JAIT_RUST_UTCP_LOCAL_REVIEW");
    let activate = std::env::var_os("JAIT_RUST_UTCP_LOCAL_TOOLS");
    let (selectors, mode) = match (vault, review, activate) {
        (Some(raw), None, None) => {
            let check: VaultCheck = serde_json::from_str(raw.to_str()?).ok()?;
            return Some(tokio::spawn(check.run(dir, auth, pending, stop)));
        }
        (None, Some(raw), None) => (Some(selections(raw.to_str()?)?), StartupMode::Review),
        (None, None, Some(raw)) => {
            let selectors = selections(raw.to_str()?)?;
            if selectors
                .iter()
                .any(|selector| selector.approved_tool_digest.is_none())
            {
                return None;
            }
            (Some(selectors), StartupMode::Activate)
        }
        (None, None, None) => (None, StartupMode::Activate),
        _ => return None,
    };
    Some(tokio::spawn(async move {
        let root = dir.clone();
        let plan = tokio::task::spawn_blocking(move || {
            planned_reviews(&read(&root).ok()??, selectors.as_deref())
        })
        .await;
        let Ok(Some(rows)) = plan else { return };
        for (plan, slot) in rows.into_iter().zip(pending.iter()) {
            if stop.is_cancelled() {
                break;
            }
            review_one(plan, &dir, &auth, slot, &stop, mode).await;
        }
    }))
}

async fn owner_header_key(auth: &AuthState, row: &Value, owner: &str) -> Option<String> {
    let config = row.clone();
    let owner = owner.to_owned();
    let signing_secret = auth.signing_secret();
    auth.with_database(move |db| {
        if !UserService::new(db).exists(&owner)? {
            return Ok(None);
        }
        let vault = crate::services::user_secrets::UserSecretService::new(&signing_secret);
        Ok(super::discovery::vault::header_key(
            db, &vault, &config, &owner,
        ))
    })
    .await
    .ok()
    .flatten()
}

async fn review_one(
    plan: PlannedReview,
    dir: &Path,
    auth: &AuthState,
    pending: &Slot,
    stop: &ProcessCancellation,
    mode: StartupMode,
) {
    let PlannedReview {
        selector,
        target,
        snapshot,
    } = plan;
    let owner = selector.owner_id.clone();
    let exists = auth
        .with_read_database(move |db| Ok(UserService::new(db).find_by_id(&owner)?.is_some()))
        .await;
    if !matches!(exists, Ok(true)) || stop.is_cancelled() {
        return;
    }
    let Some(row) = selector.load(dir).await else {
        return;
    };
    if row != snapshot || stop.is_cancelled() {
        return;
    }
    let Ok(url) = url::Url::parse(&selector.url) else {
        return;
    };
    let owner = &selector.owner_id;
    let api_key = if super::vault_header(&row, true).is_some() {
        let credential = owner_header_key(auth, &row, owner).await;
        let current = selector.load(dir).await;
        if stop.is_cancelled() {
            return;
        }
        if current.as_ref() != Some(&row) {
            eprintln!("{}", serde_json::json!({"event":"utcp.review-stale"}));
            return;
        }
        if credential.is_none() {
            let _ = pending.set((row, ListingOutcome::CredentialUnavailable));
            eprintln!("{}", serde_json::json!({"event":"utcp.review-failed"}));
            return;
        }
        credential
    } else {
        None
    };
    let discovery = match target {
        Target::Public => Discovery::for_public_selection(&row),
        Target::Local(_) if matches!(mode, StartupMode::Review) && api_key.is_none() => {
            Discovery::new(&row)
        }
        Target::Local(socket) => Discovery::for_local_selection(&row, socket),
    };
    let Some(mut discovery) = discovery else {
        return;
    };
    let connection = tokio::select! {
        biased;
        _ = stop.wait_cancelled() => return,
        connection = target.connect(&url) => connection,
    };
    if matches!(target, Target::Public) && selector.load(dir).await.as_ref() != Some(&row) {
        return;
    }
    let result = match connection {
        Some(connection) => {
            discovery
                .tools(
                    owner,
                    &connection,
                    api_key.as_deref(),
                    stop.wait_cancelled(),
                )
                .await
        }
        None => Err(Review::Invalid),
    };
    if stop.is_cancelled() {
        return;
    }
    // A saved manual can be replaced while the HTTP request is in flight.
    // Repeat scoped selection, including uniqueness, before reporting any outcome.
    if matches!(result, Err(Review::Stale)) {
        return;
    }
    let current = selector.load(dir).await;
    if stop.is_cancelled() {
        return;
    }
    if current.as_ref() != Some(&row) {
        eprintln!("{}", serde_json::json!({"event":"utcp.review-stale"}));
        return;
    }
    match result {
        Err(Review::NeedsReview) => {
            // Listing checks the owner, uniqueness and complete configuration on each request.
            let _ = pending.set((row, ListingOutcome::NeedsReview));
        }
        Ok(tools) => match mode {
            StartupMode::Review => {
                eprintln!("{}", serde_json::json!({"event":"utcp.review-matched"}));
            }
            StartupMode::Activate => {
                let vault = api_key.as_deref().map(|key| (auth, key));
                if let Some(outcome) =
                    ActiveManual::activate(dir, selector, target, url, &row, &tools, vault)
                {
                    let _ = pending.set((row, outcome));
                    let event = match target {
                        Target::Local(_) => "utcp.local-tool-registered",
                        Target::Public => "utcp.public-manual-registered",
                    };
                    eprintln!("{}", serde_json::json!({"event":event}));
                } else {
                    let _ = pending.set((row, ListingOutcome::DiscoveryFailed));
                    eprintln!("{}", serde_json::json!({"event":"utcp.review-failed"}));
                }
            }
        },
        Err(Review::NameCollision(message)) => {
            let _ = pending.set((row, ListingOutcome::Collision(message)));
            eprintln!("{}", serde_json::json!({"event":"utcp.review-collision"}));
        }
        Err(result @ (Review::Invalid | Review::InvalidNames)) => {
            let outcome = if result == Review::InvalidNames {
                ListingOutcome::InvalidNames
            } else {
                ListingOutcome::DiscoveryFailed
            };
            let _ = pending.set((row, outcome));
            eprintln!("{}", serde_json::json!({"event":"utcp.review-failed"}));
        }
        Err(Review::Stale) => {}
        #[cfg(test)]
        Err(Review::DigestMatches) => unreachable!("a match returns validated tools"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn utcp_intake_configured_public_plan() {
        let row = |id: &str, owner: &str| {
            json!({
                "id": id, "ownerId": owner, "name": "Fixture", "vaultVariables": {},
                "approvedToolDigest": "a".repeat(64),
                "callTemplate": {"name": id, "call_template_type": "http", "url": "https://example.org/manual"},
            })
        };
        let first = row("first", "owner");
        let second = row("second", "another");
        let mut disabled = row("disabled", "owner");
        disabled["enabled"] = json!(false);
        let mut private = row("local", "owner");
        private["callTemplate"]["url"] = json!("https://127.0.0.1:19876/manual");
        let mut unapproved = row("unapproved", "owner");
        unapproved
            .as_object_mut()
            .unwrap()
            .remove("approvedToolDigest");
        let ambiguous = row("duplicate", "owner");
        let mut other = row("duplicate", "another");
        other["enabled"] = json!(false);
        let doc =
            json!({"manuals": [disabled, first, private, ambiguous, unapproved, second, other]});
        let plan = planned_reviews(&doc, None).unwrap();
        let selected: Vec<_> = plan
            .iter()
            .map(|plan| {
                assert!(matches!(plan.target, Target::Public));
                assert_eq!(plan.selector.select(&doc), Some(&plan.snapshot));
                (plan.selector.id.as_str(), plan.selector.owner_id.as_str())
            })
            .collect();
        assert_eq!(
            selected,
            [
                ("first", "owner"),
                ("unapproved", "owner"),
                ("second", "another")
            ]
        );
        assert!(plan[1].selector.approved_tool_digest.is_none());

        let mut vault = row("vault", "owner");
        vault["applyApiKeyToTools"] = json!(true);
        vault["vaultVariables"] = json!({"JAIT_API_KEY":"fixture-key"});
        let header = json!({"auth_type":"api_key","api_key":"${JAIT_API_KEY}",
                            "var_name":"X-API-Key","location":"header"});
        vault["callTemplate"]["auth"] = header.clone();
        vault["callTemplate"]["auth_tools"] = header;
        assert!(Selector::saved_public(&vault).is_some());
        let mut local_vault = vault.clone();
        local_vault["callTemplate"]["url"] = json!("http://127.0.0.1:19876/manual");
        assert!(Selector::saved_public(&local_vault).is_none());
        vault.as_object_mut().unwrap().remove("approvedToolDigest");
        let selector = Selector::saved_public(&vault).unwrap();
        assert!(selector.approved_tool_digest.is_none());
        assert_eq!(
            selector.select(&json!({"manuals":[vault.clone()]})),
            Some(&vault)
        );
        local_vault
            .as_object_mut()
            .unwrap()
            .remove("approvedToolDigest");
        let local_selector = Selector {
            url: local_vault["callTemplate"]["url"].as_str().unwrap().into(),
            ..selector
        };
        assert!(local_selector.target().is_some());
        assert!(
            local_selector
                .select(&json!({"manuals":[local_vault]}))
                .is_none()
        );

        let mut changed = doc.clone();
        changed["manuals"][1]["ownerId"] = json!("another");
        assert!(plan[0].selector.select(&changed).is_none());
        changed["manuals"][4]["approvedToolDigest"] = json!("a".repeat(64));
        assert!(plan[1].selector.select(&changed).is_none());

        let mut queued = (0..=MAX_PUBLIC_UNAPPROVED)
            .map(|index| {
                let mut pending = row(&format!("pending_{index}"), "owner");
                pending
                    .as_object_mut()
                    .unwrap()
                    .remove("approvedToolDigest");
                pending
            })
            .collect::<Vec<_>>();
        queued.insert(0, vault);
        queued.push(first.clone());
        let plan = planned_reviews(&json!({"manuals":queued}), None).unwrap();
        assert_eq!(plan.len(), MAX_PUBLIC_UNAPPROVED + 1);
        assert_eq!(plan[0].selector.id, "vault");
        assert_eq!(plan[MAX_PUBLIC_UNAPPROVED].selector.id, "first");
        assert!(
            plan[1..MAX_PUBLIC_UNAPPROVED]
                .iter()
                .enumerate()
                .all(|(index, item)| item.selector.id == format!("pending_{index}"))
        );

        for (field, value) in [
            ("approvedToolDigest", Value::Null),
            ("approvedToolDigest", json!("b".repeat(63))),
            ("allowPrivateNetwork", json!(true)),
            ("applyApiKeyToTools", json!(true)),
            ("vaultVariables", json!({"TOKEN":"credential"})),
        ] {
            let mut row = first.clone();
            row[field] = value;
            assert!(Selector::saved_public(&row).is_none(), "{field}");
        }
    }

    #[test]
    fn utcp_intake_configured_public_origin() {
        let row = json!({"id":"fixture", "ownerId":"owner", "name":"Fixture", "vaultVariables":{},
            "approvedToolDigest":"a".repeat(64),
            "callTemplate":{"name":"fixture", "call_template_type":"http", "url":"https://example.org/manual"}});
        let tool = |url| {
            json!({"name":"fixture.ping", "description":"Ping", "inputs":{"type":"object","properties":{}},
            "tool_call_template":{"name":"fixture", "call_template_type":"http", "http_method":"GET", "url":url}})
        };
        let activate = |descriptors: &[Value]| {
            let selector = Selector::saved_public(&row).unwrap();
            let url = url::Url::parse(&selector.url).unwrap();
            ActiveManual::activate(
                Path::new("."),
                selector,
                Target::Public,
                url,
                &row,
                descriptors,
                None,
            )
        };
        let ping = tool("https://example.org/ping");
        let Some(ListingOutcome::Active { manual, tools }) = activate(std::slice::from_ref(&ping))
        else {
            panic!("expected a same-origin tool");
        };
        assert_eq!(manual.owner(), "owner");
        assert_eq!(tools[0].name(), "utcp.fixture.ping");
        for url in [
            "https://other.example.org/ping",
            "https://example.org:8443/ping",
            "http://example.org/ping",
            "https://127.0.0.1/ping",
            "https://example.org/manual",
        ] {
            let mut echo = tool(url);
            echo["name"] = json!("fixture.echo");
            assert!(activate(&[ping.clone(), echo]).is_none(), "{url}");
        }
    }

    #[test]
    fn utcp_intake_vault_selector() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/utcp-list.json")).unwrap();
        let row = &fixture["manuals"][2];
        let check = VaultCheck {
            owner_id: "owner".into(),
            id: "header".into(),
            url: row["callTemplate"]["url"].as_str().unwrap().into(),
        };
        assert_eq!(check.select(&fixture), Some(row));
        assert!(check.select(&json!({"manuals":[row,row]})).is_none());
        for (path, value) in [
            ("/enabled", json!(false)),
            ("/ownerId", json!("other")),
            ("/callTemplate/url", json!("https://example.org/other")),
            ("/callTemplate/auth/api_key", json!("literal")),
        ] {
            let mut changed = row.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(check.select(&json!({"manuals":[changed]})).is_none());
        }
    }

    #[test]
    fn utcp_intake_local_selector() {
        let local_batch = |count| {
            let manuals = (0..count)
                .map(|index| {
                    json!({
                        "ownerId": "owner",
                        "id": format!("manual_{index}"),
                        "url": "http://127.0.0.1:19876/manual"
                    })
                })
                .collect::<Vec<_>>();
            json!({"manuals": manuals}).to_string()
        };
        assert_eq!(selections(&local_batch(8)).map(|rows| rows.len()), Some(8));
        assert!(selections(&local_batch(9)).is_none());

        let mut selector = Selector {
            owner_id: "owner".into(),
            approved_tool_digest: None,
            id: "plain".into(),
            url: "http://127.0.0.1:19876/manual".into(),
        };
        let doc = json!({"manuals":[{
            "ownerId":"owner", "id":"plain", "name":"plain", "vaultVariables":{},
            "callTemplate":{"name":"plain","call_template_type":"http","url":selector.url}
        }]});
        assert!(selector.target().is_some());
        assert!(selector.select(&doc).is_some());
        for (field, value) in [
            ("enabled", json!(false)),
            ("ownerId", json!("other")),
            ("approvedToolDigest", json!("saved")),
            ("allowPrivateNetwork", json!(true)),
            ("vaultVariables", json!({"TOKEN":"key"})),
            ("applyApiKeyToTools", json!(true)),
        ] {
            let mut changed = doc.clone();
            changed["manuals"][0][field] = value;
            assert!(selector.select(&changed).is_none());
        }
        let mut input = json!({"ownerId":"owner","id":"plain","url":selector.url});
        for invalid in [
            json!(null),
            json!("A".repeat(64)),
            json!("g".repeat(64)),
            json!("a".repeat(63)),
            json!("a".repeat(65)),
        ] {
            input["approvedToolDigest"] = invalid;
            assert!(serde_json::from_value::<Selector>(input.clone()).is_err());
        }
        input["approvedToolDigest"] = json!("a".repeat(64));
        let pinned: Selector = serde_json::from_value(input).unwrap();
        assert!(pinned.select(&doc).is_none());
        let mut approved = doc.clone();
        approved["manuals"][0]["approvedToolDigest"] = json!("a".repeat(64));
        assert!(pinned.select(&approved).is_some());
        assert!(selector.select(&approved).is_none());
        approved["manuals"][0]["approvedToolDigest"] = json!("b".repeat(64));
        assert!(pinned.select(&approved).is_none());
        for url in [
            "http://localhost:19876/manual",
            "http://127.0.0.1:80/manual",
            "http://127.0.0.1:19876/manual?key=x",
            "http://user@127.0.0.1:19876/manual",
            "http://example.org:19876/manual",
            "http://127.0.0.2:19876/manual",
        ] {
            selector.url = url.into();
            assert!(selector.target().is_none());
        }
    }
}
