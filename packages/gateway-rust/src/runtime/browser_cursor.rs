//! Native counterparts of `surfaces/browser-cursor.cjs` and
//! `surfaces/playwright-node-bridge.cjs` helpers. These functions are pure so
//! the gateway can apply the same guards and history rules without spawning
//! the Node bridge.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

/// Redirect-bounce wait matching `surfaces/browser-cursor.cjs`. The native
/// module currently models navigation decisions; the future CDP host layer
/// consumes this timeout directly.
#[allow(dead_code)]
pub(crate) const HISTORY_BOUNCE_WINDOW_MS: u64 = 400;
pub(crate) const MAX_BROWSER_RUNTIME_EVENTS: usize = 200;
pub(crate) const CONSOLE_FLOOD_WINDOW_MS: u64 = 2_000;
pub(crate) const CONSOLE_FLOOD_THRESHOLD: usize = 60;
pub(crate) const CONSOLE_FLOOD_COOLDOWN_MS: u64 = 30_000;
pub(crate) const NETWORK_LOG_LIMIT: usize = 3_000;
pub(crate) const NETWORK_BODY_LIMIT: usize = 20_000;

pub(crate) fn normalize_text(value: &str) -> String {
    let joined = value
        .split(crate::text::js_whitespace)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    take_utf16_units(&joined, 200)
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Mirror of `browser-cursor.cjs:messages` guard matching. The element and
/// guard are page-serialized values already normalized by the caller.
pub(crate) fn matches_guard(element: &Value, guard: &Value) -> bool {
    // TS fallback chain: aria-label ?? aria-labelledby ?? name ?? title ??
    // placeholder ?? innerText ?? textContent. The text-content fallback must
    // be present here too, as it already is in the text chain below.
    let name = normalize_text(
        [
            "aria-label",
            "aria-labelledby",
            "name",
            "title",
            "placeholder",
            "inner-text",
            "text-content",
        ]
        .iter()
        .find_map(|key| string_field(element, key))
        .unwrap_or(""),
    );
    let text = normalize_text(
        string_field(element, "inner-text")
            .or_else(|| string_field(element, "text-content"))
            .unwrap_or(""),
    );
    let connected = element
        .get("connected")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let href_matches = match string_field(guard, "documentUrl") {
        Some(expected) => {
            string_field(element, "document-url").or_else(|| string_field(element, "documentUrl"))
                == Some(expected)
        }
        None => true,
    };
    let origin_matches = match guard.get("documentTimeOrigin") {
        Some(expected) if !expected.is_null() => {
            element
                .get("document-time-origin")
                .or_else(|| element.get("documentTimeOrigin"))
                == Some(expected)
        }
        _ => true,
    };
    let element_tag = string_field(element, "lower-tag")
        .or_else(|| string_field(element, "tagName"))
        .unwrap_or("")
        .to_lowercase();
    let tag_matches = string_field(guard, "tagName")
        .is_some_and(|expected| element_tag == expected.to_lowercase());
    let input_type = string_field(element, "type").unwrap_or("");
    let read_only = element
        .get("readOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let disabled = element
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let aria_disabled = string_field(element, "aria-disabled") == Some("true");
    let visible = element.get("display").and_then(Value::as_str) != Some("none")
        && element.get("visibility").and_then(Value::as_str) != Some("hidden")
        && element.get("opacity").and_then(Value::as_str) != Some("0");
    let width = element.get("width").and_then(Value::as_f64).unwrap_or(0.0);
    let height = element.get("height").and_then(Value::as_f64).unwrap_or(0.0);
    let input_matches = guard
        .get("inputType")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(|expected| input_type == expected && !read_only)
        .unwrap_or(true);
    let option_matches = guard
        .get("option")
        .filter(|value| !value.is_null())
        .map(|option| {
            element
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options.iter().any(|candidate| {
                        let candidate_value = string_field(candidate, "value");
                        let candidate_label =
                            normalize_text(string_field(candidate, "text-content").unwrap_or(""));
                        candidate_value == string_field(option, "value")
                            && Some(candidate_label.as_str()) == string_field(option, "label")
                            && !candidate
                                .get("disabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                            && !candidate
                                .get("parent-disabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                    })
                })
                .unwrap_or(false)
        })
        .unwrap_or(true);
    connected
        && href_matches
        && origin_matches
        && tag_matches
        && Some(name.as_str()) == string_field(guard, "name")
        && Some(text.as_str()) == string_field(guard, "text")
        && input_matches
        && option_matches
        && !disabled
        && !aria_disabled
        && visible
        && width > 0.0
        && height > 0.0
}

/// Mirror of `prepareCursorClick`'s new-tab detection.
pub(crate) fn opens_new_tab(target: Option<&str>, frame_names: &[String]) -> bool {
    let name = crate::text::js_trim(target.unwrap_or("")).to_lowercase();
    if name.is_empty() || matches!(name.as_str(), "_self" | "_parent" | "_top") {
        return false;
    }
    !frame_names.iter().any(|frame| frame.to_lowercase() == name)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CursorPreparation {
    pub scroll_into_view: bool,
    pub point: Option<(f64, f64)>,
}

pub(crate) fn prepare_cursor_point(rect: [f64; 4], viewport: [f64; 2]) -> CursorPreparation {
    let [left, top, right, bottom] = rect;
    let [width, height] = viewport;
    let scroll_into_view = bottom < 0.0
        || right < 0.0
        || top > height
        || left > width
        || top < 0.0
        || left < 0.0
        || bottom > height
        || right > width;
    let point = if left < right && top < bottom {
        Some(((left + right) / 2.0, (top + bottom) / 2.0))
    } else {
        None
    };
    CursorPreparation {
        scroll_into_view,
        point,
    }
}

/// Values of sensitive form fields are redacted before a click consent card.
/// Mirror of the TS `privateValue` test in `browser-cursor.cjs:describeClick`:
/// the kind is substring-matched for password/hidden/file, and the full
/// (untruncated) name plus autocomplete is substring-matched for sensitive
/// words. Callers must pass the full name — checking a truncated name would
/// miss a keyword past the display bound and leak the value.
pub(crate) fn field_value_is_private(name: &str, kind: &str, autocomplete: &str) -> bool {
    const PROTECTED: [&str; 7] = ["PASSWORD", "TOKEN", "SECRET", "AUTH", "OTP", "CARD", "CVV"];
    let folded_kind = crate::text::js_i_fold(kind);
    let private_kind = ["PASSWORD", "HIDDEN", "FILE"]
        .iter()
        .any(|needle| folded_kind.contains(needle));
    let folded_name = format!(
        "{} {}",
        crate::text::js_i_fold(name),
        crate::text::js_i_fold(autocomplete)
    );
    private_kind || PROTECTED.iter().any(|needle| folded_name.contains(needle))
}

/// First `limit` UTF-16 code units of `value`, matching JS
/// `String.slice(0, limit)`. A character straddling the bound is dropped
/// whole rather than split into a lone surrogate, which a Rust `String`
/// cannot represent.
fn take_utf16_units(value: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for ch in value.chars() {
        let width = ch.len_utf16();
        if units + width > limit {
            break;
        }
        units += width;
        out.push(ch);
    }
    out
}

pub(crate) fn guarded_field_value(
    name: &str,
    kind: &str,
    autocomplete: &str,
    value: &str,
) -> String {
    if field_value_is_private(name, kind, autocomplete) {
        return "[protected]".to_string();
    }
    take_utf16_units(value, 1_000)
}

/// Mirror of `prepareCursorClick`'s form-target new-tab detection.
pub(crate) fn opens_new_tab_for_click(
    link_target: Option<&str>,
    form_target: Option<&str>,
    frame_names: &[String],
) -> bool {
    opens_new_tab(link_target, frame_names) || opens_new_tab(form_target, frame_names)
}

const MAX_REVIEW_FIELDS: usize = 100;
const MAX_FIELD_NAME: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewedField {
    pub name: String,
    pub kind: String,
    pub value: String,
}

/// Native counterpart of the enabled named form fields included in a click
/// review. Disabled fields are omitted; values are bounded and sensitive
/// fields are redacted before the user sees the consent card.
pub(crate) fn reviewed_form_fields(fields: &[Value]) -> Vec<ReviewedField> {
    fields
        .iter()
        .filter(|field| {
            // TS `!field.matches(':disabled')`: native disabled (incl.
            // fieldset-disabled via parent) only — `aria-disabled` does not
            // match `:disabled`, so those fields still appear in the review.
            let disabled = field
                .get("disabled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || field
                    .get("parent-disabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            let named = field
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| !name.is_empty());
            named && !disabled
        })
        .take(MAX_REVIEW_FIELDS)
        .map(|field| {
            let full_name = string_field(field, "name").unwrap_or("");
            let name = take_utf16_units(full_name, MAX_FIELD_NAME);
            let kind = string_field(field, "type").unwrap_or("text").to_lowercase();
            let autocomplete = string_field(field, "autocomplete").unwrap_or("");
            let raw_value = string_field(field, "value").unwrap_or("");
            // TS tests the full field name before slicing it for display; a
            // sensitive keyword past the 200-char bound must still redact.
            let private_value = field_value_is_private(full_name, &kind, autocomplete);
            let checked = field
                .get("checked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let value = if private_value {
                "[protected]".to_string()
            } else if matches!(kind.as_str(), "checkbox" | "radio") && !checked {
                "[unchecked]".to_string()
            } else {
                take_utf16_units(raw_value, 1_000)
            };
            ReviewedField { name, kind, value }
        })
        .collect()
}

pub(crate) fn next_history_index(
    entries: &[(String, String)],
    current_index: usize,
    direction: &str,
    skip_ids: &[String],
) -> Option<usize> {
    let step: isize = if direction == "back" { -1 } else { 1 };
    let current_url = entries
        .get(current_index)
        .map(|(_, url)| url.as_str())
        .unwrap_or("");
    let mut index = current_index as isize + step;
    while let Some((id, url)) = entries.get(index as usize) {
        if skip_ids.iter().any(|skip| skip == id) || url == current_url {
            index += step;
        } else if url == "about:blank" {
            return None;
        } else {
            return Some(index as usize);
        }
    }
    None
}

/// Native counterpart of `browser-cursor.cjs:describeClick` /
/// `readBrowserClickReview`. Summarizes a click target for interactive consent
/// review without leaking protected or disabled form values.
#[allow(dead_code)]
pub(crate) fn describe_click(
    element: &Value,
    document_url: &str,
    document_time_origin: f64,
) -> Value {
    let control = element.get("closestControl").unwrap_or(element);
    let tag_name = string_field(control, "tagName")
        .unwrap_or("")
        .to_uppercase();
    let control_type = string_field(control, "type").unwrap_or("").to_lowercase();
    let form = control.get("form").filter(|value| value.is_object());
    let submits = form.is_some() && matches!(control_type.as_str(), "submit" | "image");
    let link = tag_name == "A" && string_field(control, "href").is_some();
    let download = link && control.get("download").and_then(Value::as_bool) == Some(true);
    let destination = if submits {
        string_field(control, "formAction")
            .filter(|s| !s.is_empty())
            .or_else(|| form.and_then(|f| string_field(f, "action")))
            .unwrap_or(document_url)
    } else if link {
        string_field(control, "href").unwrap_or(document_url)
    } else {
        document_url
    };
    let method = if submits {
        Some(
            string_field(control, "formMethod")
                .filter(|s| !s.is_empty())
                .or_else(|| form.and_then(|f| string_field(f, "method")))
                .unwrap_or("get")
                .to_uppercase(),
        )
    } else {
        None
    };
    let fields = if submits {
        let raw_fields = form
            .and_then(|f| f.get("elements"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Some(
            reviewed_form_fields(raw_fields)
                .into_iter()
                .map(|field| json!({ "name": field.name, "value": field.value }))
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };
    // TS: `aria-label || innerText || value || tagName`, then trim + slice.
    // JS `||` tests the raw string: only "" falls through, so a
    // whitespace-only aria-label wins and trims to "" instead of falling
    // back to the inner text.
    let raw_label = [
        string_field(control, "aria-label"),
        string_field(control, "innerText").or_else(|| string_field(control, "inner-text")),
        string_field(control, "value"),
        Some(tag_name.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|value| !value.is_empty())
    .unwrap_or("");
    let label = take_utf16_units(crate::text::js_trim(raw_label), 200);
    let kind = if submits {
        "submit"
    } else if link {
        "link"
    } else {
        "control"
    };
    let mut review = json!({
        "documentUrl": document_url,
        "documentTimeOrigin": document_time_origin,
        "label": label,
        "kind": kind,
        "destination": destination,
    });
    if let Some(method) = method {
        review["method"] = json!(method);
    }
    if let Some(fields) = fields {
        review["fields"] = json!(fields);
    }
    if download {
        review["download"] = json!(true);
    }
    review
}

/// Mirrors `browser-cursor.cjs` `normalizeMatch`: `toLocaleLowerCase`, then
/// `[^\p{L}\p{N}]+` runs become one space (trimmed/collapsed). The class is
/// exact — `char::is_alphanumeric` would also keep `Other_Alphabetic`
/// combining marks (e.g. U+093F) that JS replaces with a space. Rust
/// Unicode-default lowercasing matches default-locale JS except under
/// Turkic locales, which the gateway cannot observe.
fn normalize_match_label(value: &str) -> String {
    static SEPARATOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").expect("Unicode word separator"));
    SEPARATOR
        .split(&value.to_lowercase())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn snapshot_element_visible(el: &Value) -> bool {
    if el.get("visible").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    let width = el.get("width").and_then(Value::as_f64).unwrap_or(1.0);
    let height = el.get("height").and_then(Value::as_f64).unwrap_or(1.0);
    let display_ok = string_field(el, "display") != Some("none");
    let visibility_ok = string_field(el, "visibility") != Some("hidden");
    let opacity_ok = string_field(el, "opacity") != Some("0");
    width > 0.0 && height > 0.0 && display_ok && visibility_ok && opacity_ok
}

fn snapshot_element_role(el: &Value, tag: &str) -> String {
    // TS guessRole uses `??`: a present role attribute wins even when empty.
    if let Some(role) = string_field(el, "role") {
        return role.to_owned();
    }
    match tag {
        "a" => "link".to_owned(),
        "textarea" => "textbox".to_owned(),
        "input" => {
            // TS guessRole reads the live `el.type` property; the Rust
            // producer serializes that property as `inputType` (and
            // `type` only as the raw attribute on activeElement), so
            // consult inputType first.
            let input_type = string_field(el, "inputType")
                .or_else(|| string_field(el, "type"))
                .unwrap_or("");
            if input_type.eq_ignore_ascii_case("checkbox") {
                "checkbox".to_owned()
            } else {
                "textbox".to_owned()
            }
        }
        other => other.to_owned(),
    }
}

/// Native counterpart of `browser-cursor.cjs:collectPageSnapshot` for shaping
/// page-extracted DOM payloads into bounded snapshots (full or fast-click
/// `requestedTarget` filtered).
#[allow(dead_code)]
pub(crate) fn collect_page_snapshot(page: &Value, requested_target: Option<&str>) -> Value {
    const CLICK_ROLES: [&str; 9] = [
        "button",
        "link",
        "checkbox",
        "radio",
        "menuitem",
        "menuitemcheckbox",
        "menuitemradio",
        "switch",
        "tab",
    ];
    let url = string_field(page, "url").unwrap_or("");
    let origin = page
        .get("documentTimeOrigin")
        .cloned()
        .unwrap_or(Value::Null);
    let title = string_field(page, "title")
        .filter(|s| !s.is_empty())
        .unwrap_or("(untitled)");
    let intent = requested_target.map(|target| format!(" {} ", normalize_match_label(target)));
    let limit = if requested_target.is_some() { 32 } else { 60 };
    let mut elements = Vec::new();
    if let Some(raw_elements) = page.get("elements").and_then(Value::as_array) {
        for el in raw_elements {
            if elements.len() >= limit {
                break;
            }
            if !snapshot_element_visible(el) {
                continue;
            }
            let tag = string_field(el, "tagName").unwrap_or("").to_lowercase();
            let role = snapshot_element_role(el, &tag);
            let disabled = el.get("disabled").and_then(Value::as_bool).unwrap_or(false)
                || string_field(el, "aria-disabled") == Some("true");
            let inner = string_field(el, "innerText")
                .or_else(|| string_field(el, "text"))
                .or_else(|| string_field(el, "textContent"))
                .unwrap_or("");
            // TS getName uses `??`: the first present attribute wins even
            // when empty or whitespace-only (no fallthrough to later keys).
            let name = normalize_text(
                [
                    string_field(el, "aria-label"),
                    string_field(el, "aria-labelledby"),
                    string_field(el, "name"),
                    string_field(el, "title"),
                    string_field(el, "placeholder"),
                    Some(inner),
                ]
                .into_iter()
                .flatten()
                .next()
                .unwrap_or(""),
            );
            let text = normalize_text(inner);
            if let Some(intent) = &intent {
                let lower_role = role.to_lowercase();
                if disabled
                    || !(CLICK_ROLES.contains(&lower_role.as_str())
                        || tag == "button"
                        || tag == "a")
                {
                    continue;
                }
                let raw_label = if name.is_empty() { &text } else { &name };
                if raw_label.encode_utf16().count() >= 200 {
                    continue;
                }
                let normalized_label = normalize_match_label(raw_label);
                if normalized_label.is_empty() || !intent.contains(&format!(" {normalized_label} "))
                {
                    continue;
                }
            }
            let mut serialized = el.clone();
            if let Some(obj) = serialized.as_object_mut() {
                obj.insert("role".into(), json!(role));
                obj.insert("name".into(), json!(name));
                obj.insert("text".into(), json!(text));
                obj.insert("tagName".into(), json!(tag));
                obj.insert("disabled".into(), json!(disabled));
            }
            elements.push(serialized);
        }
    }
    if requested_target.is_some() {
        return json!({
            "url": url,
            "documentTimeOrigin": origin,
            "title": title,
            "text": "",
            "elements": elements,
        });
    }
    // TS: `normalize(body.innerText).slice(0, 12000)` — UTF-16 units.
    let body_text = take_utf16_units(
        &string_field(page, "text")
            .unwrap_or("")
            .split(crate::text::js_whitespace)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        12_000,
    );
    let dialogs = page
        .get("dialogs")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|el| snapshot_element_visible(el))
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut snapshot = json!({
        "url": url,
        "documentTimeOrigin": origin,
        "title": title,
        "text": body_text,
        "elements": elements,
        "activeElement": page.get("activeElement").cloned().unwrap_or(Value::Null),
        "dialogs": dialogs,
    });
    // TS always emits obstruction diagnostics in full snapshots. Pass a
    // producer-computed obstruction through unchanged; otherwise summarize
    // from the dialogs only when the producer actually supplied dialog data
    // (never claim "no blockers" for a page that was not inspected).
    if let Some(obstruction) = page.get("obstruction").filter(|value| !value.is_null()) {
        snapshot["obstruction"] = obstruction.clone();
    } else if page.get("dialogs").is_some() {
        let shaped_dialogs = snapshot["dialogs"].as_array().cloned().unwrap_or_default();
        let has_modal = shaped_dialogs
            .iter()
            .any(|dialog| dialog.get("ariaModal").and_then(Value::as_bool) == Some(true));
        let active_title = shaped_dialogs
            .first()
            .and_then(|dialog| string_field(dialog, "title").map(str::to_owned));
        let dialog_note = if shaped_dialogs.is_empty() {
            "No visible dialogs detected.".to_string()
        } else {
            format!("{} dialog(s) visible.", shaped_dialogs.len())
        };
        let top_layer = page.get("topLayer").cloned().unwrap_or_else(|| json!([]));
        let top_layer_note = if top_layer.as_array().is_some_and(|items| !items.is_empty()) {
            "Top-layer obstruction diagnostics are heuristic and should be confirmed with a hit test when an action fails."
        } else {
            "No likely top-layer blockers detected from static DOM inspection."
        };
        snapshot["obstruction"] = json!({
            "hasModal": has_modal,
            "dialogCount": shaped_dialogs.len(),
            "activeDialogTitle": active_title,
            "topLayer": top_layer,
            "notes": [dialog_note, top_layer_note],
        });
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn guarded_element() -> Value {
        json!({
            "connected": true,
            "aria-label": " Place  order ",
            "inner-text": "Place order",
            "tagName": "button",
            "lower-tag": "button",
            "disabled": false,
            "display": "inline-block",
            "visibility": "visible",
            "opacity": "1",
            "width": 120.0,
            "height": 32.0,
        })
    }

    #[test]
    fn guard_checks_identity_visibility_and_disabled_state() {
        let guard = json!({
            "documentUrl": "https://example.test/form",
            "documentTimeOrigin": 42.0,
            "tagName": "button",
            "name": "Place order",
            "text": "Place order",
        });
        let mut element = guarded_element();
        element["document-url"] = json!("https://example.test/form");
        element["document-time-origin"] = json!(42.0);
        assert!(matches_guard(&element, &guard));
        element["aria-label"] = json!("\u{feff}Place\u{feff}\torder\u{feff}");
        assert!(matches_guard(&element, &guard));
        element["aria-label"] = json!("Place\u{0085}order");
        assert!(!matches_guard(&element, &guard));
        element["aria-label"] = json!("Place order");
        element["disabled"] = json!(true);
        assert!(!matches_guard(&element, &guard));
        element["disabled"] = json!(false);
        element["width"] = json!(0.0);
        assert!(!matches_guard(&element, &guard));
    }

    #[test]
    fn guard_name_falls_back_to_text_content_like_ts() {
        // TS name chain ends `?? innerText ?? textContent`; an element
        // serialized with only text-content must still match its guard name.
        let element = json!({
            "connected": true,
            "text-content": " Place  order ",
            "tagName": "button",
            "lower-tag": "button",
            "disabled": false,
            "display": "inline-block",
            "visibility": "visible",
            "opacity": "1",
            "width": 120.0,
            "height": 32.0,
        });
        let guard = json!({
            "tagName": "button",
            "name": "Place order",
            "text": "Place order",
        });
        assert!(matches_guard(&element, &guard));
    }

    #[test]
    fn guard_requires_read_only_inputs_and_enabled_options() {
        let element = json!({
            "connected": true,
            "tagName": "input",
            "lower-tag": "input",
            "name": "Country",
            "text": "",
            "type": "text",
            "readOnly": true,
            "display": "block", "visibility": "visible", "opacity": "1",
            "width": 100.0, "height": 20.0,
        });
        let guard = json!({"tagName": "input", "name": "Country", "text": "", "inputType": "text"});
        assert!(!matches_guard(&element, &guard));
        let select = json!({
            "connected": true, "tagName": "select", "lower-tag": "select",
            "name": "Country", "text": "", "display": "block", "visibility": "visible",
            "opacity": "1", "width": 100.0, "height": 20.0,
            "options": [
                {"value": "de", "text-content": "Germany", "disabled": false, "parent-disabled": false}
            ],
        });
        let select_guard = json!({
            "tagName": "select", "name": "Country", "text": "",
            "option": {"value": "de", "label": "Germany"},
        });
        assert!(matches_guard(&select, &select_guard));
        let disabled_guard = json!({
            "tagName": "select", "name": "Country", "text": "missing",
            "option": {"value": "de", "label": "Germany"},
        });
        assert!(!matches_guard(&select, &disabled_guard));
    }

    #[test]
    fn cursor_prep_scrolls_outside_viewport_and_centers_visible_targets() {
        let visible = prepare_cursor_point([10.0, 20.0, 30.0, 40.0], [800.0, 600.0]);
        assert!(!visible.scroll_into_view);
        assert_eq!(visible.point, Some((20.0, 30.0)));
        let below = prepare_cursor_point([10.0, 700.0, 30.0, 720.0], [800.0, 600.0]);
        assert!(below.scroll_into_view);
        assert_eq!(below.point, Some((20.0, 710.0)));
        let empty = prepare_cursor_point([10.0, 10.0, 10.0, 10.0], [800.0, 600.0]);
        assert_eq!(empty.point, None);
    }

    #[test]
    fn new_tab_detection_respects_named_frames() {
        assert!(!opens_new_tab(Some("_self"), &[]));
        assert!(!opens_new_tab(Some("_parent"), &[]));
        assert!(opens_new_tab(Some("_blank"), &[]));
        assert!(opens_new_tab(Some("results"), &[]));
        assert!(!opens_new_tab(Some("results"), &["results".to_string()]));
        assert!(!opens_new_tab(Some("\u{feff}_SELF"), &[]));
        assert!(!opens_new_tab(Some(" RÉSUMÉ "), &["résumé".to_string()]));
        assert!(opens_new_tab(Some("résumé"), &[" résumé ".to_string()]));
    }

    #[test]
    fn sensitive_fields_are_redacted_and_values_bounded() {
        assert_eq!(
            guarded_field_value("password", "password", "", "hunter2"),
            "[protected]"
        );
        assert_eq!(
            guarded_field_value("session", "hidden", "", "abc"),
            "[protected]"
        );
        assert_eq!(
            guarded_field_value("api_token", "text", "", "abc"),
            "[protected]"
        );
        assert_eq!(guarded_field_value("query", "text", "", "hello"), "hello");
        assert_eq!(
            guarded_field_value("query", "text", "", &"x".repeat(1200))
                .chars()
                .count(),
            1000
        );
    }

    #[test]
    fn click_target_checks_link_and_submit_form_targets() {
        let frames = vec!["results".to_string()];
        assert!(opens_new_tab_for_click(Some("_blank"), None, &frames));
        assert!(opens_new_tab_for_click(None, Some("report"), &frames));
        assert!(!opens_new_tab_for_click(None, Some("results"), &frames));
        assert!(!opens_new_tab_for_click(
            Some("_self"),
            Some("_top"),
            &frames
        ));
    }

    #[test]
    fn reviewed_form_fields_omit_disabled_redact_and_bound_values() {
        let fields = vec![
            json!({"name":"email","type":"email","value":"a@example.test","disabled":false}),
            json!({"name":"off","type":"checkbox","value":"yes","checked":false}),
            json!({"name":"password","type":"password","value":"hunter2"}),
            json!({"name":"disabled","type":"text","value":"x","disabled":true}),
            json!({"name":"","type":"text","value":"ignored"}),
            json!({"name":"long","type":"text","value":"z".repeat(1200)}),
            json!({"name":" ","type":"hidden","value":"private"}),
            // `aria-disabled` alone does not match TS `:disabled`, so the
            // field is still reviewed (the click guard rejects it separately).
            json!({"name":"aria","type":"text","value":"shown","aria-disabled":"true"}),
        ];
        let reviewed = reviewed_form_fields(&fields);
        assert_eq!(reviewed.len(), 6);
        assert_eq!(reviewed[0].value, "a@example.test");
        assert_eq!(reviewed[1].value, "[unchecked]");
        assert_eq!(reviewed[2].value, "[protected]");
        assert_eq!(reviewed[3].value.chars().count(), 1_000);
        assert_eq!(reviewed[4].name, " ");
        assert_eq!(reviewed[4].value, "[protected]");
        assert_eq!(reviewed[5].name, "aria");
        assert_eq!(reviewed[5].value, "shown");
    }

    #[test]
    fn reviewed_form_fields_redacts_sensitive_names_past_the_display_bound() {
        // TS tests the full field name, then slices it to 200 chars for
        // display. A sensitive keyword beyond char 200 must still redact,
        // the kind check is a substring match, and a literal "[protected]"
        // value in an unchecked box is not mistaken for redaction.
        let long_name = format!("{}password", "x".repeat(210));
        let fields = vec![
            json!({"name": long_name, "type": "text", "value": "hunter2"}),
            json!({"name": "upload", "type": "file-upload", "value": "data"}),
            json!({"name": "flag", "type": "checkbox", "value": "[protected]", "checked": false}),
        ];
        let reviewed = reviewed_form_fields(&fields);
        assert_eq!(reviewed.len(), 3);
        assert_eq!(reviewed[0].value, "[protected]");
        assert_eq!(reviewed[0].name.chars().count(), 200);
        assert_eq!(reviewed[1].value, "[protected]");
        assert_eq!(reviewed[2].value, "[unchecked]");
    }

    #[test]
    fn private_field_detection_folds_like_js_regex_i() {
        // TS `/password|token|secret|.../i` Canonicalize (non-Unicode)
        // folds by single-char uppercase: `ſ` matches `s` and `K` matches
        // `k`, so crafted names cannot evade redaction the way ASCII-only
        // lowering allowed. Multi-char uppercase mappings stay unfolded.
        assert!(field_value_is_private("\u{17f}ecret", "text", ""));
        assert!(field_value_is_private(
            "plain",
            "text",
            "\u{17f}ecret-question"
        ));
        assert!(field_value_is_private("plain", "text", "current-password"));
        assert!(field_value_is_private("plain", "HIDDEN", ""));
        assert!(!field_value_is_private("username", "text", ""));
        // `İ` has no single-char uppercase match for `i`/`I` in either
        // engine's non-Unicode folding, so `HİDDEN` stays non-private.
        assert!(!field_value_is_private("plain", "H\u{130}DDEN", ""));
    }

    #[test]
    fn history_skips_duplicate_and_blank_entries() {
        let entries = vec![
            ("a".to_string(), "about:blank".to_string()),
            ("b".to_string(), "https://one.test/".to_string()),
            ("c".to_string(), "https://one.test/".to_string()),
            ("d".to_string(), "https://two.test/".to_string()),
        ];
        assert_eq!(next_history_index(&entries, 2, "forward", &[]), Some(3));
        assert_eq!(next_history_index(&entries, 1, "back", &[]), None);
        assert_eq!(
            next_history_index(&entries, 1, "forward", &["d".to_string()]),
            None
        );
    }

    #[test]
    fn guard_rejects_mismatched_tag_and_missing_document_identity() {
        let mut element = guarded_element();
        element["document-url"] = json!("https://example.test/form");
        element["document-time-origin"] = json!(42.0);
        let wrong_tag = json!({
            "documentUrl": "https://example.test/form",
            "documentTimeOrigin": 42.0,
            "tagName": "a",
            "name": "Place order",
            "text": "Place order",
        });
        assert!(!matches_guard(&element, &wrong_tag));
        let missing_origin = guarded_element();
        let strict_guard = json!({
            "documentUrl": "https://example.test/form",
            "documentTimeOrigin": 42.0,
            "tagName": "button",
            "name": "Place order",
            "text": "Place order",
        });
        assert!(!matches_guard(&missing_origin, &strict_guard));
    }

    #[test]
    fn describe_click_covers_submit_cross_origin_link_download_and_reset() {
        let submit = json!({
            "tagName": "button",
            "type": "submit",
            "innerText": "Apply",
            "formAction": "https://example.test/settings",
            "formMethod": "post",
            "form": {
                "action": "https://example.test/default",
                "method": "get",
                "elements": [
                    {"name": "topic", "type": "text", "value": "edited", "disabled": false},
                    {"name": "token", "type": "hidden", "value": "secret-val", "disabled": false},
                    {"name": "confirm", "type": "CHECKBOX", "value": "on", "checked": false},
                    {"name": "ignored", "type": "text", "value": "x", "disabled": true},
                ]
            }
        });
        let review = describe_click(&submit, "https://example.test/page", 123.0);
        assert_eq!(review["kind"], "submit");
        assert_eq!(review["method"], "POST");
        assert_eq!(review["destination"], "https://example.test/settings");
        assert_eq!(
            review["fields"],
            json!([
                {"name": "topic", "value": "edited"},
                {"name": "token", "value": "[protected]"},
                {"name": "confirm", "value": "[unchecked]"},
            ])
        );

        let download_link = json!({
            "tagName": "A",
            "href": "https://other.example/export.csv",
            "innerText": "Export CSV",
            "download": true,
        });
        let link_review = describe_click(&download_link, "https://example.test/page", 123.0);
        assert_eq!(link_review["kind"], "link");
        assert_eq!(
            link_review["destination"],
            "https://other.example/export.csv"
        );
        assert_eq!(link_review["download"], true);

        let reset = json!({
            "tagName": "input",
            "type": "reset",
            "value": "Clear form",
            "form": { "action": "https://example.test/default", "elements": [] }
        });
        let reset_review = describe_click(&reset, "https://example.test/page", 123.0);
        assert_eq!(reset_review["kind"], "control");
        assert_eq!(reset_review["label"], "Clear form");
        assert!(reset_review.get("fields").is_none());
    }

    #[test]
    fn describe_click_label_matches_ts_or_chain_and_utf16_bounds() {
        // Whitespace-only aria-label is truthy in JS: it wins the `||`
        // chain and trims to "", rather than falling back to innerText.
        let whitespace = json!({
            "tagName": "button",
            "type": "button",
            "aria-label": "\u{feff}   ",
            "innerText": "Apply",
        });
        assert_eq!(
            describe_click(&whitespace, "https://example.test/page", 1.0)["label"],
            ""
        );
        // Empty aria-label is falsy and still falls through.
        let empty = json!({
            "tagName": "button",
            "type": "button",
            "aria-label": "",
            "innerText": "Apply",
        });
        assert_eq!(
            describe_click(&empty, "https://example.test/page", 1.0)["label"],
            "Apply"
        );
        // Label slice counts UTF-16 units: 150 astral chars = 300 units,
        // sliced to 100 chars (200 units) like TS.
        let astral = json!({
            "tagName": "button",
            "type": "button",
            "innerText": "\u{1F600}".repeat(150),
        });
        let label = describe_click(&astral, "https://example.test/page", 1.0)["label"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(label.encode_utf16().count(), 200);
        assert_eq!(label.chars().count(), 100);
        // Field values share the same UTF-16 slice bound (1000 units).
        let submit = json!({
            "tagName": "button",
            "type": "submit",
            "formAction": "https://example.test/settings",
            "form": {
                "action": "https://example.test/default",
                "method": "get",
                "elements": [
                    {"name": "bio", "type": "text", "value": "\u{1F600}".repeat(600), "disabled": false},
                ]
            }
        });
        let review = describe_click(&submit, "https://example.test/page", 1.0);
        let value = review["fields"][0]["value"].as_str().unwrap();
        assert_eq!(value.encode_utf16().count(), 1_000);
        assert_eq!(value.chars().count(), 500);
    }

    #[test]
    fn normalize_match_label_uses_exact_js_letter_number_class() {
        // JS `[^\p{L}\p{N}]`: U+093F (Mc vowel sign, Other_Alphabetic) is a
        // separator even though `char::is_alphanumeric` keeps it; U+00B2
        // (No) is a number and stays.
        assert_eq!(normalize_match_label("क\u{093f}ख"), "क ख");
        assert_eq!(normalize_match_label("x\u{00b2}y"), "x\u{00b2}y");
        assert_eq!(normalize_match_label("  Save—Draft!!  "), "save draft");
    }

    #[test]
    fn collect_page_snapshot_filters_fast_click_targets_and_caps_elements() {
        let page = json!({
            "url": "https://example.test/",
            "documentTimeOrigin": 99.0,
            "title": "Settings",
            "text": "  Hello   world  ",
            "elements": [
                {"tagName": "button", "name": "Save draft", "innerText": "Save draft", "disabled": false},
                {"tagName": "button", "name": "Disabled", "innerText": "Disabled", "disabled": true},
                {"tagName": "button", "name": "Hidden", "innerText": "Hidden", "display": "none"},
                {"tagName": "a", "name": "Docs", "innerText": "Docs", "disabled": false},
            ],
            "dialogs": [
                {"tagName": "dialog", "title": "Confirm", "visible": true},
                {"tagName": "dialog", "title": "Closed", "visible": false},
            ]
        });
        let full = collect_page_snapshot(&page, None);
        assert_eq!(full["text"], "Hello world");
        assert_eq!(full["elements"].as_array().unwrap().len(), 3);
        assert_eq!(full["dialogs"].as_array().unwrap().len(), 1);

        let filtered = collect_page_snapshot(&page, Some("Click the Save draft button"));
        assert_eq!(filtered["text"], "");
        let matches = filtered["elements"].as_array().unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["name"], "Save draft");
    }

    #[test]
    fn collect_page_snapshot_uses_ts_nullish_name_and_role_chains() {
        // TS getName/guessRole use `??`: a present-but-blank aria-label wins
        // over the name attribute, and a present empty role stays empty. The
        // fast-click label then falls back to inner text, as in TS.
        let page = json!({
            "url": "https://example.test/",
            "elements": [
                {"tagName": "button", "aria-label": " ", "name": "Save", "innerText": "Save draft", "role": ""},
                {"tagName": "button", "aria-label": " ", "name": "Save", "innerText": "Other"},
            ],
        });
        let full = collect_page_snapshot(&page, None);
        assert_eq!(full["elements"].as_array().unwrap().len(), 2);
        assert_eq!(full["elements"][0]["name"], "");
        assert_eq!(full["elements"][0]["role"], "");
        // No dialogs key from the producer: no obstruction claim is invented.
        assert!(full.get("obstruction").is_none());

        let filtered = collect_page_snapshot(&page, Some("Click Save draft"));
        let matches = filtered["elements"].as_array().unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["text"], "Save draft");
    }

    #[test]
    fn collect_page_snapshot_summarizes_obstruction_from_supplied_dialogs() {
        let page = json!({
            "url": "https://example.test/",
            "elements": [],
            "dialogs": [
                {"tagName": "dialog", "title": "Confirm", "ariaModal": true, "visible": true},
                {"tagName": "dialog", "title": "Closed", "visible": false},
            ],
        });
        let full = collect_page_snapshot(&page, None);
        assert_eq!(full["obstruction"]["hasModal"], json!(true));
        assert_eq!(full["obstruction"]["dialogCount"], json!(1));
        assert_eq!(full["obstruction"]["activeDialogTitle"], json!("Confirm"));
        assert_eq!(
            full["obstruction"]["notes"][0],
            json!("1 dialog(s) visible.")
        );

        let passthrough = json!({
            "url": "https://example.test/",
            "elements": [],
            "dialogs": [],
            "obstruction": {"hasModal": false, "dialogCount": 0, "activeDialogTitle": null, "topLayer": [], "notes": ["producer"]},
        });
        let shaped = collect_page_snapshot(&passthrough, None);
        assert_eq!(shaped["obstruction"]["notes"][0], json!("producer"));
    }

    #[test]
    fn collect_page_snapshot_input_role_uses_producer_input_type() {
        // The producer serializes `el.type` as `inputType`; without a
        // role attribute a checkbox must still guess role "checkbox"
        // (TS guessRole), not "textbox".
        let page = json!({
            "url": "https://example.test/",
            "elements": [
                {"tagName": "input", "inputType": "checkbox", "name": "Agree", "innerText": ""},
                {"tagName": "input", "inputType": "text", "name": "Name", "innerText": ""},
                {"tagName": "input", "type": "checkbox", "name": "Legacy", "innerText": ""},
            ],
        });
        let full = collect_page_snapshot(&page, None);
        let elements = full["elements"].as_array().unwrap();
        assert_eq!(elements[0]["role"], "checkbox");
        assert_eq!(elements[1]["role"], "textbox");
        assert_eq!(elements[2]["role"], "checkbox");
    }

    #[test]
    fn collect_page_snapshot_body_text_bound_counts_utf16_units() {
        // TS `normalize(body.innerText).slice(0, 12000)`: 7000 astral chars
        // = 14000 units, bounded to 6000 whole emoji (12000 units).
        let page = json!({
            "url": "https://example.test/",
            "text": "\u{1F600}".repeat(7000),
            "elements": [],
        });
        let full = collect_page_snapshot(&page, None);
        let text = full["text"].as_str().unwrap();
        assert_eq!(text.encode_utf16().count(), 12_000);
        assert_eq!(text.chars().count(), 6_000);
        // JS `\s` normalization: BOM collapses as whitespace, U+0085 does not.
        let page = json!({
            "url": "https://example.test/",
            "text": "a\u{feff}\u{feff}b\u{85}c  d",
            "elements": [],
        });
        let full = collect_page_snapshot(&page, None);
        assert_eq!(full["text"], "a b\u{85}c d");
    }
}
