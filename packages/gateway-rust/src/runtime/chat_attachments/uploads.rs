use super::{Attachment, STANDARD, Value, json};
use crate::runtime::chat_turn::TurnEvent;
use crate::text::js_trim;
use base64::Engine as _;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Uploads(Vec<Attachment>);

impl Uploads {
    pub(crate) fn parse(value: &Value) -> Option<Self> {
        let mut files = Vec::new();
        let explicit = match value.get("attachments") {
            Some(Value::Array(rows)) => rows.as_slice(),
            None | Some(Value::Null) => &[],
            _ => return None,
        };
        let segments = value["displaySegments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| {
                matches!(s["type"].as_str(), Some("attachment" | "image"))
                    && s.get("data").is_some()
            });
        for candidate in explicit.iter().chain(segments) {
            let name = candidate["name"].as_str()?.to_owned();
            let data = candidate["data"].as_str()?;
            let mime = candidate["mimeType"]
                .as_str()
                .or_else(|| candidate["type"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("application/octet-stream");
            if name.len() > 512
                || data.is_empty()
                || mime.len() > 128
                || (mime.starts_with("image/")
                    && !mime
                        .strip_prefix("image/")?
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".+-_".contains(&c)))
            {
                return None;
            }
            if files
                .iter()
                .any(|f: &Attachment| f.name == name && f.mime_type == mime && f.data == data)
            {
                continue;
            }
            if files.len() >= 32 {
                return None;
            }
            let file = Attachment {
                name,
                mime_type: mime.into(),
                data: data.to_owned(),
            };
            file.decode()?;
            files.push(file);
        }
        Some(Self(files))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn originals(&self) -> Value {
        json!(self.0)
    }

    pub(crate) fn add_display_segments(
        &self,
        content: &str,
        segments: Option<String>,
    ) -> Option<String> {
        let mut rows: Vec<Value> = match segments {
            Some(s) => serde_json::from_str(&s).ok()?,
            None if content.is_empty() => Vec::new(),
            None => vec![json!({"type":"text","text":content})],
        };
        for file in &self.0 {
            if rows.iter().any(|r| {
                matches!(r["type"].as_str(), Some("image" | "attachment"))
                    && r["name"] == file.name
                    && r["data"] == file.data
                    && r["mimeType"] == file.mime_type
            }) {
                continue;
            }
            let mut segment = json!(file);
            segment["type"] = json!(if file.mime_type.starts_with("image/") {
                "image"
            } else {
                "attachment"
            });
            rows.push(segment);
        }
        if rows.len() > 64 {
            return None;
        }
        serde_json::to_string(&rows)
            .ok()
            .filter(|s| s.len() <= 256 * 1024)
    }

    /// The display text and saved file segments stay separate from the
    /// transient multimodal prompt. No binary string enters the stream log.
    pub(crate) fn user_event(&self, content: &str) -> TurnEvent {
        if self.is_empty() {
            return TurnEvent::User {
                content: content.into(),
            };
        }
        let mut parts = Vec::new();
        if !js_trim(content).is_empty() {
            parts.push(json!({"type":"text","text":content}));
        }
        let mut display = content.to_owned();
        for file in &self.0 {
            let bytes = file.decode().expect("upload decoded at admission");
            display.push_str(&format!(" [attached: {}]", file.name));
            if file.mime_type.starts_with("image/") {
                let url = format!("data:{};base64,{}", file.mime_type, STANDARD.encode(bytes));
                parts.push(json!({"type":"image_url","image_url":{"url":url,"detail":"auto"}}));
            } else {
                let label = format!(
                    "[File: {} ({}, {} bytes)]",
                    json!(file.name),
                    json!(file.mime_type),
                    bytes.len()
                );
                let preview = if bytes.len() <= 4000 && !bytes.contains(&0) {
                    std::str::from_utf8(&bytes)
                        .ok()
                        .map(|text| text.strip_prefix('\u{feff}').unwrap_or(text))
                } else {
                    None
                };
                let text=format!("{label}\n{}",preview.unwrap_or("Use chat.attachment.list to locate the original in this chat, then chat.attachment.read for text or chat.attachment.save for an exact copy to process locally."));
                parts.push(json!({"type":"text","text":text}));
            }
        }
        TurnEvent::UploadedUser {
            content: display,
            parts: Value::Array(parts),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_originals_are_deduplicated_and_never_used_as_paths() {
        let text = json!({"name":"../../test.txt","mimeType":"text/plain","data":"SGk="});
        let image =
            json!({"name":"pic.png","mimeType":"image/png","data":"data:image/png;base64,AQID"});
        let segments = json!([{"type":"attachment","name":"../../test.txt","mimeType":"text/plain","data":"SGk="}]);
        let uploads =
            Uploads::parse(&json!({"attachments":[text,image],"displaySegments":segments}))
                .unwrap();
        let saved = uploads
            .add_display_segments("show", Some(segments.to_string()))
            .unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved.as_array().unwrap().len(), 2);
        assert_eq!(saved[1]["type"], "image");
        assert_eq!(
            Uploads::parse(&json!({"displaySegments":saved})).unwrap(),
            uploads
        );
        let model = uploads.user_event("show").to_message();
        assert!(
            model["content"][1]["text"]
                .as_str()
                .unwrap()
                .ends_with("\nHi")
        );
        assert_eq!(model["content"][2]["image_url"]["url"], image["data"]);
    }
    #[test]
    fn long_or_binary_content_requires_recovery_and_remote_urls_are_rejected() {
        let raw = STANDARD.encode(vec![b'x'; 4001]);
        let files = Uploads::parse(
            &json!({"attachments":[{"name":"x","data":raw},{"name":"bin","data":"AA=="}]}),
        )
        .unwrap();
        let model = files.user_event("").to_message();
        let parts = model["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(
            parts
                .iter()
                .all(|v| v["text"].as_str().unwrap().contains("chat.attachment.read"))
        );
        assert!(Uploads::parse(&json!({"attachments":[{"name":"bad","mimeType":"image/jpeg","data":"https://example.invalid/x"}]})).is_none());
        assert!(Uploads::parse(&json!({"attachments":[{"name":"bad","data":"?"}]})).is_none());
    }
}
