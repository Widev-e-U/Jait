//! Differential contract against the live TypeScript thread router.
//! Requires Bun and the repository source tree; no network or persistent state.
use jait_gateway::services::thread_router::{
    MIN_TURN_SKILL_SCORE, RoutingSkill, match_explicit_skill_invocations, match_skills,
    route_thread, select_turn_skills, turn_skill_shortlist,
};
use serde_json::{Value, json};
use std::{path::Path, process::Command};

const ROUTED_AT: &str = "2026-01-02T03:04:05.000Z";

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn typescript_and_rust_thread_routing_contract() {
    let skills = vec![
        RoutingSkill { id: "debugging".into(), name: "Debugging".into(), description: "Diagnose crashes, errors, and broken behavior.".into() },
        RoutingSkill { id: "review".into(), name: "Code Review".into(), description: "Review code quality, errors, bugs, and maintainability.".into() },
        RoutingSkill { id: "security".into(), name: "Security Audit".into(), description: "Audit code for security errors, bugs, auth, and vulnerabilities.".into() },
        RoutingSkill { id: "deep-research".into(), name: "Deep Research".into(), description: "Compare options and synthesize findings.".into() },
        RoutingSkill { id: "apple-notes".into(), name: "Apple Notes".into(), description: "Create, view, edit, delete, search, move, or export Apple Notes via memo CLI on macOS.".into() },
        RoutingSkill { id: "mail-plugin".into(), name: "Email".into(), description: "inbox archive".into() },
        RoutingSkill { id: "himalaya".into(), name: "Himalaya".into(), description: "mail inbox archive".into() },
        RoutingSkill { id: "email".into(), name: "email".into(), description: "Read email".into() },
        RoutingSkill { id: "calendar".into(), name: "calendar".into(), description: "Manage appointments".into() },
        RoutingSkill { id: "settings".into(), name: "settings".into(), description: "Configure Jait".into() },
        RoutingSkill { id: "omniroute-setup".into(), name: "OmniRoute Setup".into(), description: "Configure Jait model settings".into() },
    ];
    let long = format!("implement and {}", "😀".repeat(145));
    let cases = vec![
        ("hello", vec![], false, None),
        ("Posteingang", vec![], false, None),
        ("Check my inbox for the security audit", vec![], false, None),
        ("Nutze Himalaya für meine E-Mails", vec![], false, None),
        ("Use apple-mail to check my email", vec![], false, None),
        ("/email email inbox archive", vec![], false, None),
        ("Read /email/config.toml", vec![], false, None),
        ("Open Jait settings", vec![], false, None),
        ("Set up OmniRoute in Jait settings", vec![], false, None),
        ("/omniroute-setup open Jait settings", vec![], false, None),
        (
            "Read my inbox and show my calendar",
            vec!["himalaya"],
            false,
            None,
        ),
        ("Debugging Code Review", vec![], false, None),
        (
            "/deep-research diagnose crashes debugging code review errors security audit auth bugs",
            vec![],
            false,
            None,
        ),
        ("diagnose crashes", vec![], false, None),
        ("Search Apple Notes and Deep Research", vec![], false, None),
        ("spec", vec![], false, Some(200)),
        ("fix bug and create feature", vec![], false, Some(199)),
        (
            "/deep-research review this broken security auth error for bugs",
            vec!["missing", "review", "review"],
            false,
            Some(200),
        ),
        (
            "https://example.test/apple-notes notes/apple-notes /CODE-REVIEW",
            vec![],
            false,
            None,
        ),
        (
            "Read notes/service.txt using Jait file tools. Write result.json and verify values from the file.",
            vec![],
            false,
            None,
        ),
        (
            "Search Apple Notes for my meeting notes",
            vec![],
            false,
            None,
        ),
        (
            "implement\n1. first\n2. second\n3. third",
            vec![],
            false,
            Some(10),
        ),
        (
            "implement\n1. first\n2. second\n3. third",
            vec![],
            true,
            Some(200),
        ),
        (long.as_str(), vec![], false, Some(301)),
    ];
    let inputs: Vec<Value> = cases
        .iter()
        .map(|(message, pinned, delegation, length)| {
            json!({
                "message": message, "pinned": pinned, "delegation": delegation, "length": length
            })
        })
        .collect();
    let script = r#"
import { routeThread, matchSkills, matchExplicitSkillInvocations, MIN_TURN_SKILL_SCORE,
  turnSkillShortlist, selectRankedTurnSkills } from './packages/gateway/src/services/thread-router.ts';
const { cases, skills, minTurnScore } = JSON.parse(process.argv[1]);
if (minTurnScore !== MIN_TURN_SKILL_SCORE) throw new Error(`MIN_TURN_SKILL_SCORE drift: ts=${MIN_TURN_SKILL_SCORE} rust=${minTurnScore}`);
const result = cases.map(c => {
  const plan = routeThread({ message: c.message, availableSkills: skills, pinnedSkillIds: c.pinned, kind: c.delegation ? 'delegation' : 'delivery' });
  plan.routedAt = '2026-01-02T03:04:05.000Z';
  const inRegistryOrder = ids => skills.filter(skill => ids.includes(skill.id)).map(skill => skill.id);
  const shortlist = turnSkillShortlist(c.message, skills);
  const ranked = selectRankedTurnSkills(shortlist, [...shortlist.candidates].reverse());
  return {
    explicit: matchExplicitSkillInvocations(c.message, skills),
    matched: matchSkills(c.message, skills),
    turn: inRegistryOrder(matchSkills(c.message, skills, MIN_TURN_SKILL_SCORE)),
    shortlist: shortlist.candidates.map(skill => skill.id),
    ranked: inRegistryOrder(ranked),
    plan,
  };
});
console.log(JSON.stringify(result));
"#;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let output = Command::new("bun")
        .current_dir(root)
        .args([
            "-e",
            script,
            &json!({"cases": inputs, "skills": skills, "minTurnScore": MIN_TURN_SKILL_SCORE})
                .to_string(),
        ])
        .output()
        .expect("Bun is required for the TypeScript router contract");
    assert!(
        output.status.success(),
        "TypeScript oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Vec<Value> =
        serde_json::from_slice(&output.stdout).expect("TypeScript oracle must return JSON");
    assert_eq!(expected.len(), cases.len());
    for (index, (message, pinned, delegation, _length)) in cases.iter().enumerate() {
        let pinned: Vec<String> = pinned.iter().map(|s| (*s).to_owned()).collect();
        let plan = route_thread(message, &skills, &pinned, *delegation, ROUTED_AT.into());
        let shortlist = turn_skill_shortlist(message, &skills);
        let ranked: Vec<_> = shortlist.iter().rev().cloned().collect();
        let actual = json!({
            "explicit": match_explicit_skill_invocations(message, &skills),
            "matched": match_skills(message, &skills),
            "turn": select_turn_skills(message, &skills, None),
            "shortlist": shortlist,
            "ranked": select_turn_skills(message, &skills, Some(&ranked)),
            "plan": plan,
        });
        assert_eq!(
            actual, expected[index],
            "router mismatch for case {index}: {message:?}"
        );
    }
}
