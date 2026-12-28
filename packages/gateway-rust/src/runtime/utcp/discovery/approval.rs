//! Offline review checks a candidate snapshot and reconnect. No writes or execution.
use super::batch::OfflineManual;
use super::{Discovery, Review, descriptors, digest, plain_template};
use crate::security::consent_manager::{ConsentDecision, DecisionVia};
use crate::tools::registry::ToolRegistry;
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
enum Stop {
    Unavailable,
    Denied,
    Changed,
}

#[derive(Debug, PartialEq)]
struct Approval<'a> {
    original: &'a Value,
    digest: String,
}

impl Approval<'_> {
    fn reconnect<'a>(
        &self,
        saved: &'a Value,
        owner: &str,
        registry: &'a mut ToolRegistry<()>,
        load: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Result<OfflineManual<'a>, Review> {
        let mut expected = self.original.clone();
        expected["approvedToolDigest"] = json!(self.digest);
        if serde_json::to_vec(saved).map_err(|_| Review::Invalid)?
            != serde_json::to_vec(&expected).map_err(|_| Review::Invalid)?
        {
            return Err(Review::Stale);
        }
        let mut slot = Discovery::new(saved).ok_or(Review::Invalid)?;
        let attempt = slot.begin(owner).ok_or(Review::Stale)?;
        let body = load().ok_or(Review::Invalid)?;
        OfflineManual::activate(slot, attempt, &body, registry)
    }

    fn candidate(
        &self,
        current: &Value,
        mut stored: Vec<Value>,
        cancelled: bool,
    ) -> Option<Vec<Value>> {
        if cancelled || !std::ptr::eq(current, self.original) {
            return None;
        }
        let mut matches = stored.iter_mut().filter(|row| row["id"] == current["id"]);
        let row = matches.next()?;
        if matches.next().is_some()
            || serde_json::to_vec(row).ok()? != serde_json::to_vec(current).ok()?
        {
            return None;
        }
        row["approvedToolDigest"] = json!(self.digest);
        Some(stored)
    }
}

impl Discovery<'_> {
    fn pending_preview(&self, body: &[u8]) -> Option<Value> {
        let id = self.config["id"].as_str()?;
        let definitions = descriptors(
            body,
            !plain_template(&self.config["callTemplate"], false),
            id,
            None,
            None,
        )
        .ok()?;
        let hash = digest(&definitions)?;
        if self.config["approvedToolDigest"].as_str() == Some(&hash) {
            return None;
        }
        Some(json!({"manualId":id, "digest":hash, "definitions":definitions}))
    }

    // The slot and its immutable configuration stay borrowed across both loads.
    fn review_for_storage(
        &self,
        owner: &str,
        mut load: impl FnMut() -> Vec<u8>,
        consent: impl FnOnce(&Value) -> ConsentDecision,
        cancelled: impl Fn() -> bool,
    ) -> Result<Approval<'_>, Stop> {
        if self.config["ownerId"] != owner || self.current.is_some() || cancelled() {
            return Err(Stop::Unavailable);
        }
        let preview = self.pending_preview(&load()).ok_or(Stop::Unavailable)?;
        let decision = consent(&preview);
        if !decision.approved
            || !matches!(
                decision.decided_via,
                DecisionVia::Click | DecisionVia::Voice
            )
            || cancelled()
        {
            return Err(Stop::Denied);
        }
        let current = self.pending_preview(&load()).ok_or(Stop::Changed)?;
        if cancelled() || current["digest"] != preview["digest"] {
            return Err(Stop::Changed);
        }
        Ok(Approval {
            original: self.config,
            digest: current["digest"].as_str().ok_or(Stop::Changed)?.to_owned(),
        })
    }
}

