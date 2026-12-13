//! Email body formatting guard, mirroring `packages/gateway/src/tools/email-body-format.ts`.
//!
//! The TypeScript reference uses `htmlparser2`; without adding a parser
//! dependency this module implements the same observable line extraction:
//! `<br>` and block tags start a new line, closing block tags end one, text
//! whitespace runs collapse to a single space, and `head`/`script`/`style`/
//! `template` subtrees are ignored.

use crate::{services::html_entities::decode_entities, text::js_whitespace};

const COMPOSITION_GUIDANCE: &str = "Use at least two lines of content in a non-empty body. Keep the greeting, message, and closing on separate lines when present. \
Use blank lines between paragraphs and put the sender name on its own line when appropriate. \
Preserve the user's wording and avoid duplicating a saved signature.";

pub const PLAIN_EMAIL_BODY_GUIDANCE: &str = "Use actual newline characters between lines of text. ";
pub const EMAIL_BODY_GUIDANCE: &str =
    "Use actual newline characters for plain text, or paragraph and line-break tags for HTML. ";

pub fn plain_email_body_guidance() -> String {
    format!("{PLAIN_EMAIL_BODY_GUIDANCE}{COMPOSITION_GUIDANCE}")
}

pub fn email_body_guidance() -> String {
    format!("{EMAIL_BODY_GUIDANCE}{COMPOSITION_GUIDANCE}")
}

fn is_block_tag(name: &str) -> bool {
    matches!(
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
    )
}

fn is_ignored_tag(name: &str) -> bool {
    matches!(name, "head" | "script" | "style" | "template")
}

/// Collapse each whitespace run to a single space (`.replace(/\s+/g, " ")`).
fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for ch in decode_entities(text, false).chars() {
        if js_whitespace(ch) {
            if !in_run {
                out.push(' ');
                in_run = true;
            }
        } else {
            out.push(ch);
            in_run = false;
        }
    }
    out
}

/// Extract line text from HTML with the same semantics as the TS
/// `htmlBodyLines` helper over htmlparser2.
fn html_body_lines(body: &str) -> String {
    let mut parts = String::new();
    let mut ignored_depth: i32 = 0;
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(comment) = body[i..].strip_prefix("<!--") {
            i = comment
                .find("-->")
                .map_or(bytes.len(), |end| i + 4 + end + 3);
        } else if bytes[i] == b'<'
            && bytes.get(i + 1).is_some_and(|byte| {
                matches!(byte, b'!' | b'?' | b'/') || byte.is_ascii_alphabetic()
            })
        {
            // Find the end of this tag, respecting quoted attribute values.
            let start = i + 1;
            let mut j = start;
            let mut quote: Option<u8> = None;
            while j < bytes.len() {
                let c = bytes[j];
                match quote {
                    Some(q) => {
                        if c == q {
                            quote = None;
                        }
                    }
                    None => {
                        if c == b'"' || c == b'\'' {
                            quote = Some(c);
                        } else if c == b'>' {
                            break;
                        }
                    }
                }
                j += 1;
            }
            let raw = &body[start..j.min(body.len())];
            let raw_trimmed = raw.trim();
            let (closing, name_part) = match raw_trimmed.strip_prefix('/') {
                Some(rest) => (true, rest),
                None => (false, raw_trimmed),
            };
            let name: String = name_part
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
                .to_ascii_lowercase();
            if !closing && matches!(name.as_str(), "script" | "style") {
                // Raw text may contain `<script>` or other tag-looking text. Only a
                // matching closing tag returns the tokenizer to its HTML state.
                let content = body.get(j + 1..).unwrap_or_default();
                let closing = content.match_indices("</").find_map(|(offset, _)| {
                    let candidate = &content.as_bytes()[offset + 2..];
                    let (tag, rest) = candidate.split_at_checked(name.len())?;
                    if tag.eq_ignore_ascii_case(name.as_bytes())
                        && rest.first().is_some_and(|byte| {
                            byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>')
                        })
                    {
                        return rest
                            .iter()
                            .position(|byte| *byte == b'>')
                            .map(|end| offset + 2 + tag.len() + end + 1);
                    }
                    None
                });
                i = closing.map_or(bytes.len(), |len| j + 1 + len);
                continue;
            }
            if !name.is_empty() {
                if closing {
                    if is_ignored_tag(&name) && ignored_depth > 0 {
                        ignored_depth -= 1;
                    }
                    if ignored_depth == 0 && is_block_tag(&name) {
                        parts.push('\n');
                    }
                } else {
                    if is_ignored_tag(&name) {
                        ignored_depth += 1;
                    }
                    if ignored_depth == 0 && (name == "br" || is_block_tag(&name)) {
                        parts.push('\n');
                    }
                }
            }
            i = if j < bytes.len() { j + 1 } else { bytes.len() };
        } else {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b'<' {
                i += 1;
            }
            if ignored_depth == 0 {
                parts.push_str(&collapse_whitespace(&body[start..i]));
            }
        }
    }
    parts
}

