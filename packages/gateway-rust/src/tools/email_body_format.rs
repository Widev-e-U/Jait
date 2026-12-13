//! Email body formatting guard, mirroring `packages/gateway/src/tools/email-body-format.ts`.
//!
//! Count lines from the HTML events used by the TypeScript `htmlparser2` callback.
//! Breaks and block tags delimit lines, text whitespace collapses, and
//! `head`, `script`, `style`, and `template` subtrees are ignored.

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
fn collapse_whitespace(text: &str, entities: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    let decoded;
    let text = if entities {
        decoded = decode_entities(text, false);
        decoded.as_str()
    } else {
        text
    };
    for ch in text.chars() {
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

/// Start tags that implicitly close the top of the reference parser's stack.
fn closes_open_tag(new: &str, open: &str) -> bool {
    match new {
        "tr" => matches!(open, "tr" | "th" | "td"),
        "th" => open == "th",
        "td" => matches!(open, "thead" | "th" | "td"),
        "body" => matches!(open, "head" | "link" | "script"),
        "a" | "li" | "option" => open == new,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            matches!(open, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p")
        }
        "select" | "input" | "output" | "button" | "datalist" | "textarea" => {
            matches!(
                open,
                "input" | "option" | "optgroup" | "select" | "button" | "datalist" | "textarea"
            )
        }
        "optgroup" => matches!(open, "optgroup" | "option"),
        "dd" | "dt" => matches!(open, "dd" | "dt"),
        "p" | "address" | "article" | "aside" | "blockquote" | "details" | "div" | "dl"
        | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "header" | "hr" | "main"
        | "nav" | "ol" | "pre" | "section" | "table" | "ul" => open == "p",
        "rt" | "rp" => matches!(open, "rt" | "rp"),
        "tbody" | "tfoot" => matches!(open, "thead" | "tbody"),
        _ => false,
    }
}

fn is_void_tag(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "basefont"
            | "br"
            | "col"
            | "command"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "isindex"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

struct OpenTag {
    name: String,
    foreign: bool,
}

#[derive(Default)]
struct BodyLines {
    text: String,
    tags: Vec<OpenTag>,
    ignored: usize,
}

impl BodyLines {
    fn foreign(&self) -> bool {
        self.tags.last().is_some_and(|tag| tag.foreign)
    }

    fn append_text(&mut self, text: &str, entities: bool) {
        if self.ignored == 0 {
            self.text.push_str(&collapse_whitespace(text, entities));
        }
    }

    fn pop_tag(&mut self) {
        if let Some(tag) = self.tags.pop() {
            self.ignored -= usize::from(is_ignored_tag(&tag.name));
            if self.ignored == 0 && is_block_tag(&tag.name) {
                self.text.push('\n');
            }
        }
    }

    fn close_tag(&mut self, name: &str) {
        if let Some(index) = self.tags.iter().rposition(|tag| tag.name == name) {
            while self.tags.len() > index {
                self.pop_tag();
            }
        } else if self.ignored == 0 && matches!(name, "p" | "br") {
            // In HTML mode these closing tags synthesize an opening tag.
            self.text.push('\n');
        }
    }

    fn open_tag(&mut self, name: &str, self_closing: bool) {
        if name == "form" && self.tags.iter().any(|tag| tag.name == "form") {
            return;
        }
        while self
            .tags
            .last()
            .is_some_and(|tag| closes_open_tag(name, &tag.name))
        {
            self.pop_tag();
        }
        if self.ignored == 0 && (name == "br" || is_block_tag(name)) {
            self.text.push('\n');
        }
        if is_void_tag(name) {
            return;
        }
        let foreign = match name {
            "svg" | "math" => true,
            "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml" | "foreignobject" | "desc"
            | "title" => false,
            _ => self.foreign(),
        };
        self.ignored += usize::from(is_ignored_tag(name));
        self.tags.push(OpenTag {
            name: name.into(),
            foreign,
        });
        if self_closing && foreign {
            self.pop_tag();
        }
    }
}

fn tag_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>')
}

fn open_tag_end(attributes: &str) -> Option<(&str, bool)> {
    let mut remaining = attributes;
    loop {
        remaining = remaining.trim_start_matches(|c: char| c.is_ascii_whitespace());
        match *remaining.as_bytes().first()? {
            b'>' => return Some((&remaining[1..], false)),
            b'/' => {
                remaining = remaining[1..].trim_start_matches(|c: char| c.is_ascii_whitespace());
                if let Some(tail) = remaining.strip_prefix('>') {
                    return Some((tail, true));
                }
            }
            _ => {
                // The first character already belongs to the attribute name.
                let offset = remaining.char_indices().nth(1)?.0;
                let name_end = remaining[offset..]
                    .bytes()
                    .position(|b| tag_delimiter(b) || b == b'=')?;
                remaining = remaining[offset + name_end..]
                    .trim_start_matches(|c: char| c.is_ascii_whitespace());
                if let Some(value) = remaining.strip_prefix('=') {
                    let value = value.trim_start_matches(|c: char| c.is_ascii_whitespace());
                    remaining = match *value.as_bytes().first()? {
                        quote @ (b'"' | b'\'') => value[1..].split_once(char::from(quote))?.1,
                        _ => {
                            let end = value
                                .bytes()
                                .position(|b| b.is_ascii_whitespace() || b == b'>')?;
                            &value[end..]
                        }
                    };
                }
            }
        }
    }
}

fn raw_text_end(text: &str, name: &str) -> Option<usize> {
    text.match_indices("</").find_map(|(offset, _)| {
        let (candidate, rest) = text.as_bytes()[offset + 2..].split_at_checked(name.len())?;
        (candidate.eq_ignore_ascii_case(name.as_bytes())
            && rest.first().is_some_and(|byte| tag_delimiter(*byte)))
        .then_some(offset)
    })
}

fn skip_comment(text: &str) -> &str {
    text.strip_prefix('>')
        .or_else(|| text.strip_prefix("->"))
        .or_else(|| {
            text.match_indices('>').find_map(|(offset, _)| {
                let prefix = &text[..offset];
                (prefix.ends_with("--") || prefix.ends_with("--!")).then(|| &text[offset + 1..])
            })
        })
        .unwrap_or_default()
}

/// Count visible lines using the HTML events that affect the draft formatting contract.
fn html_body_lines(mut body: &str) -> String {
    let mut lines = BodyLines::default();
    while !body.is_empty() {
        if let Some(comment) = body.strip_prefix("<!--") {
            body = skip_comment(comment);
            continue;
        }
        if let Some(cdata) = body.strip_prefix("<![CDATA[") {
            let (literal, tail) = cdata.split_once("]]>").unwrap_or((cdata, ""));
            if lines.foreign() {
                lines.append_text(literal, false);
            }
            body = tail;
            continue;
        }
        if body.starts_with('<')
            && body
                .as_bytes()
                .get(1)
                .is_some_and(|byte| matches!(byte, b'!' | b'?'))
        {
            body = body.split_once('>').map_or("", |(_, tail)| tail);
            continue;
        }
        let closing = body.starts_with("</");
        let tag = if closing {
            body.strip_prefix("</")
        } else {
            body.strip_prefix('<')
        };
        let Some(tag) = tag else {
            let end = body.find('<').unwrap_or(body.len());
            lines.append_text(&body[..end], true);
            body = &body[end..];
            continue;
        };
        if !tag.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
            if closing {
                body = tag.split_once('>').map_or("", |(_, tail)| tail);
            } else {
                lines.append_text("<", false);
                body = tag;
            }
            continue;
        }
        let Some(name_end) = tag.bytes().position(tag_delimiter) else {
            break;
        };
        let mut name = tag[..name_end].to_ascii_lowercase();
        let attributes = &tag[name_end..];
        let foreign = lines.foreign();
        if name == "image" && !foreign {
            name = "img".into();
        }
        if closing {
            lines.close_tag(&name);
            body = attributes.split_once('>').map_or("", |(_, tail)| tail);
            continue;
        }
        let Some((tail, self_closing)) = open_tag_end(attributes) else {
            break;
        };
        lines.open_tag(&name, self_closing);
        body = tail;
        if foreign {
            continue;
        }
        match name.as_str() {
            "plaintext" => {
                lines.append_text(body, false);
                break;
            }
            "script" | "style" | "title" | "textarea" | "xmp" | "iframe" | "noembed"
            | "noframes" => {
                let end = raw_text_end(body, &name).unwrap_or(body.len());
                lines.append_text(&body[..end], matches!(name.as_str(), "title" | "textarea"));
                body = &body[end..];
            }
            _ => {}
        }
    }
    lines.text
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