#[test]
fn utcp_intake_explicit_review() {
    use std::cell::Cell;
    let config = json!({"id":"fixture","ownerId":"owner","name":"fixture","vaultVariables":{},
        "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/ping"}});
    let slot = Discovery::new(&config).unwrap();
    let mut body: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/utcp-collision.json"
    ))
    .unwrap();
    body["tools"].as_array_mut().unwrap().truncate(1);
    body.as_object_mut().unwrap().remove("digest");
    let expected = "79fd15110c7997b4f1d13e721bc13e8e39c3ff82449ac2d0372e78edaa0b1be8";
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-review.json")).unwrap();
    assert_eq!(
        slot.review_for_storage("other", || panic!(), |_| panic!(), || false),
        Err(Stop::Unavailable)
    );
    for case in cases {
        let cancelled = Cell::new(false);
        let mut loads = 0;
        let result = slot.review_for_storage(
            "owner",
            || {
                loads += 1;
                let mut fresh = body.clone();
                if loads == 2 {
                    if case["case"] == "cancel-reload" {
                        cancelled.set(true);
                    }
                    if case["case"] == "changed" {
                        fresh["tools"][0]["description"] = json!("changed");
                    }
                }
                serde_json::to_vec(&fresh).unwrap()
            },
            |preview| {
                assert_eq!(
                    preview,
                    &json!({"manualId":"fixture","digest":expected,"definitions":body["tools"]})
                );
                if case["case"] == "cancel" {
                    cancelled.set(true);
                }
                serde_json::from_value(
                    json!({"approved":case["approved"], "decidedVia":case["via"],
                "actionId":"review","requestId":"fixture","decidedAt":"2026-12-27T00:00:00Z"}),
                )
                .unwrap()
            },
            || cancelled.get(),
        );
        assert_eq!(case["loads"], loads);
        if let Ok(approval) = &result {
            let other = json!({"id":"other","ownerId":"another"});
            let rows = vec![other.clone(), config.clone()];
            assert!(
                approval
                    .candidate(&config.clone(), rows.clone(), false)
                    .is_none()
            );
            assert!(approval.candidate(&config, rows.clone(), true).is_none());
            let mut reordered = config.clone();
            let id = reordered
                .as_object_mut()
                .unwrap()
                .shift_remove("id")
                .unwrap();
            reordered["id"] = id;
            let mut changed = config.clone();
            changed["ownerId"] = json!("another");
            for stale in [
                vec![],
                vec![changed],
                vec![reordered],
                vec![config.clone(), config.clone()],
            ] {
                assert!(approval.candidate(&config, stale, false).is_none());
            }
            let mut reviewed = config.clone();
            reviewed["approvedToolDigest"] = json!(expected);
            let snapshot = approval.candidate(&config, rows, false).unwrap();
            assert_eq!(snapshot[0], other);
            let saved = &snapshot[1];
            use std::rc::Rc;
            let mut registry = ToolRegistry::new(Rc::new(|| "id".into()));
            assert_eq!(
                approval
                    .reconnect(saved, "other", &mut registry, || panic!())
                    .err(),
                Some(Review::Stale)
            );
            assert_eq!(
                approval
                    .reconnect(&config, "owner", &mut registry, || panic!())
                    .err(),
                Some(Review::Stale)
            );
            assert_eq!(
                approval
                    .reconnect(saved, "owner", &mut registry, || None)
                    .err(),
                Some(Review::Invalid)
            );
            let mut pending = body.clone();
            pending["tools"][0]["description"] = json!("changed");
            assert_eq!(
                approval
                    .reconnect(saved, "owner", &mut registry, || serde_json::to_vec(
                        &pending
                    )
                    .ok())
                    .err(),
                Some(Review::NeedsReview)
            );
            assert!(registry.list_names().is_empty());
            let name = "utcp.fixture.ping";
            let mut occupied = ToolRegistry::new(Rc::new(|| "id".into()));
            occupied.register(json!({"name":name}), Rc::new(|_, _, _| panic!()));
            let original = occupied.get(name).unwrap();
            assert_eq!(
                approval
                    .reconnect(saved, "owner", &mut occupied, || serde_json::to_vec(&body)
                        .ok())
                    .err(),
                Some(Review::Invalid)
            );
            assert!(Rc::ptr_eq(&original, &occupied.get(name).unwrap()));
            assert_eq!(saved, &reviewed);
            for (replace, remove) in [(false, true), (false, false), (true, true), (true, false)] {
                let mut manual = approval
                    .reconnect(saved, "owner", &mut registry, || {
                        serde_json::to_vec(&body).ok()
                    })
                    .unwrap();
                assert_eq!(manual.count(), 1);
                let installed = manual.registry.get(name).unwrap();
                assert!(manual.remove("other").is_none());
                assert!(Rc::ptr_eq(&installed, &manual.registry.get(name).unwrap()));
                let replacement = replace.then(|| {
                    manual
                        .registry
                        .register(json!({"name":name}), Rc::new(|_, _, _| panic!()));
                    manual.registry.get(name).unwrap()
                });
                if remove {
                    manual.remove("owner").unwrap();
                    assert_eq!(manual.count(), 0);
                    assert_eq!(manual.registry.has(name), replace);
                }
                drop(manual);
                if let Some(expected) = replacement {
                    assert!(Rc::ptr_eq(&expected, &registry.get(name).unwrap()));
                    registry.unregister(name);
                }
                assert!(registry.list_names().is_empty());
            }
        }
        let result = result.map(|approval| approval.digest);
        assert_eq!(
            result,
            match case["result"].as_str().unwrap() {
                "denied" => Err(Stop::Denied),
                "changed" => Err(Stop::Changed),
                "storage" => Ok(expected.to_owned()),
                _ => panic!("unknown case"),
            },
            "{case}"
        );
    }
}
