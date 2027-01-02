//! Pure native routing policy. Recommendations carry no execution authority.
//! Data tables retain reference wording; time is supplied by the session owner.
mod core_skills;
pub(crate) mod personal_recall;
#[cfg(test)]
pub(crate) use self::core_skills::ids as core_skill_ids;

use self::core_skills::{Policy, Priority};
pub(crate) use self::core_skills::{
    has_personal_topic, is_core as is_core_skill, topics as core_skill_topics,
};
use crate::text::js_trim;
use regress::Regex;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::{collections::HashSet, sync::LazyLock};

#[derive(Clone, Debug, Deserialize)]
struct Signal {
    intent: String,
    pattern: String,
    weight: f64,
}
#[derive(Deserialize)]
struct Data {
    signals: Vec<Signal>,
    generic: HashSet<String>,
}
static DATA: LazyLock<Data> = LazyLock::new(|| {
    serde_json::from_str(include_str!("thread-router-data.json")).expect("static routing data")
});
static SIGNALS: LazyLock<Vec<Regex>> =
    LazyLock::new(|| DATA.signals.iter().map(|s| re(&s.pattern, "i")).collect());
fn re(pattern: &str, flags: &str) -> Regex {
    Regex::with_flags(pattern, flags).expect("static router pattern")
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoutingSkill {
    pub id: String,
    pub name: String,
    pub description: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingPlan {
    pub intent: String,
    pub reason: String,
    pub suggested_skill_ids: Vec<String>,
    pub topology: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtasks: Option<Vec<String>>,
    pub routed_at: String,
}
/// Ties retain signal insertion order, including the coding/planning `spec` tie.
pub fn classify_intent(message: &str) -> (String, f64) {
    let mut best = "general";
    let mut best_score = 0.0_f64;
    let mut total = 0.0_f64;
    for (signal, regex) in DATA.signals.iter().zip(SIGNALS.iter()) {
        let score = regex.find_iter(message).count() as f64 * signal.weight;
        total += score;
        if score > best_score {
            best_score = score;
            best = &signal.intent;
        }
    }
    (
        best.into(),
        if total == 0.0 {
            0.3
        } else {
            (best_score / total.max(1.0)).min(1.0)
        },
    )
}
fn skill_slug(value: &str) -> String {
    let lower = value.to_lowercase();
    let value = js_trim(&lower);
    let mut out = String::with_capacity(value.len());
    let mut in_sep = false;
    for c in value.chars() {
        if c == '_' || c.is_whitespace() || c == '\u{feff}' {
            if !in_sep {
                out.push('-');
                in_sep = true;
            }
        } else {
            in_sep = false;
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
                out.push(c);
            }
        }
    }
    out
}

fn explicit_skill_tokens(message: &str) -> HashSet<String> {
    if !message.contains('/') {
        return HashSet::new();
    }
    static TOKENS: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?:^|\s)/([a-z0-9][a-z0-9-]*)(?![a-z0-9_/\\-]|\.\w)", "i"));
    TOKENS
        .find_iter(message)
        .filter_map(|m| m.group(1).map(|r| message[r].to_lowercase()))
        .collect()
}

pub fn match_explicit_skill_invocations(message: &str, skills: &[RoutingSkill]) -> Vec<String> {
    skill_requests(message, skills).0
}

// Only installed matches can load. Remember unavailable requests as well to
// avoid silently changing the user's choice of integration.
fn skill_requests(message: &str, skills: &[RoutingSkill]) -> (Vec<String>, HashSet<String>) {
    let tokens = explicit_skill_tokens(message);
    let mut requested: HashSet<_> = core_skills::requested(message).collect();
    if tokens.is_empty() && requested.is_empty() {
        return (Vec::new(), requested);
    }
    let aliases: HashSet<_> = tokens
        .iter()
        .filter(|id| !core_skills::reserved(id))
        .map(String::as_str)
        .collect();
    let explicit: Vec<_> = skills
        .iter()
        .filter(|s| {
            requested.contains(&s.id)
                || tokens.contains(&s.id)
                || aliases.contains(skill_slug(&s.id).as_str())
                || aliases.contains(skill_slug(&s.name).as_str())
        })
        .map(|s| s.id.clone())
        .collect();
    requested.extend(tokens);
    requested.extend(explicit.iter().cloned());
    (explicit, requested)
}

