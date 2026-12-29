//! Composition rule for agent-generated mail. This is intentionally separate
//! from the HTTP editor, where the owner may choose their own formatting.
use crate::text::{js_trim, js_whitespace};
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, StartTag, TagToken, Token, TokenSink, TokenSinkResult, Tokenizer,
    states::RawKind,
};
use std::cell::{Cell, RefCell};

pub(super) const GUIDANCE: &str = "Use at least two lines of new content for a non-empty body; quoted history and signatures do not count. Use actual newlines in plain text, or separate paragraphs or <br> tags in HTML, and separate paragraphs with a blank line in a longer body. Preserve the user's words and avoid duplicating a saved signature.";
pub(super) const PLAIN_GUIDANCE: &str = "Use actual newline characters between lines of text. Use at least two lines of content for a non-empty body. Keep the greeting, message, and closing on separate lines when present. Use blank lines between paragraphs and put the sender name on its own line when appropriate. Preserve the user's wording and avoid duplicating a saved signature.";

#[derive(Default)]
struct VisibleLines {
    ignored: Cell<usize>,
    quoted: Cell<bool>,
    text: RefCell<String>,
}

impl TokenSink for VisibleLines {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            TagToken(tag) => {
                let name = tag.name.as_ref();
                if name == "blockquote" {
                    self.quoted.set(tag.kind == StartTag);
                } else if matches!(name, "head" | "script" | "style" | "template") {
                    let level = self.ignored.get();
                    if tag.kind == StartTag {
                        self.ignored.set(level + 1);
                        if name == "script" {
                            return TokenSinkResult::RawData(RawKind::ScriptData);
                        }
                        if name == "style" {
                            return TokenSinkResult::RawData(RawKind::Rawtext);
                        }
                    } else {
                        self.ignored.set(level.saturating_sub(1));
                    }
                } else if self.ignored.get() == 0
                    && !self.quoted.get()
                    && ((name == "br" && tag.kind == StartTag)
                        || matches!(
                            name,
                            "address"
                                | "div"
                                | "h1"
                                | "h2"
                                | "h3"
                                | "h4"
                                | "h5"
                                | "h6"
                                | "li"
                                | "p"
                                | "pre"
                                | "tr"
                        ))
                {
                    self.text.borrow_mut().push('\n');
                }
            }
            CharacterTokens(text) if self.ignored.get() == 0 && !self.quoted.get() => {
                let mut visible = self.text.borrow_mut();
                for ch in text.chars() {
                    if !js_whitespace(ch) {
                        visible.push(ch);
                    } else if !visible.ends_with(' ') {
                        visible.push(' ');
                    }
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// Lines from the first quoted-history or signature marker onward are not
/// new text: a long thread must not let an empty or one-line reply pass by
/// counting the history it quotes.
fn is_history_marker(line: &str) -> bool {
    let trimmed = js_trim(line);
    if trimmed.starts_with('>') || trimmed == "--" {
        return true;
    }
    if let Some(sender) = trimmed
        .strip_prefix("On ")
        .and_then(|line| line.strip_suffix(" wrote:"))
    {
        return !sender.is_empty() && !sender.contains(['\u{2028}', '\u{2029}']);
    }
    if !trimmed.starts_with("--") {
        return false;
    }
    let lower = trimmed.to_lowercase();
    lower.contains("original message")
        || lower.contains("ursprüngliche nachricht")
        || lower.strip_prefix("---").is_some_and(|rest| {
            rest.trim_start_matches(js_whitespace)
                .starts_with("begin forwarded message")
        })
}

fn html_body_lines(body: &str) -> String {
    let input = BufferQueue::default();
    input.push_back(body.into());
    let tokenizer = Tokenizer::new(VisibleLines::default(), Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.text.into_inner()
}

pub(crate) fn check(body: &str, html: bool) -> Result<(), String> {
    if js_trim(body).is_empty() {
        return Ok(());
    }
    // A marker can span several inline tags, so check the assembled visible lines.
    let normalized = if html {
        html_body_lines(body)
    } else {
        body.replace("\r\n", "\n")
    };
    let mut content = 0usize;
    let mut pending_break = false;
    let mut separated = false;
    for line in normalized.split(['\n', '\r']) {
        if is_history_marker(line) {
            break;
        }
        if js_trim(line).is_empty() {
            pending_break = content > 0;
        } else {
            content += 1;
            separated |= pending_break;
        }
    }
    if content < 2 {
        let guidance = if html {
            "Use separate HTML paragraphs or a <br> between lines."
        } else {
            "Use actual newline characters and blank lines between paragraphs."
        };
        return Err(format!(
            "Email body formatting requires at least two lines of content in the new text. {guidance}"
        ));
    }
    if content >= 4 && !separated {
        let guidance = if html {
            "Use separate HTML paragraphs with space between them."
        } else {
            "Separate paragraphs with a blank line."
        };
        return Err(format!(
            "Email body formatting requires a blank line between paragraphs in a longer body. {guidance}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_text_needs_two_nonblank_lines_unless_empty() {
        for body in ["", "  \r\n", "a\rb", "a\n\nb", "a\r\nb"] {
            assert!(check(body, false).is_ok(), "{body:?}");
        }
        for body in ["hello", "one\\ntwo", "one\n\u{a0}\r", "one<br>two"] {
            assert!(check(body, false).is_err(), "{body:?}");
        }
    }

    #[test]
    fn html_counts_visible_blocks_and_breaks_only() {
        for body in [
            "One<BR/>Two",
            "<tr><td>one</td></tr><tr>two</tr>",
            "<p>A</p><p>B</p>",
            "A<div>B</div>",
        ] {
            assert!(check(body, true).is_ok(), "{body}");
        }
        for body in [
            "a\nb",
            "one<br>&nbsp;",
            "<head>hidden</head><p>one</p>",
            "<template><div>hidden</div></template><p>one</p>",
            "one<!-- <br> -->two",
            "<script>document.write('<br>two')</script>one",
            "<style>body{}</style>one",
            "one &lt;br&gt; two",
            "<br><span>one</span>two",
            "<p> </p><p>A&amp;B</p>",
        ] {
            assert!(check(body, true).is_err(), "{body}");
        }
    }

    #[test]
    fn quoted_history_does_not_count_as_new_text() {
        for body in [
            "One new line.\nOn Tue, Sam wrote:\n> quoted\n> more quoted",
            "> only quoted\n> history here",
            "One new line.\n-- \nSignature\nSecond signature line",
            "One new line.\n-----Original Message-----\nFrom: Sam\nMore history",
        ] {
            assert!(check(body, false).is_err(), "{body:?}");
        }
        assert!(check("Hello,\n\nThanks!\nOn Tue, Sam wrote:\n> quoted", false).is_ok());
        assert!(
            check(
                "<p>One line</p><blockquote><p>quoted</p><p>more</p></blockquote>",
                true
            )
            .is_err()
        );
    }

    #[test]
    fn html_quote_boundaries_and_signature_markers_follow_visible_lines() {
        for body in [
            "<p>First</p><blockquote>History</blockquote><p>Second</p>",
            "First<!-- <blockquote> --><br>Second",
            "First<br>On topic",
            "First<br>On wrote:",
        ] {
            assert!(check(body, true).is_ok(), "{body}");
        }
        for body in [
            "First<br>&gt; Quoted",
            "First<br><span>On Tue,</span> Sam wrote:<br>History",
            "First<br>-<b>-</b><br>Signature",
            "<p>First</p><p>---Begin forwarded message</p><p>Old</p>",
        ] {
            assert!(check(body, true).is_err(), "{body}");
        }
        assert!(check("First\n---\tBegin forwarded message\nOld", false).is_err());
        assert!(check("First\nOn wrote:", false).is_ok());
    }

    #[test]
    fn longer_bodies_need_paragraph_separation() {
        for body in ["a\nb\nc\nd", "a\r\nb\r\nc\r\nd"] {
            assert!(check(body, false).is_err(), "{body:?}");
        }
        for body in ["a\nb\nc\n\nd", "a\n\nb\nc\nd"] {
            assert!(check(body, false).is_ok(), "{body:?}");
        }
        assert!(check("a<br>b<br>c<br>d", true).is_err());
        assert!(check("<p>a</p><p>b</p><p>c</p><p>d</p>", true).is_ok());
    }
}
