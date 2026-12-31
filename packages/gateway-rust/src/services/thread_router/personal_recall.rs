//! Direct questions about the user can choose local workflows without a
//! separate ranking model. This classifies a question, never grants access.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Question {
    Profile,
    Changes,
}

/// Match whole, broad questions only. A quoted example, an identifier, a
/// specific search term or a programming question must keep its literal meaning.
pub(crate) fn detect(message: &str) -> Option<Question> {
    static PROFILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:(?:please|bitte)[, ]+)?(?:how would you describe me|",
            r"tell me about myself|(?:tell me|summari[sz]e) what you know about me|",
            r"what (?:do you (?:already )?(?:know|remember) about me|",
            r"are my (?:personal )?(?:preferences|priorities|habits))|",
            r"wer bin ich|wie w(?:ü|ue)rdest du mich beschreiben|",
            r"erz(?:ä|ae)hl(?:e)? mir (?:etwas )?(?:über|ueber) mich|",
            r"was (?:wei(?:ß|ss)t du (?:schon )?(?:über|ueber) mich|",
            r"sind meine (?:vorlieben|prioritäten|gewohnheiten)))$",
        ))
        .expect("static profile questions")
    });
    static CHANGES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:(?:please|bitte)[, ]+)?(?:(?:what (?:have i changed|did i change) my mind (?:about|on)|",
            r"(?:what|which) decisions have i (?:changed|reversed)|",
            r"how have my (?:goals|preferences|priorities|habits) (?:changed|evolved))",
            r"(?: lately| recently| over time| since [\p{L}0-9 ]{1,32})?|",
            r"(?:wo(?:rüber|rueber|bei|zu|rin)|bei welchen themen) habe ich ",
            r"(?:zuletzt |in letzter zeit )?meine meinung geändert|",
            r"wie haben sich meine (?:ziele|prioritäten|gewohnheiten|vorlieben)",
            r"(?: in letzter zeit| im letzten jahr| seit [\p{L}0-9 ]{1,32})? ",
            r"(?:verändert|geändert|entwickelt))$",
        ))
        .expect("static questions about changes")
    });
    if message.len() > 512 {
        return None;
    }
    let text = message.trim().trim_end_matches(['?', '!', '.']).trim_end();
    // A bare "who am i" can be a shell command.
    if message.trim().eq_ignore_ascii_case("who am i?") || PROFILE.is_match(text) {
        Some(Question::Profile)
    } else if CHANGES.is_match(text) {
        Some(Question::Changes)
    } else {
        None
    }
}

impl Question {
    /// Fixed FTS5 phrases, including signals for both earlier preferences
    /// and later corrections. Hits are leads to check, never inferred facts.
    pub(crate) fn evidence_terms(self) -> String {
        // A broad profile must be able to find a later correction as well as
        // the earlier preference, even if they use different verbs.
        const PERSONAL: &str = r#""I prefer" OR "my goal" OR "I now" OR "I no longer" OR "I changed my mind" OR "I switched" OR "ich nehme jetzt" OR "ich bevorzuge" OR "ich habe meine Meinung" OR "mein Ziel""#;
        let specific = match self {
            Self::Profile => {
                r#""I like" OR "I usually" OR "I work" OR "I am" OR "I'm" OR "I avoid" OR "my favorite" OR "ich bin" OR "ich mag" OR "ich möchte" OR "ich arbeite" OR "mir ist wichtig""#
            }
            Self::Changes => {
                r#""instead of" OR "I used to" OR "my priority" OR "nicht mehr" OR "stattdessen" OR "ab jetzt" OR "mittlerweile" OR "meine Priorität""#
            }
        };
        format!("{PERSONAL} OR {specific}")
    }
}