/// Precomputed routing tokens avoid re-tokenizing every installed skill.
#[derive(Clone, Debug)]
pub(crate) struct PrecomputedRoutingSkill {
    pub id: String,
    id_lower: String,
    id_slug: String,
    name_slug: String,
    words: HashSet<String>,
}

impl PrecomputedRoutingSkill {
    pub(crate) fn from_skill(id: &str, name: &str, description: &str) -> Self {
        let mut words = skill_words(name);
        words.extend(skill_words(description));
        Self {
            id: id.to_owned(),
            id_lower: id.to_lowercase(),
            id_slug: skill_slug(id),
            name_slug: skill_slug(name),
            words,
        }
    }
}

fn cleaned_message(message: &str) -> Cow<'_, str> {
    if !message.contains('/') && !message.contains('\\') && !message.contains('.') {
        return Cow::Borrowed(message);
    }
    static PATHS: LazyLock<Regex> =
        LazyLock::new(|| re(r"\S*[/\\]\S+|\b\S+\.(?:txt|json|jsonl|ts|js|mjs|md)\b", ""));
    without_matches(message, &PATHS)
}

fn without_matches<'a>(message: &'a str, pattern: &Regex) -> Cow<'a, str> {
    let mut matches = pattern.find_iter(message).peekable();
    if matches.peek().is_none() {
        return Cow::Borrowed(message);
    }
    let mut clean = String::with_capacity(message.len());
    let mut end = 0;
    for m in matches {
        clean.push_str(&message[end..m.start()]);
        clean.push(' ');
        end = m.end();
    }
    clean.push_str(&message[end..]);
    Cow::Owned(clean)
}

/// O(words) check whether any enabled skill can match explicitly or via shortlist.
pub(crate) fn precomputed_may_match_any<'a>(
    message: &str,
    skills: impl Iterator<Item = &'a PrecomputedRoutingSkill> + Clone,
) -> bool {
    if personal_recall::needs_personal_sources(message) {
        return skills
            .clone()
            .any(|skill| personal_recall::is_source(&skill.id));
    }
    let tokens = explicit_skill_tokens(message);
    if !tokens.is_empty() {
        for skill in skills.clone() {
            if tokens.contains(&skill.id_lower)
                || tokens.contains(&skill.id_slug)
                || tokens.contains(&skill.name_slug)
            {
                return true;
            }
        }
    }
    let clean = cleaned_message(message);
    // A cached word hit only keeps a candidate in play. The separate
    // privacy check and final selection still examine the whole request.
    let words = skill_words(&clean);
    if !words.is_empty() && skills.clone().any(|skill| !words.is_disjoint(&skill.words)) {
        return true;
    }
    // Domain cues can be absent from the English skill names and descriptions.
    (skills.clone().any(|s| s.id == "floorplan") && core_skills::requests_map(&clean))
        || core_skill_topics(&clean).any(|id| skills.clone().any(|s| s.id == id))
        || core_skills::requested(message).any(|id| skills.clone().any(|s| s.id == id))
}
fn skill_words(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && !(bytes[i].is_ascii_lowercase() || bytes[i].is_ascii_digit()) {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_lowercase() || bytes[i].is_ascii_digit()) {
            i += 1;
        }
        if i > start {
            let mut word = &lower[start..i];
            if word.len() > 4 && word.ends_with('s') {
                word = &word[..word.len() - 1];
            }
            if word.len() > 2 && !DATA.generic.contains(word) {
                out.insert(word.to_owned());
            }
        }
    }
    out
}
/// Minimum keyword score for routing recommendations.
pub const MIN_AUTO_SKILL_SCORE: usize = 2;
/// Stricter keyword score for loading a skill into a chat turn when System One is unavailable.
pub const MIN_TURN_SKILL_SCORE: usize = 4;
/// System One relevance a candidate skill needs before it is loaded into a chat turn.
pub const TURN_SKILL_MIN_RELEVANCE: f64 = 0.7;
/// Most keyword/System One selected skills loaded into one chat turn (explicit `/skill-id` is extra).
pub const TURN_SKILL_MAX: usize = 2;

