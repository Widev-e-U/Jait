use super::{Attachment, STANDARD, UNAVAILABLE, Value, fail, integer, json};
use base64::Engine as _;

const INVALID: &str = "Invalid attachment page or search bounds.";
const PAST_END: &str = "Offset is past the end of the attachment.";

pub(super) struct ReadRequest {
    offset: usize,
    limit: usize,
    binary: bool,
    query: Option<String>,
}

impl ReadRequest {
    pub(super) fn parse(input: &Value) -> Result<Self, &'static str> {
        let offset = integer(input.get("offset"), Some(0)).ok_or(INVALID)?;
        let limit = integer(input.get("limit"), Some(2000))
            .filter(|n| (2..=2000).contains(n))
            .ok_or(INVALID)?;
        let binary = match input.get("encoding").filter(|v| !v.is_null()) {
            Some(value) if value == "base64" => true,
            Some(value) if value != "text" => return Err(INVALID),
            _ => false,
        };
        let query = match input.get("query") {
            None => None,
            Some(Value::String(q)) if !binary && (1..=256).contains(&q.encode_utf16().count()) => {
                Some(q.clone())
            }
            _ => return Err(INVALID),
        };
        Ok(Self {
            offset,
            limit,
            binary,
            query,
        })
    }
}

pub(super) fn read(request: ReadRequest, file: &Attachment) -> Value {
    let ReadRequest {
        offset,
        limit,
        binary,
        query,
    } = request;
    let Some(bytes) = file.decode() else {
        return fail(UNAVAILABLE);
    };
    if binary {
        if offset > bytes.len() {
            return fail(PAST_END);
        }
        let end = offset.saturating_add(limit).min(bytes.len());
        return json!({"ok":true,"message":"Attachment byte page (base64).","data":{
            "content":STANDARD.encode(&bytes[offset..end]),"offset":offset,"size":bytes.len(),
            "nextOffset":(end<bytes.len()).then_some(end)
        }});
    }
    let Some(text) = std::str::from_utf8(&bytes)
        .ok()
        .filter(|s| !s.contains('\0'))
    else {
        return fail(
            "This attachment is not UTF-8 text. Use chat.attachment.save or request encoding=base64.",
        );
    };
    let size = text.encode_utf16().count();
    if offset > size {
        return fail(PAST_END);
    }
    let mut start = offset;
    let mut count = limit;
    if let Some(q) = query.as_deref() {
        // Find the first scalar boundary at or after the UTF-16 offset. A
        // literal UTF-8 query cannot start halfway through a surrogate pair.
        let mut units = 0;
        let byte = text
            .char_indices()
            .find_map(|(i, c)| {
                if units >= offset {
                    return Some(i);
                }
                units += c.len_utf16();
                None
            })
            .unwrap_or(text.len());
        let Some(found) = text[byte..].find(q) else {
            return json!({"ok":true,"message":"Literal text not found in the remaining attachment.","data":{"nextOffset":null}});
        };
        start = units + text[byte..byte + found].encode_utf16().count();
        count = count.max(q.encode_utf16().count());
    }
    // Allocate at most one page even for a long upload. Keep the end of a
    // surrogate pair together with its first code unit on the following page.
    let mut page = text
        .encode_utf16()
        .skip(start)
        .take(count)
        .collect::<Vec<_>>();
    if page.last().is_some_and(|c| (0xd800..=0xdbff).contains(c)) {
        page.pop();
    }
    let end = start + page.len();
    json!({"ok":true,"message":"Attachment text page.","data":{
        "content":String::from_utf16_lossy(&page),"offset":start,"size":size,"nextOffset":(end<size).then_some(end)
    }})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &Value, file: &Attachment) -> Value {
        match ReadRequest::parse(input) {
            Ok(request) => super::read(request, file),
            Err(message) => fail(message),
        }
    }

    fn file(bytes: &[u8]) -> Attachment {
        Attachment {
            name: "notes.txt".into(),
            mime_type: "text/plain".into(),
            data: format!("data:text/plain;base64,{}", STANDARD.encode(bytes)),
        }
    }
    #[test]
    fn text_pages_use_javascript_offsets_and_literal_queries() {
        let text = file("A🍏Z🍏Z.".as_bytes());
        assert_eq!(
            read(&json!({"limit":2}), &text)["data"],
            json!({"content":"A","offset":0,"size":8,"nextOffset":1})
        );
        assert_eq!(
            read(&json!({"limit":2,"offset":1}), &text)["data"],
            json!({"content":"🍏","offset":1,"size":8,"nextOffset":3})
        );
        assert_eq!(
            read(&json!({"limit":2,"offset":2,"query":"🍏Z."}), &text)["data"],
            json!({"content":"🍏Z.","offset":4,"size":8,"nextOffset":null})
        );
        assert_eq!(
            read(&json!({"offset":8,"query":"Z"}), &text)["data"],
            json!({"nextOffset":null})
        );
        assert_eq!(read(&json!({"offset":9}), &text), fail(PAST_END));
        assert_eq!(
            read(&json!({}), &file("\u{feff}a".as_bytes()))["data"]["content"],
            "\u{feff}a"
        );
    }
    #[test]
    fn binary_pages_and_invalid_bounds() {
        let raw = file(&[0, 255, 1, 3]);
        assert_eq!(read(&json!({}), &raw)["ok"], false);
        assert_eq!(
            read(&json!({"offset":1.0,"limit":2.0,"encoding":"base64"}), &raw)["data"],
            json!({"content":"/wE=","size":4,"offset":1,"nextOffset":3})
        );
        for args in [
            json!({"offset":0.5}),
            json!({"limit":2001}),
            json!({"limit":1}),
            json!({"encoding":"raw"}),
            json!({"encoding":"base64","query":"q"}),
            json!({"query":""}),
            json!({"query":"🍏".repeat(129)}),
        ] {
            assert_eq!(read(&args, &raw), fail(INVALID));
        }
    }
}
