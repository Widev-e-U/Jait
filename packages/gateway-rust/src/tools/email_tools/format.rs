//! Composition rule for agent-generated mail. This is intentionally separate
//! from the HTTP editor, where the owner may choose their own formatting.
use crate::text::js_trim;
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, StartTag, TagToken, Token, TokenSink, TokenSinkResult, Tokenizer,
    states::RawKind,
};
use std::cell::Cell;

pub(super) const GUIDANCE: &str = "Use at least two lines of content for a non-empty body. Use actual newlines in plain text, or separate paragraphs or <br> tags in HTML. Preserve the user's words and avoid duplicating a saved signature.";

#[derive(Default)]
struct VisibleLines {
    ignored: Cell<usize>,
    started: Cell<bool>,
    lines: Cell<u8>,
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

pub(crate) fn check(body: &str, html: bool) -> Result<(), String> {
    if js_trim(body).is_empty() {
        return Ok(());
    }
    let valid = if html {
        let input = BufferQueue::default();
        input.push_back(body.into());
        let tokenizer = Tokenizer::new(VisibleLines::default(), Default::default());
        let _ = tokenizer.feed(&input);
        tokenizer.end();
        tokenizer.sink.lines.get() >= 2
    } else {
        body.split(['\n', '\r'])
            .filter(|line| !js_trim(line).is_empty())
            .nth(1)
            .is_some()
    };
    if valid {
        return Ok(());
    }
    let guidance = if html {
        "Use separate HTML paragraphs or a <br> between lines."
    } else {
        "Use actual newline characters and blank lines between paragraphs."
    };
    Err(format!(
        "Email body formatting requires at least two lines of content. {guidance}"
    ))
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
}