fn content_line_count(text: &str) -> usize {
    text.split(['\n', '\r'])
        .filter(|line| !line.trim_matches(js_whitespace).is_empty())
        .count()
}

/// Mirror of TS `assertEmailBodyFormatting`. Empty or whitespace-only bodies
/// are allowed (an empty draft or omitted Outlook comment).
pub fn assert_email_body_formatting(body: Option<&str>, html: bool) -> Result<(), String> {
    let Some(body) = body else {
        return Ok(());
    };
    if body.trim_matches(js_whitespace).is_empty() {
        return Ok(());
    }
    let lines = if html {
        html_body_lines(body)
    } else {
        body.to_string()
    };
    if content_line_count(&lines) < 2 {
        return Err(if html {
            "Email body formatting requires at least two lines of content. \
             Use separate HTML paragraphs or a <br> between lines."
                .into()
        } else {
            "Email body formatting requires at least two lines of content. \
             Use actual newline characters and blank lines between paragraphs."
                .into()
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_missing_bodies_are_allowed() {
        assert!(assert_email_body_formatting(None, false).is_ok());
        assert!(assert_email_body_formatting(Some(""), false).is_ok());
        assert!(assert_email_body_formatting(Some("  \n\t "), true).is_ok());
    }

    #[test]
    fn plain_requires_two_content_lines() {
        assert!(assert_email_body_formatting(Some("Hello\nWorld"), false).is_ok());
        assert!(assert_email_body_formatting(Some("Hello\r\n\r\nWorld"), false).is_ok());
        let err = assert_email_body_formatting(Some("Hello"), false).unwrap_err();
        assert!(err.contains("at least two lines of content"), "{err}");
        assert!(err.contains("actual newline characters"), "{err}");
        // Blank/whitespace-only extra lines do not count.
        assert!(assert_email_body_formatting(Some("Hello\n  \n"), false).is_err());
    }

    #[test]
    fn html_paragraphs_and_breaks_count_as_lines() {
        assert!(assert_email_body_formatting(Some("<p>Hello</p><p>World</p>"), true).is_ok());
        assert!(assert_email_body_formatting(Some("Hello<br>World"), true).is_ok());
        assert!(
            assert_email_body_formatting(Some("<div>Hello</div><div>World</div>"), true).is_ok()
        );
        let err = assert_email_body_formatting(Some("<p>Hello</p>"), true).unwrap_err();
        assert!(err.contains("separate HTML paragraphs"), "{err}");
        // A single line split only by inline tags is still one line.
        assert!(
            assert_email_body_formatting(Some("<span>Hello</span> <b>World</b>"), true).is_err()
        );
    }

    #[test]
    fn html_ignores_head_script_style_template() {
        let body = "<head><title>Hi</title></head><script>var x=1;</script><p>Only line</p>";
        assert!(assert_email_body_formatting(Some(body), true).is_err());
        let body = "<style>.a{}</style><template><p>Hidden</p></template><p>One</p><p>Two</p>";
        assert!(assert_email_body_formatting(Some(body), true).is_ok());
    }

    #[test]
    fn guidance_strings_match_ts() {
        assert!(
            plain_email_body_guidance()
                .starts_with("Use actual newline characters between lines of text. ")
        );
        assert!(plain_email_body_guidance().contains("at least two lines of content"));
        assert!(plain_email_body_guidance().contains("avoid duplicating a saved signature"));
        assert!(email_body_guidance().starts_with("Use actual newline characters for plain text, or paragraph and line-break tags for HTML. "));
    }
}