pub fn match_skills(message: &str, skills: &[RoutingSkill]) -> Vec<String> {
    match_skills_with_min(message, skills, MIN_AUTO_SKILL_SCORE)
}

// This workflow changes the stopping rules for a whole task. Require user opt-in.
const GOAL_WORKFLOW: &str = "goal-driven-work";

/// Give the ranker native candidates first, before its input budget is applied.
pub fn turn_skill_shortlist(message: &str, skills: &[RoutingSkill]) -> Vec<String> {
    if personal_recall::needs_personal_sources(message) {
        return personal_sources(skills);
    }
    let (explicit, chosen) = skill_requests(message, skills);
    let clean = cleaned_message(message);
    let words = skill_words(&clean);
    let policy = Policy::new(&clean, &chosen, false);
    let mut ids = Vec::new();
    for skill in skills {
        if skill.id == GOAL_WORKFLOW || explicit.contains(&skill.id) {
            continue;
        }
        let priority = policy.priority(skill);
        match priority {
            Priority::Excluded => continue,
            Priority::Native => (),
            Priority::Ordinary => {
                if !skill_words(&skill.name).iter().any(|w| words.contains(w))
                    && !skill_words(&skill.description)
                        .iter()
                        .any(|w| words.contains(w))
                {
                    continue;
                }
            }
        }
        ids.push((priority, skill.id.clone()));
    }
    ids.sort_by_key(|(priority, _)| *priority);
    ids.into_iter().map(|(_, id)| id).collect()
}

/// Skills to load for a chat turn. `system_one_ranked` is `None` when System One is not
/// configured (strict keyword score), otherwise the shortlist after System One relevance
/// filtering in rank order. Explicit `/skill-id` invocations are retained in both modes.
/// The result follows the installed skill order.
pub fn select_turn_skills(
    message: &str,
    skills: &[RoutingSkill],
    system_one_ranked: Option<&[String]>,
) -> Vec<String> {
    if personal_recall::needs_personal_sources(message) {
        return personal_sources(skills);
    }
    let chosen = match system_one_ranked {
        Some(ranked) => {
            let (mut explicit, chosen) = skill_requests(message, skills);
            let policy = Policy::new(&cleaned_message(message), &chosen, false);
            let mut verified: Vec<_> = ranked
                .iter()
                .filter(|id| id.as_str() != GOAL_WORKFLOW && !explicit.contains(id))
                .filter_map(|id| skills.iter().find(|skill| skill.id == *id))
                .map(|skill| (policy.priority(skill), &skill.id))
                .filter(|(priority, _)| *priority != Priority::Excluded)
                .collect();
            verified.sort_by_key(|(priority, _)| *priority);
            explicit.extend(
                verified
                    .into_iter()
                    .take(TURN_SKILL_MAX)
                    .map(|(_, id)| id.clone()),
            );
            explicit
        }
        None => match_skills_with_min(message, skills, MIN_TURN_SKILL_SCORE),
    };
    skills
        .iter()
        .filter(|skill| chosen.contains(&skill.id))
        .map(|skill| skill.id.clone())
        .collect()
}

pub fn match_skills_with_min(
    message: &str,
    skills: &[RoutingSkill],
    min_score: usize,
) -> Vec<String> {
    match_with_pins(message, skills, min_score, &[])
}

fn personal_sources(skills: &[RoutingSkill]) -> Vec<String> {
    skills
        .iter()
        .filter(|skill| personal_recall::is_source(&skill.id))
        .map(|skill| skill.id.clone())
        .collect()
}

