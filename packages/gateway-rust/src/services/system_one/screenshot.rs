//! A call-site supplied in-memory PNG. Never accept paths, URLs or base64
//! images from the public decision tool's JSON arguments.
use super::{DecisionError, DecisionRequest};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, Rgba, RgbaImage, imageops};
use serde_json::{Value, json};
use std::io::Cursor;

const LIMIT: usize = 4 * 1024 * 1024;
fn invalid() -> DecisionError {
    DecisionError::new("invalid_input").with_detail("Decision image could not be prepared.")
}

pub(super) fn prepare(bytes: Vec<u8>, typed: bool) -> Result<Vec<u8>, DecisionError> {
    if bytes.is_empty() || bytes.len() > LIMIT || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid());
    }
    let (w, h) = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png)
        .into_dimensions()
        .map_err(|_| invalid())?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err(invalid());
    }
    if !typed || ((280..=1568).contains(&w) && (280..=1568).contains(&h)) {
        return Ok(bytes);
    }
    // Preserve the full viewport, including the edges of narrow windows.
    let scale = (1568. / f64::from(w.max(h))).min(1.0);
    let scaled = |n| (f64::from(n) * scale).round().max(1.) as u32;
    let (w, h) = (scaled(w), scaled(h));
    let image =
        image::load_from_memory_with_format(&bytes, ImageFormat::Png).map_err(|_| invalid())?;
    let scaled = image.resize_exact(w, h, imageops::FilterType::Triangle);
    let mut padded = RgbaImage::from_pixel(w.max(280), h.max(280), Rgba([255; 4]));
    let (x, y) = ((padded.width() - w) / 2, (padded.height() - h) / 2);
    imageops::overlay(&mut padded, &scaled, i64::from(x), i64::from(y));
    let mut output = Cursor::new(Vec::new());
    padded
        .write_to(&mut output, ImageFormat::Png)
        .map_err(|_| invalid())?;
    if output.get_ref().len() > LIMIT {
        return Err(invalid());
    }
    Ok(output.into_inner())
}

pub(super) fn attach(
    request: &mut DecisionRequest,
    bytes: &[u8],
    typed: bool,
) -> Result<(), DecisionError> {
    let mut body: Value = serde_json::from_str(&request.body).map_err(|_| invalid())?;
    let encoded = STANDARD.encode(bytes);
    if typed {
        let reference = format!("jait-image-{}", uuid::Uuid::new_v4());
        let state = body["state"].take();
        body["state"] = json!({"text":state,"screenshot":reference});
        body["assets"] = json!({(reference):{"type":"image","format":"png","data_base64":encoded}});
        request
            .headers
            .insert("TypeSafe-Danger-Zone-Images".into(), json!("true"));
    } else {
        let content = &mut body["messages"][1]["content"];
        let text = content.take();
        *content = json!([{"type":"text","text":text},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{encoded}")}}]);
    }
    request.body = body.to_string();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::system_one::{SystemOneEndpoint, request};
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbaImage::from_pixel(w, h, Rgba([40, 25, 175, 255]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }
    #[test]
    fn type_safe_scales_then_pads_and_generic_keeps_original() {
        let bytes = png(2000, 75);
        assert_eq!(prepare(bytes.clone(), false).unwrap(), bytes);
        let scaled = prepare(bytes, true).unwrap();
        let decoded = image::load_from_memory(&scaled).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (1568, 280));
        assert_eq!(decoded.get_pixel(0, 0).0, [255; 4]);
        assert_eq!(decoded.get_pixel(0, 140).0, [40, 25, 175, 255]);
        assert_eq!(decoded.get_pixel(1567, 140).0, [40, 25, 175, 255]);
        assert!(prepare(vec![0; LIMIT + 1], true).is_err());
        assert!(prepare(b"not an image".to_vec(), false).is_err());
    }
    #[test]
    fn each_transport_uses_only_inline_screenshot_assets() {
        for typed in [true, false] {
            let endpoint = SystemOneEndpoint {
                key: String::new(),
                model: "fixture".into(),
                base_url: (!typed).then(|| "http://localhost/v1".into()),
                timeout_ms: 500,
            };
            let mut req = request(
                &endpoint,
                &[120],
                &[],
                json!({"state":"x","model":"fixture","questions":{}}).to_string(),
            );
            let bytes = png(300, 300);
            attach(&mut req, &bytes, typed).unwrap();
            let body: Value = serde_json::from_str(&req.body).unwrap();
            assert_eq!(
                req.headers.contains_key("TypeSafe-Danger-Zone-Images"),
                typed
            );
            if typed {
                let key = body["state"]["screenshot"].as_str().unwrap();
                assert_eq!(body["state"]["text"], "x");
                assert_eq!(body["assets"][key]["data_base64"], STANDARD.encode(&bytes));
            } else {
                let parts = &body["messages"][1]["content"];
                assert!(parts[0]["text"].as_str().unwrap().starts_with('x'));
                assert_eq!(
                    parts[1]["image_url"]["url"],
                    format!("data:image/png;base64,{}", STANDARD.encode(&bytes))
                );
            }
        }
    }
}
