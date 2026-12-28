//! Composition rule for agent-generated mail. This is intentionally separate
//! from the HTTP editor, where the owner may choose their own formatting.
use crate::text::js_trim;
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, StartTag, TagToken, Token, TokenSink, TokenSinkResult, Tokenizer,
    states::RawKind,
};
use std::cell::Cell;

pub(super) const GUIDANCE: &str = "Use at least two lines of new content for a non-empty body; quoted history and signatures do not count. Use actual newlines in plain text, or separate paragraphs or <br> tags in HTML, and separate paragraphs with a blank line in a longer body. Preserve the user's words and avoid duplicating a saved signature.";
pub(super) const PLAIN_GUIDANCE: &str = "Use actual newline characters between lines of text. Use at least two lines of content for a non-empty body. Keep the greeting, message, and closing on separate lines when present. Use blank lines between paragraphs and put the sender name on its own line when appropriate. Preserve the user's wording and avoid duplicating a saved signature.";

#[derive(Default)]
struct VisibleLines {
    ignored: Cell<usize>,
    started: Cell<bool>,
    lines: Cell<u8>,
    separated: Cell<bool>,
}

impl TokenSink for VisibleLines {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            TagToken(tag) => {
                let name = tag.name.as_ref();
                if matches!(name, "head" | "script" | "style" | "template") {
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
                    && ((name == "br" && tag.kind == StartTag)
                        || matches!(
                            name,
                            "address"
                                | "blockquote"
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
                    if !self.started.get() && self.lines.get() > 0 {
                        self.separated.set(true);
                    }
                    self.started.set(false);
                }
            }
            CharacterTokens(text)
                if self.ignored.get() == 0 && !self.started.get() && !js_trim(&text).is_empty() =>
            {
                self.started.set(true);
                self.lines.set(self.lines.get().saturating_add(1));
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
    let lower = trimmed.to_lowercase();
    trimmed.starts_with('>')
        || trimmed == "--"
        || (trimmed.starts_with("On ") && trimmed.ends_with("wrote:"))
        || (trimmed.starts_with("--")
            && (lower.contains("original message") || lower.contains("ursprüngliche nachricht")))
        || lower.starts_with("--- begin forwarded message")
        || lower.starts_with("--- ursprüngliche nachricht")
}

fn html_new_text(body: &str) -> &str {
    let needle = b"<blockquote";
    let haystack = body.as_bytes();
    let found = haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle));
    match found {
        Some(index) => &body[..index],
        None => body,
    }
}

pub(crate) fn check(body: &str, html: bool) -> Result<(), String> {
    if js_trim(body).is_empty() {
        return Ok(());
    }
    let (content, separated) = if html {
        let input = BufferQueue::default();
        input.push_back(html_new_text(body).into());
        let tokenizer = Tokenizer::new(VisibleLines::default(), Default::default());
        let _ = tokenizer.feed(&input);
        tokenizer.end();
        (tokenizer.sink.lines.get(), tokenizer.sink.separated.get())
    } else {
        let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines: Vec<&str> = normalized.split('\n').collect();
        if let Some(marker) = lines.iter().position(|line| is_history_marker(line)) {
            lines.truncate(marker);
        }
        let first = lines.iter().position(|line| !js_trim(line).is_empty());
        let last = lines.iter().rposition(|line| !js_trim(line).is_empty());
        let separated = match (first, last) {
            (Some(first), Some(last)) => lines[first..=last]
                .iter()
                .any(|line| js_trim(line).is_empty()),
            _ => false,
        };
        (
            lines
                .iter()
                .filter(|line| !js_trim(line).is_empty())
                .count() as u8,
            separated,
        )
    };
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