fn match_with_pins(
    message: &str,
    skills: &[RoutingSkill],
    min_score: usize,
    pinned: &[String],
) -> Vec<String> {
    if personal_recall::needs_personal_sources(message) {
        return personal_sources(skills);
    }
    let (mut explicit, mut chosen) = skill_requests(message, skills);
    chosen.extend(pinned.iter().cloned());
    let clean = cleaned_message(message);
    let words = skill_words(&clean);
    let policy = Policy::new(&clean, &chosen, true);
    let mut scored = Vec::new();
    for skill in skills {
        if skill.id == GOAL_WORKFLOW || explicit.contains(&skill.id) {
            continue;
        }
        match policy.priority(skill) {
            Priority::Excluded => continue,
            Priority::Native => {
                scored.push((skill.id.clone(), usize::MAX));
                continue;
            }
            Priority::Ordinary => (),
        }
        let names = skill_words(&skill.name);
        let descriptions = skill_words(&skill.description);
        let score = descriptions
            .intersection(&words)
            .filter(|w| !names.contains(*w))
            .count()
            + 2 * names.intersection(&words).count();
        if score >= min_score {
            scored.push((skill.id.clone(), score));
        }
    }
    scored.sort_by_key(|skill| std::cmp::Reverse(skill.1));
    explicit.extend(scored.into_iter().take(TURN_SKILL_MAX).map(|s| s.0));
    explicit
}
fn topology(message: &str, intent: &str) -> (String, Option<Vec<String>>) {
    static LIST: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*(?:\d+[.)]\s|-\s|\*\s|•\s)", ""));
    static CONJUNCTION: LazyLock<Regex> =
        LazyLock::new(|| re(r"\b(and|also|plus|additionally)\b", "i"));
    let items: Vec<String> = message
        .split('\n')
        .filter_map(|line| {
            LIST.find(line)
                .map(|m| js_trim(&line[m.end()..]).to_owned())
        })
        .collect();
    if items.len() >= 3 && matches!(intent, "coding" | "planning") {
        return ("delegated".into(), Some(items));
    }
    if intent == "coding"
        && message.encode_utf16().count() > 300
        && CONJUNCTION.find(message).is_some()
    {
        return ("delegated".into(), None);
    }
    ("single".into(), None)
}
/// `routed_at` must be the owner's ISO wall-clock sample. Repository strategy is
/// intentionally unused in the reference. This function performs no effects.
pub fn route_thread(
    message: &str,
    skills: &[RoutingSkill],
    pinned: &[String],
    delegation: bool,
    routed_at: String,
) -> RoutingPlan {
    let (intent, _) = classify_intent(message);
    let mut ids = Vec::new();
    for id in pinned {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    let pinned_ids = ids.clone();
    ids.extend(
        match_with_pins(message, skills, MIN_AUTO_SKILL_SCORE, pinned)
            .into_iter()
            .filter(|id| !pinned_ids.contains(id)),
    );
    let (topology, subtasks) = if delegation {
        ("single".into(), None)
    } else {
        topology(message, &intent)
    };
    let label = match intent.as_str() {
        "coding" => "code implementation",
        "debugging" => "debugging/troubleshooting",
        "research" => "research/investigation",
        "review" => "code review/assessment",
        "planning" => "planning/architecture",
        "devops" => "DevOps/infrastructure",
        "data" => "data processing",
        _ => "general task",
    };
    let mut reason = format!("Classified as {label}.");
    let names: Vec<&str> = ids
        .iter()
        .filter_map(|id| skills.iter().find(|s| &s.id == id))
        .map(|s| s.name.as_str())
        .filter(|s| !s.is_empty())
        .take(3)
        .collect();
    if !names.is_empty() {
        reason.push_str(&format!(" Auto-activated skills: {}.", names.join(", ")));
    }
    if topology == "delegated" {
        reason.push_str(" Task has separable subtasks — helper threads recommended.");
    }
    RoutingPlan {
        intent,
        reason,
        suggested_skill_ids: ids,
        topology,
        subtasks,
        routed_at,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn skill(id: &str, name: &str, description: &str) -> RoutingSkill {
        RoutingSkill {
            id: id.into(),
            name: name.into(),
            description: description.into(),
        }
    }
    #[test]
    fn native_workflows_match_shared_examples_including_warm_cache() {
        use crate::execution::process_runner::ProcessCancellation;
        use crate::integrations::skills::{SkillSource, scan_skill_dir};
        #[derive(Deserialize)]
        struct Example {
            message: String,
            expected: Vec<String>,
        }
        let examples: Vec<Example> = serde_json::from_str(include_str!(
            "../../../../tests/contract/core-skill-routing.json"
        ))
        .unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("gateway/skills");
        let mut skills: Vec<_> =
            scan_skill_dir(&path, SkillSource::Bundled, &ProcessCancellation::default())
                .unwrap()
                .into_iter()
                .filter(|s| core_skills::is_core(&s.id))
                .map(|s| skill(&s.id, &s.name, &s.description))
                .collect();
        // Every routing rule needs its own bundled workflow, including new ones.
        let mut installed: Vec<_> = skills.iter().map(|skill| skill.id.as_str()).collect();
        let mut expected: Vec<_> = core_skills::ids().collect();
        installed.sort_unstable();
        expected.sort_unstable();
        assert_eq!(installed, expected);
        for skill in &skills {
            assert_eq!(skill.id, skill.name);
        }
        for id in [
            "himalaya",
            "gog",
            "agent-browser",
            "session-logs",
            "agent-manager",
        ] {
            skills.push(skill(id, id, ""));
        }
        let cached: Vec<_> = skills
            .iter()
            .map(|s| PrecomputedRoutingSkill::from_skill(&s.id, &s.name, &s.description))
            .collect();
        for Example {
            message,
            mut expected,
        } in examples
        {
            expected.sort();
            assert_eq!(
                has_personal_topic(&message),
                core_skill_topics(&message).any(personal_recall::is_source),
                "private topic check for {message}"
            );
            if !expected.is_empty() {
                assert!(
                    precomputed_may_match_any(&message, cached.iter()),
                    "{message}"
                );
            }
            let mut ranked = turn_skill_shortlist(&message, &skills);
            ranked.reverse();
            for mut actual in [
                match_skills(&message, &skills),
                select_turn_skills(&message, &skills, None),
                select_turn_skills(&message, &skills, Some(&ranked)),
            ] {
                actual.sort();
                assert_eq!(actual, expected, "{message}");
            }
        }
    }

    #[test]
    fn native_workflows_respect_explicit_choices_and_missing_access() {
        let skills = [
            skill("himalaya", "Himalaya", "mail inbox archive reply compose"),
            skill("email", "email", "inbox"),
            skill("calendar", "calendar", "calendar"),
        ];
        let message = "Check my mail inbox, archive, reply and compose";
        let external = &skills[..1];
        assert!(match_skills(message, external).is_empty());
        assert!(turn_skill_shortlist(message, external).is_empty());
        assert!(select_turn_skills(message, external, Some(&["himalaya".into()])).is_empty());
        let plan = route_thread(
            "Read my inbox and show my calendar",
            &skills,
            &["himalaya".into()],
            false,
            "now".into(),
        );
        assert_eq!(plan.suggested_skill_ids, ["himalaya", "calendar"]);
        let mail = [
            skills[1].clone(),
            skill("other", "Email", ""),
            skill("Email", "Email", ""),
        ];
        assert_eq!(match_explicit_skill_invocations("/EMAIL", &mail), ["email"]);
        let collision = [skills[0].clone(), skill("other", "Himalaya", "")];
        for m in [
            "Nutze Himalaya nicht",
            "Do not use Himalaya",
            "/himalaya.md",
            "/himalaya/config",
        ] {
            assert!(
                match_explicit_skill_invocations(m, &collision).is_empty(),
                "{m}"
            );
        }
        for m in ["/himalaya.", "Use Himalaya"] {
            assert_eq!(
                match_explicit_skill_invocations(m, &collision),
                ["himalaya"]
            );
        }
    }

    #[test]
    fn machine_discovery_routes_access_questions_without_hijacking_coding_tasks() {
        let skills = [skill(
            "machines",
            "machines",
            "SSH Wake-on-LAN computers servers",
        )];
        let cached: Vec<_> = skills
            .iter()
            .map(|s| PrecomputedRoutingSkill::from_skill(&s.id, &s.name, &s.description))
            .collect();
        for question in [
            "Which of my machines can you access over SSH?",
            "Can we activate Wake-on-LAN on all my devices?",
            "Welche Rechner kannst du erreichen?",
            "Mit welchen Geräten bist du verbunden?",
            "Can you see my NAS?",
            "list my servers",
            "how can I access my devices over Tailscale?",
        ] {
            assert_eq!(match_skills(question, &skills), ["machines"], "{question}");
            assert!(
                precomputed_may_match_any(question, cached.iter()),
                "{question}"
            );
            let ranked = turn_skill_shortlist(question, &skills);
            for order in [None, Some(ranked.as_slice())] {
                assert_eq!(
                    select_turn_skills(question, &skills, order),
                    ["machines"],
                    "{question}"
                );
            }
        }
        for question in [
            "Show my dev server logs",
            "List the state machines in this module",
            "Which machine learning model is available?",
            "Show my React server components",
            "Enable my MCP server",
        ] {
            assert!(match_skills(question, &skills).is_empty(), "{question}");
        }
    }

    #[test]
    fn core_command_arguments_do_not_reselect_same_name_plugins() {
        for id in core_skills::ids() {
            let skills = [
                skill(id, id, ""),
                skill("other", &id.to_uppercase(), "inbox archive"),
            ];
            let m = format!("/{id} {id} inbox archive");
            assert_eq!(match_skills(&m, &skills), [id]);
            assert_eq!(select_turn_skills(&m, &skills, None), [id]);
            assert!(turn_skill_shortlist(&m, &skills).is_empty());
            assert_eq!(
                select_turn_skills(&m, &skills, Some(&["other".into()])),
                [id]
            );
            assert_eq!(match_skills(&format!("{m} /other"), &skills), [id, "other"]);
        }
    }

    #[test]
    fn native_workflows_precede_limits_only_after_relevance() {
        let mut skills: Vec<_> = (0..50)
            .map(|i| skill(&format!("report-{i}"), "Changelog Security Report", "inbox"))
            .collect();
        skills.push(skill("email", "email", "inbox"));
        let m = "Check my inbox for the changelog security report";
        let mut shortlist = turn_skill_shortlist(m, &skills);
        assert_eq!(shortlist[0], "email");
        assert_eq!(match_skills(m, &skills), ["email", "report-0"]);
        shortlist.reverse();
        assert_eq!(
            select_turn_skills(m, &skills, Some(&shortlist)),
            ["report-49", "email"]
        );
        assert!(select_turn_skills(m, &skills, Some(&[])).is_empty());
    }

    #[test]
    fn weighted_intent_and_no_signal() {
        assert_eq!(classify_intent("hello"), ("general".into(), 0.3));
        assert_eq!(classify_intent("fix bug and create feature").0, "debugging");
        assert_eq!(classify_intent("spec").0, "planning");
        assert_eq!(classify_intent("éfixé").0, "debugging");
    }
    #[test]
    fn explicit_skills_require_boundary_and_preserve_registry_order() {
        let skills = vec![
            skill("a", "Alpha Skill", ""),
            skill("b", "Beta", ""),
            skill("c", "Gamma", ""),
        ];
        assert_eq!(
            match_explicit_skill_invocations(
                "/b /ALPHA-SKILL https://x/c dir/c\u{feff}/c",
                &skills
            ),
            vec!["a", "b", "c"]
        );
        assert!(match_explicit_skill_invocations("https://x/b dir/b", &skills).is_empty());
    }
    #[test]
    fn generic_words_and_paths_do_not_activate_apps() {
        let skills = vec![
            skill("notes", "Notes", "read write files tasks work"),
            skill("planner", "Planner", "scheduling meeting agendas"),
        ];
        assert!(match_skills("continue unfinished work notes/notes.md", &skills).is_empty());
        assert_eq!(match_skills("scheduling agendas", &skills), vec!["planner"]);
    }
    fn turn_skills() -> Vec<RoutingSkill> {
        vec![
            skill("charts", "Chart Maker", "draw plots"),
            skill("research", "Deep Research", "compare options"),
            skill("pin", "Pin", "pin pin pin"),
        ]
    }
    #[test]
    fn turn_keyword_threshold_is_stricter_than_routing() {
        let skills = turn_skills();
        // One name word scores 2: enough to route, not enough to load into a turn.
        assert_eq!(match_skills("chart", &skills), vec!["charts"]);
        assert!(match_skills_with_min("chart", &skills, MIN_TURN_SKILL_SCORE).is_empty());
        assert!(select_turn_skills("chart", &skills, None).is_empty());
        // Two name words score 4.
        assert_eq!(
            select_turn_skills("chart maker", &skills, None),
            vec!["charts"]
        );
        // Repeated description words never count as extra evidence.
        assert!(select_turn_skills("pin", &skills, None).is_empty());
    }
    #[test]
    fn mapping_the_codebase_requires_a_mapping_request() {
        let skills = [skill(
            "floorplan",
            "Floorplan",
            "how this codebase and project work",
        )];
        let cached = skills
            .each_ref()
            .map(|s| PrecomputedRoutingSkill::from_skill(&s.id, &s.name, &s.description));
        for message in [
            "Fix this codebase",
            "Review the project for performance",
            "Where is the API endpoint?",
            "Map user IDs in this app",
            "Fix the hash map in this repo",
        ] {
            assert!(turn_skill_shortlist(message, &skills).is_empty());
            assert!(select_turn_skills(message, &skills, Some(&["floorplan".into()])).is_empty());
            assert!(match_skills(message, &skills).is_empty());
        }
        for message in [
            "/floorplan",
            "Draw a map of my codebase",
            "Architekturdiagramm",
            "Show how the frontend talks to the backend",
        ] {
            assert!(
                precomputed_may_match_any(message, cached.iter()),
                "{message}"
            );
            assert_eq!(
                select_turn_skills(message, &skills, None),
                ["floorplan"],
                "{message}"
            );
        }
    }

    #[test]
    fn personal_reflection_uses_only_available_sources_even_with_a_ranker() {
        let skills = [
            skill("floorplan", "Floorplan", "map what you know about code"),
            skill("history", "History", "prior chat"),
            skill("memory", "Memory", "durable facts"),
        ];
        let cached: Vec<_> = skills
            .iter()
            .map(|s| PrecomputedRoutingSkill::from_skill(&s.id, &s.name, &s.description))
            .collect();
        for ask in [
            "What do you know about me?",
            "Wie haben sich meine Ziele im letzten Jahr verändert?",
        ] {
            assert!(precomputed_may_match_any(ask, cached.iter()));
            assert_eq!(turn_skill_shortlist(ask, &skills), ["history", "memory"]);
            assert_eq!(
                select_turn_skills(ask, &skills, None),
                ["history", "memory"]
            );
            assert_eq!(
                select_turn_skills(ask, &skills[..2], Some(&["floorplan".into()])),
                ["history"]
            );
            assert!(select_turn_skills(ask, &skills[..1], None).is_empty());
        }
        assert!(
            select_turn_skills("Profile memory usage in this program", &skills, None).is_empty()
        );
    }

    #[test]
    fn memory_in_software_does_not_load_personal_records() {
        let skills = [skill("memory", "Memory", "Search saved memory")];
        for request in [
            "What do you know about the memory module?",
            "Check the memory allocator",
            "Review the in-memory database",
            "Prüfe den Memory-Profiler",
        ] {
            assert!(
                turn_skill_shortlist(request, &skills).is_empty(),
                "{request}"
            );
            assert!(select_turn_skills(request, &skills, None).is_empty());
            assert!(select_turn_skills(request, &skills, Some(&["memory".into()])).is_empty());
        }
        let mixed = "Review the memory module and check my saved memory";
        assert!(has_personal_topic(mixed));
        assert_eq!(select_turn_skills(mixed, &skills, None), ["memory"]);
        assert_eq!(
            select_turn_skills("/memory review the memory module", &skills, None),
            ["memory"]
        );
    }

    #[test]
    fn goal_workflow_requires_explicit_invocation() {
        let skills = [skill(
            GOAL_WORKFLOW,
            "Goal-Driven Work",
            "complete every task",
        )];
        let message = "goal driven work complete every task";
        assert!(turn_skill_shortlist(message, &skills).is_empty());
        assert!(select_turn_skills(message, &skills, None).is_empty());
        assert!(select_turn_skills(message, &skills, Some(&[GOAL_WORKFLOW.into()])).is_empty());
        assert_eq!(
            select_turn_skills("/goal-driven-work", &skills, Some(&[])),
            vec![GOAL_WORKFLOW]
        );
    }

    #[test]
    fn turn_explicit_invocation_always_loads() {
        let skills = turn_skills();
        assert_eq!(
            select_turn_skills("/deep-research hi", &skills, None),
            vec!["research"]
        );
        assert_eq!(
            select_turn_skills("/deep-research hi", &skills, Some(&[])),
            vec!["research"]
        );
    }
    #[test]
    fn turn_shortlist_excludes_explicit_and_unrelated_skills() {
        let skills = turn_skills();
        assert_eq!(
            turn_skill_shortlist("draw a chart", &skills),
            vec!["charts"]
        );
        assert!(turn_skill_shortlist("hello there", &skills).is_empty());
        assert!(turn_skill_shortlist("/charts chart", &skills).is_empty());
    }
    #[test]
    fn turn_system_one_selection_is_bounded_and_registry_ordered() {
        let skills = vec![
            skill("a", "Alpha", ""),
            skill("b", "Beta", ""),
            skill("c", "Gamma", ""),
            skill("d", "Delta", ""),
        ];
        let ranked: Vec<String> = ["c", "a", "b"].map(String::from).into();
        // Top TURN_SKILL_MAX ranked skills load; explicit `/d` is additional.
        assert_eq!(
            select_turn_skills("/d go", &skills, Some(&ranked)),
            vec!["a", "c", "d"]
        );
        // System One rejected everything: nothing loads, and no keyword fallback applies.
        assert!(select_turn_skills("Alpha Beta", &skills, Some(&[])).is_empty());
    }
    #[test]
    fn auto_selection_is_stable_bounded_and_pins_are_first() {
        let skills = vec![
            skill("a", "Alpha", ""),
            skill("b", "Alpha", ""),
            skill("c", "Alpha", ""),
        ];
        let p = route_thread(
            "Alpha",
            &skills,
            &["z".into(), "z".into(), "b".into()],
            false,
            "now".into(),
        );
        assert_eq!(p.suggested_skill_ids, vec!["z", "b", "a"]);
    }
    #[test]
    fn helper_threads_cannot_redelegate() {
        let m = "implement\n1. first\n2. second\n3. third";
        let p = route_thread(m, &[], &[], false, "now".into());
        assert_eq!(p.topology, "delegated");
        assert_eq!(
            p.subtasks,
            Some(vec!["first".into(), "second".into(), "third".into()])
        );
        let p = route_thread(m, &[], &[], true, "now".into());
        assert_eq!(p.topology, "single");
        assert!(p.subtasks.is_none());
    }
    #[test]
    fn utf16_threshold_delegates_long_coding_prompt() {
        let m = format!("implement and {}", "😀".repeat(145));
        let p = route_thread(&m, &[], &[], false, "now".into());
        assert_eq!(p.topology, "delegated");
        let p = route_thread("hello", &[], &[], false, "now".into());
        assert_eq!(p.topology, "single");
    }
}
