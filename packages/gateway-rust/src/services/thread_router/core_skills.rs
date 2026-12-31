//! Shared with the TypeScript gateway. IDs are routing hints only. This module
//! cannot add a disabled skill, authorize a tool, or infer account access.
use super::{HashSet, LazyLock, Regex, RoutingSkill, re, skill_slug};
use serde::Deserialize;

#[derive(Deserialize)]
struct Rules {
    #[serde(deserialize_with = "pattern")]
    request: Regex,
    domains: Vec<Domain>,
}

#[derive(Deserialize)]
struct SelectedMask {
    selected: String,
    #[serde(deserialize_with = "pattern")]
    pattern: Regex,
}

#[derive(Deserialize)]
struct Domain {
    id: String,
    #[serde(deserialize_with = "pattern")]
    topic: Regex,
    #[serde(default, deserialize_with = "optional_pattern")]
    ignore: Option<Regex>,
    #[serde(rename = "ignoreWhen")]
    ignore_when: Option<SelectedMask>,
    #[serde(deserialize_with = "pattern")]
    action: Regex,
    alternatives: Vec<String>,
    shared: Vec<String>,
}

fn pattern<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Regex, D::Error> {
    Ok(re(&String::deserialize(d)?, "i"))
}

fn optional_pattern<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Regex>, D::Error> {
    pattern(d).map(Some)
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../gateway/src/services/core-skill-routing.json"
    ))
    .expect("static core skill rules")
});

impl Domain {
    fn matches_topic(&self, text: &str) -> bool {
        match &self.ignore {
            Some(pattern) => self
                .topic
                .find(&super::without_matches(text, pattern))
                .is_some(),
            None => self.topic.find(text).is_some(),
        }
    }

    fn relevant(&self, clean: &str, chosen: &HashSet<String>) -> bool {
        if let Some(mask) = &self.ignore_when
            && chosen.contains(&mask.selected)
        {
            return self.matches_topic(&super::without_matches(clean, &mask.pattern));
        }
        if self.id == "memory" {
            // Software terminology is not a request for saved facts. Mask
            // just that phrase so "and check my saved memory" still works.
            // has_personal_topic keeps the original text for the privacy gate.
            static SOFTWARE: LazyLock<regex::Regex> = LazyLock::new(|| {
                regex::Regex::new(r"(?i)\b(?:memory[ -](?:modules?|allocators?|buffers?|pools?|profilers?)|in-memory databases?)\b")
                    .expect("software memory terms")
            });
            return self.matches_topic(&SOFTWARE.replace_all(clean, " "));
        }
        self.matches_topic(clean)
    }

    fn alternative(&self, id: &str) -> bool {
        self.alternatives
            .iter()
            .chain(&self.shared)
            .any(|s| s == id)
    }
}

/// A direct request like "Nutze Himalaya" is distinct from mentioning its name.
pub(super) fn requested(message: &str) -> impl Iterator<Item = String> + '_ {
    RULES
        .request
        .find_iter(message)
        .filter_map(move |m| m.group(1).map(|r| message[r].to_lowercase()))
        .filter(|id| RULES.domains.iter().any(|d| d.alternative(id)))
}

#[cfg(test)]
pub(crate) fn ids() -> impl Iterator<Item = &'static str> {
    RULES.domains.iter().map(|d| d.id.as_str())
}

pub(crate) fn is_core(id: &str) -> bool {
    RULES.domains.iter().any(|d| d.id == id)
}

pub(super) fn reserved(id: &str) -> bool {
    RULES
        .domains
        .iter()
        .any(|d| d.id == id || d.alternative(id))
}

/// Reuse the discovery rules, but skip unrelated domains before running
/// their patterns over a potentially large coding request.
pub(crate) fn has_personal_topic(query: &str) -> bool {
    RULES
        .domains
        .iter()
        .any(|domain| super::personal_recall::is_source(&domain.id) && domain.matches_topic(query))
}

/// Offer related workflows in discovery without loading instructions.
pub(crate) fn topics(query: &str) -> impl Iterator<Item = &'static str> + '_ {
    RULES
        .domains
        .iter()
        .filter(move |d| d.matches_topic(query))
        .map(|d| d.id.as_str())
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Priority {
    Native,
    Ordinary,
    Excluded,
}

pub(super) struct Policy {
    // Shared providers (e.g. Google Workspace) remain eligible outside the
    // overlapping domain. A dedicated alternative always requires opt-in.
    active: Vec<&'static Domain>,
    preferred: Vec<&'static str>,
    selected_core: Vec<&'static str>,
    code_map: bool,
}

/// The mapping workflow mentions many common programming terms. Require a
/// request for a diagram or overview, in both cold and cached routing.
pub(super) fn requests_map(clean: &str) -> bool {
    static MAP: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?i)\b(?:floorplan|architectur(?:e|al) (?:overview|diagram|map)|",
            r"(?:map|diagram|visuali[sz]e|overview of|understand|document) (?:of |out )?(?:(?:the|our|my|this|your|entire|whole|current) ){0,3}(?:repo(?:sitory)?|codebase|monorepo|architecture|app|system)|",
            r"(?:codebase|repo(?:sitory)?|monorepo|architecture) (?:map|diagram|overview|blueprint)|",
            r"(?:frontend|front end)\b.{0,40}\b(?:talks?|connects?)\b.{0,40}\b(?:backend|back end)|",
            r"architektur(?:diagramm|übersicht)|codebasis (?:visualisieren|darstellen)|überblick über (?:das|die) (?:repo|codebasis|architektur))\b"
        )).expect("static code map requests")
    });
    MAP.is_match(clean)
}

impl Policy {
    pub(super) fn new(clean: &str, chosen: &HashSet<String>, require_action: bool) -> Self {
        let active: Vec<_> = RULES
            .domains
            .iter()
            .filter(|d| d.relevant(clean, chosen))
            .collect();
        let preferred = active
            .iter()
            .filter(|d| {
                !d.alternatives
                    .iter()
                    .chain(&d.shared)
                    .any(|id| chosen.contains(id))
            })
            .filter(|d| !require_action || d.action.find(clean).is_some())
            .map(|d| d.id.as_str())
            .collect();
        let selected_core = RULES
            .domains
            .iter()
            .filter(|d| chosen.contains(&d.id))
            .map(|d| d.id.as_str())
            .collect();
        Self {
            active,
            preferred,
            selected_core,
            code_map: requests_map(clean),
        }
    }

    pub(super) fn priority(&self, skill: &RoutingSkill) -> Priority {
        let id = skill.id.as_str();
        if id == "floorplan" {
            return if self.code_map {
                Priority::Native
            } else {
                Priority::Excluded
            };
        }
        if self.preferred.contains(&id) {
            Priority::Native
        } else if RULES
            .domains
            .iter()
            .any(|d| d.id == id || d.alternatives.iter().any(|s| s == id))
            || self.active.iter().any(|d| d.shared.iter().any(|s| s == id))
            // Arguments must not reintroduce a plugin with the selected command's name.
            || (!self.selected_core.is_empty()
                && (self.selected_core.contains(&skill_slug(id).as_str())
                    || self.selected_core.contains(&skill_slug(&skill.name).as_str())))
        {
            Priority::Excluded
        } else {
            Priority::Ordinary
        }
    }
}
