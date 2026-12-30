use super::{Attachment, STANDARD, Value, json};
use crate::runtime::chat_turn::TurnEvent;
use crate::text::js_trim;
use base64::Engine as _;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Uploads(std::sync::Arc<[Attachment]>);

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
        if files.iter().map(|file| file.data.len()).sum::<usize>() > super::MAX_ENCODED {
            return None;
        }
        Some(Self(files.into()))
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn encoded_bytes(&self) -> usize {
        self.0.iter().map(|file| file.data.len()).sum()
    }

    pub(crate) fn attachment_rows(&self, message_id: &str) -> impl Iterator<Item = Value> + '_ {
        let message_id = message_id.to_owned();
        self.0.iter().enumerate().map(move |(index, file)| {
            json!({
                "messageId": message_id,
                "index": index,
                "name": file.name,
                "mimeType": file.mime_type,
            })
        })
    }

    pub(crate) fn read_attachment(&self, index: usize, input: &Value) -> Value {
        let Some(file) = self.0.get(index) else {
            return super::fail(super::UNAVAILABLE);
        };
        match super::paging::ReadRequest::parse(input) {
            Ok(request) => super::paging::read(request, file),
            Err(message) => super::fail(message),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn originals(&self) -> Value {
        json!(self.0.as_ref())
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
        for file in self.0.iter() {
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
        Self::encode_display(&rows)
    }

    pub(crate) fn large(&self) -> bool {
        self.0.iter().map(|f| f.data.len()).sum::<usize>() > 64 * 1024
    }

    pub(crate) fn encode_display(rows: &[Value]) -> Option<String> {
        let data = rows
            .iter()
            .filter(|row| matches!(row["type"].as_str(), Some("attachment" | "image")))
            .filter_map(|row| row["data"].as_str())
            .map(str::len)
            .sum::<usize>();
        let encoded = serde_json::to_string(rows).ok()?;
        (encoded.len() <= super::MAX_ENCODED && encoded.len().saturating_sub(data) <= 256 * 1024)
            .then_some(encoded)
    }

    /// The display text and saved file segments stay separate from the
    /// transient multimodal prompt. No binary string enters the stream log.
    pub(crate) fn user_event(&self, content: &str) -> TurnEvent {
        self.event(
            content,
            "Use chat.attachment.list to locate the original in this chat, then chat.attachment.read for text or chat.attachment.save for an exact copy to process locally.",
        )
    }

    pub(crate) fn temporary_user_event(&self, content: &str) -> TurnEvent {
        self.event(
            content,
            "Use chat.attachment.list to locate the original in this chat, then chat.attachment.read to read its contents.",
        )
    }

    fn event(&self, content: &str, attachment_hint: &str) -> TurnEvent {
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
        // Keep the multimodal request below the history envelope. The
        // attachment tools always read the untouched original.
        let mut budget = 384 * 1024;
        for file in self.0.iter() {
            let bytes = file.decode().expect("upload decoded at admission");
            display.push_str(&format!(" [attached: {}]", file.name));
            if file.mime_type.starts_with("image/")
                && let Some(url) = image_url(&bytes, &file.mime_type, &mut budget)
            {
                parts.push(json!({"type":"image_url","image_url":{"url":url,"detail":"auto"}}));
            } else {
                let label = format!(
                    "[File: {} ({}, {} bytes)]",
                    json!(file.name),
                    json!(file.mime_type),
                    bytes.len()
                );
                let preview = if !file.mime_type.starts_with("image/")
                    && bytes.len() <= 4000
                    && !bytes.contains(&0)
                {
                    std::str::from_utf8(&bytes)
                        .ok()
                        .map(|text| text.strip_prefix('\u{feff}').unwrap_or(text))
                } else {
                    None
                };
                let text = format!("{label}\n{}", preview.unwrap_or(attachment_hint));
                parts.push(json!({"type":"text","text":text}));
            }
        }
        TurnEvent::UploadedUser {
            content: display,
            parts: Value::Array(parts),
        }
    }
}

pub(crate) fn image_url(bytes: &[u8], mime: &str, budget: &mut usize) -> Option<String> {
    use image::{ImageReader, codecs::jpeg::JpegEncoder};
    use std::io::Cursor;
    if bytes.len() <= *budget {
        *budget -= bytes.len();
        return Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)));
    }
    if *budget < 16 * 1024 {
        return None;
    }
    let reader = || {
        ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()
    };
    let (width, height) = reader()?.into_dimensions().ok()?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 32_000_000 {
        return None;
    }
    let mut decoder = reader()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    decoder.limits(limits);
    let image = decoder.decode().ok()?;
    for side in [1280, 768, 384, 192] {
        let preview = image.thumbnail(side, side).to_rgb8();
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 84)
            .encode_image(&preview)
            .ok()?;
        if jpeg.len() <= *budget {
            *budget -= jpeg.len();
            return Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_image_gets_a_bounded_preview_without_changing_original() {
        use image::{ImageFormat, Rgb, RgbImage};
        let rgb = RgbImage::from_pixel(600, 400, Rgb([21, 111, 200]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        rgb.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let mut bytes = bytes.into_inner();
        // Padding after the PNG is preserved in the saved upload.
        bytes.resize(512 * 1024, 0);
        let original = STANDARD.encode(&bytes);
        let files = Uploads::parse(
            &json!({"attachments":[{"name":"large.png","mimeType":"image/png","data":original}]}),
        )
        .unwrap();
        assert!(files.large());
        let TurnEvent::UploadedUser { parts, .. } = files.user_event("") else {
            panic!("missing image")
        };
        let preview = parts[0]["image_url"]["url"]
            .as_str()
            .unwrap()
            .strip_prefix("data:image/jpeg;base64,")
            .unwrap();
        assert!(preview.len() < 512 * 1024);
        assert!(image::load_from_memory(&STANDARD.decode(preview).unwrap()).is_ok());
        assert!(files.originals()[0]["data"] == original);
    }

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