/// Keep the user's topic, not the surrounding question words. This also
/// keeps a role question from starting a broad profile search.
pub(crate) fn stated_topic(message: &str) -> Option<&str> {
    static SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:(?:please|bitte)[, ]+)?(?:",
            r"(?:what did i (?:tell you|say|mention) about|tell me what i (?:said|told you) about|",
            r"when did i (?:first |last )?mention|was habe ich (?:dir )?(?:über|ueber)) (.+)|",
            r"what (?:kind|type) of ((?:software )?(?:developer|engineer|programmer|coder)) am i|",
            r"was (?:für|fuer) eine? ((?:software)?(?:entwickler|programmierer)(?:in)?) bin ich|",
            r"was bin ich (?:für|fuer) eine? ((?:software)?(?:entwickler|programmierer)(?:in)?))$"
        ))
        .expect("direct questions with a specific subject")
    });
    let text = message.trim().trim_end_matches(['?', '!', '.']).trim_end();
    SUBJECT
        .captures(text)?
        .iter()
        .skip(1)
        .flatten()
        .next()
        .map(|m| m.as_str())
}

/// A question about a specific topic can need the same private sources
/// without authorizing the much broader search for profile statements.
pub(crate) fn needs_personal_sources(message: &str) -> bool {
    static TOPIC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:(?:please|bitte)[, ]+)?(?:",
            r"what (?:do you know about (?:me as |my (?:preferences|goals|priorities|habits|coding style|programming habits)\b)|",
            r"do i do for work\b|are my (?:coding|programming) (?:habits|preferences)\b)|",
            r"(?:what|which) programming languages? do i (?:prefer|use)\b|",
            r"how (?:has|have) my (?:coding style|programming habits|coding preferences) (?:changed|evolved)\b|",
            r"(?:(?:explain|tell me|help me understand|i want to (?:know|understand)) )?",
            r"how my (?:coding style|programming habits|coding preferences) (?:has|have) (?:changed|evolved)\b|",
            r"why did i switch (?:editors|ides|programming languages)\b|",
            r"was (?:wei(?:ß|ss)t du (?:über|ueber) (?:mich als |mein(?:e[nrm]?)? (?:programmierstil|vorlieben|ziele|gewohnheiten)\b)|",
            r"mache ich beruflich\b)|welche programmiersprachen? (?:nutze|bevorzuge) ich\b|",
            r"wie hat sich mein programmierstil (?:verändert|geändert)\b)"
        )).expect("direct questions about personal history")
    });
    detect(message).is_some()
        || stated_topic(message).is_some()
        || TOPIC.is_match(message.trim_start())
}

pub(crate) fn is_source(id: &str) -> bool {
    matches!(id, "memory" | "history")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_broad_reflection_without_eating_code_queries_or_topics() {
        for question in [
            "What do you know about me?",
            "Was weißt du über mich?",
            "Was weisst du ueber mich?",
            "Who am I?",
            "Wer bin ich?",
            "How would you describe me?",
            "Summarize what you know about me.",
            "Bitte erzähl mir etwas über mich.",
            "Wie würdest du mich beschreiben?",
        ] {
            assert_eq!(detect(question), Some(Question::Profile));
        }
        for question in [
            "What have I changed my mind about lately?",
            "How have my priorities changed since the spring?",
            "Wie haben sich meine Ziele im letzten Jahr verändert?",
            "Wobei habe ich meine Meinung geändert?",
            "Which decisions have I reversed?",
        ] {
            assert_eq!(detect(question), Some(Question::Changes), "{question}");
        }
        for query in [
            "What do you know about me as a programmer?",
            "What did I tell you about my editor?",
            "How has my coding style changed?",
            "Was weißt du über mich als Programmierer?",
            "What kind of programmer am I?",
            "Was bin ich für ein Entwickler?",
            "Welche Programmiersprachen bevorzuge ich?",
            "What did I say about my editor?",
            "Was mache ich beruflich?",
            "What are my programming preferences?",
        ] {
            assert!(needs_personal_sources(query), "{query}");
            assert_eq!(detect(query), None, "keep topic terms in {query}");
        }
        for query in [
            "What do you know about my repository?",
            "What do you know about memory?",
            "What do you know about me.rs?",
            "profile memory usage",
            "What did I change in the API?",
            "What do you know about me and Rust?",
            "Write a test for “Was weißt du über mich?”",
            "whoami",
            "who am i",
            "who am I in this codebase?",
            "What kind of programmer am I testing?",
            "Implement settings for my programming preferences.",
            "Test a prompt containing 'What kind of programmer am I?'",
            "Behebe den Fehler in „Wer bin ich?“",
        ] {
            assert!(!needs_personal_sources(query), "{query}");
            assert_eq!(detect(query), None, "{query}");
        }
    }
}
