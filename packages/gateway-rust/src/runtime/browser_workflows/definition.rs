//! The shared browser-workflows.ts contract. Both the template and its fully
//! resolved arguments must pass the same closed set of step shapes.
use crate::text::js_trim;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{([^{}]+)\}\}").unwrap());
const INVALID: &str = "Invalid browser workflow definition";
type Checked<T> = Result<T, &'static str>;

pub(super) fn shape(v: &Value, allowed: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())))
}

pub(super) fn string(v: &Value, min: usize, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| (min..=max).contains(&s.encode_utf16().count()))
}

fn unique_names(items: &[Value]) -> bool {
    let mut names = HashSet::new();
    items.len() <= 20
        && items.iter().all(|item| {
            let Some(name) = item["name"].as_str() else {
                return false;
            };
            name.len() <= 64
                && name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && names.insert(name)
        })
}

pub(super) fn valid_fields(fields: &Value) -> bool {
    fields.as_array().is_some_and(|items| {
        !items.is_empty()
            && unique_names(items)
            && items.iter().all(|f| {
                shape(f, &["name", "description", "type"])
                    && string(&f["description"], 1, 500)
                    && matches!(
                        f["type"].as_str(),
                        Some("string" | "strings" | "number" | "boolean")
                    )
            })
    })
}

pub(super) fn valid_step(step: &Value) -> bool {
    if !string(&step["label"], 1, 120) {
        return false;
    }
    let only = |fields: &[&str]| {
        step.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "action" | "label") || fields.contains(&k.as_str()))
        })
    };
    let selector = string(&step["selector"], 1, 1000);
    let text = |k: &str| string(&step[k], 1, 4000);
    match step["action"].as_str() {
        Some("open" | "navigate") => only(&["url"]) && text("url"),
        Some("click") => {
            // TS superRefine: exactly one of selector/target must be
            // non-empty after trim (`Boolean(x?.trim())` must differ). A
            // whitespace-only selector paired with a real target is valid;
            // present fields must still satisfy their length bounds.
            let non_blank = |key: &str| {
                step.get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|value| !js_trim(value).is_empty())
            };
            only(&["selector", "target"])
                && step.get("selector").is_none_or(|_| selector)
                && step.get("target").is_none_or(|t| string(t, 1, 500))
                && (non_blank("selector") != non_blank("target"))
        }
        Some("type") => only(&["selector", "text"]) && selector && text("text"),
        Some("select") => only(&["selector", "value"]) && selector && text("value"),
        Some("wait") => {
            only(&["selector", "timeoutMs"])
                && selector
                && step
                    .get("timeoutMs")
                    .is_none_or(|v| {
                        crate::text::js_unsigned_integer(v).is_some_and(|ms| (1..=30000).contains(&ms))
                    })
        }
        Some("snapshot") => only(&[]),
        Some("extract") => {
            only(&["instruction", "fields"]) && text("instruction") && valid_fields(&step["fields"])
        }
        Some("check") => {
            only(&["selector", "text"]) && selector && (step.get("text").is_none() || text("text"))
        }
        Some("checkpoint") => only(&["message"]) && text("message"),
        _ => false,
    }
}

fn visit(value: &mut Value, replace: &impl Fn(&str) -> Checked<Option<String>>) -> Checked<()> {
    match value {
        Value::Array(items) => {
            for item in items {
                visit(item, replace)?;
            }
        }
        Value::Object(object) => {
            for item in object.values_mut() {
                visit(item, replace)?;
            }
        }
        Value::String(s) => {
            if let Some(new) = replace(s)? {
                *s = new;
            }
        }
        _ => (),
    }
    Ok(())
}

pub(super) fn parse(mut def: Value) -> Checked<Value> {
    if !shape(
        &def,
        &["formatVersion", "name", "description", "inputs", "steps"],
    ) || def["formatVersion"] != 1
    {
        return Err(INVALID);
    }
    def["name"] = Value::String(js_trim(def["name"].as_str().ok_or(INVALID)?).to_owned());
    if def.get("description").is_none() {
        def["description"] = json!("");
    }
    if def.get("inputs").is_none() {
        def["inputs"] = json!([]);
    }
    let inputs = def["inputs"].as_array().ok_or(INVALID)?;
    if !string(&def["name"], 1, 120)
        || !string(&def["description"], 0, 2000)
        || !unique_names(inputs)
        || !inputs.iter().all(|i| {
            shape(i, &["name", "description", "default"])
                && string(&i["description"], 0, 500)
                && i.get("default").is_none_or(|v| string(v, 0, 4000))
        })
    {
        return Err(INVALID);
    }
    let names: HashSet<_> = inputs
        .iter()
        .map(|i| i["name"].as_str().unwrap().to_owned())
        .collect();
    let steps = def["steps"].as_array().ok_or(INVALID)?;
    if !(1..=100).contains(&steps.len())
        || steps[0]["action"] != "open"
        || !steps.iter().all(valid_step)
    {
        return Err(INVALID);
    }
    if def.to_string().encode_utf16().count() > 128000 {
        return Err("Workflow definition exceeds 128 KB");
    }
    visit(&mut def["steps"], &|s| {
        if SLOT.captures_iter(s).any(|cap| !names.contains(&cap[1])) {
            return Err("Unknown workflow input");
        }
        Ok(None)
    })?;
    Ok(def)
}

/// Expand exactly once. Bound each expansion *during* construction, even if a
/// long value occurs hundreds of times in a short template.
fn expand(s: &str, values: &HashMap<&str, &str>) -> Checked<Option<String>> {
    if !s.contains("{{") {
        return Ok(None);
    }
    let mut out = String::new();
    let mut offset = 0;
    for cap in SLOT.captures_iter(s) {
        let span = cap.get(0).unwrap();
        out.push_str(&s[offset..span.start()]);
        out.push_str(values.get(&cap[1]).ok_or("Unknown workflow input")?);
        if out.len() > 16000 {
            return Err("Resolved workflow value is too long");
        }
        offset = span.end();
    }
    out.push_str(&s[offset..]);
    Ok(Some(out))
}

pub(super) fn resolve(def: &Value, supplied: &Value) -> Checked<Vec<Value>> {
    let supplied = supplied.as_object().ok_or("Expected string inputs")?;
    let mut values = HashMap::new();
    for item in def["inputs"].as_array().ok_or(INVALID)? {
        let name = item["name"].as_str().ok_or(INVALID)?;
        let value = supplied.get(name).unwrap_or(&item["default"]);
        if !string(value, 0, 4000) {
            return Err("Provide a string for each workflow input");
        }
        values.insert(name, value.as_str().unwrap());
    }
    if supplied.keys().any(|k| !values.contains_key(k.as_str())) {
        return Err("Unknown workflow input");
    }
    let mut steps = def["steps"].as_array().ok_or(INVALID)?.clone();
    for step in &mut steps {
        visit(step, &|s| expand(s, &values))?;
        if !valid_step(step) {
            return Err("Invalid resolved workflow step");
        }
        if matches!(step["action"].as_str(), Some("open" | "navigate"))
            && !url::Url::parse(step["url"].as_str().ok_or(INVALID)?).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
            })
        {
            return Err("Workflow navigation requires an HTTP(S) URL without credentials");
        }
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn template() -> Value {
        json!({"formatVersion":1,"name":" Test ","inputs":[{"name":"a","description":"","default":"default"}],"steps":[
        {"action":"open","url":"https://example.test/","label":"Start"},
        {"action":"check","label":"Check","selector":"h1","text":"{{a}}"}]})
    }
    #[test]
    fn resolves_once_without_accepting_new_steps_or_properties() {
        let def = parse(template()).unwrap();
        assert_eq!(def["name"], "Test");
        assert_eq!(resolve(&def, &json!({})).unwrap()[1]["text"], "default");
        assert_eq!(
            resolve(&def, &json!({"a":"{{a}}"})).unwrap()[1]["text"],
            "{{a}}"
        );
        assert!(resolve(&def, &json!({"b":"unknown"})).is_err());
        assert!(resolve(&def, &json!({"a":""})).is_err());
        for (k, v) in [
            ("action", "terminal.run"),
            ("browserId", "other"),
            ("text", "{{bad}}"),
            ("selector", ""),
        ] {
            let mut def = template();
            def["steps"][1][k] = json!(v);
            assert!(parse(def).is_err());
        }
    }
    #[test]
    fn wait_step_timeout_accepts_integral_floats_like_zod_int() {
        // TS `z.number().int().min(1).max(30000)` accepts integral floats;
        // `as_u64` rejected every float lexeme in workflow definitions.
        let mut def = template();
        def["steps"][1] = json!({"action":"wait","label":"Wait","selector":"#x","timeoutMs":15000.0});
        assert!(parse(def).is_ok());
        let mut def = template();
        def["steps"][1] = json!({"action":"wait","label":"Wait","selector":"#x","timeoutMs":15000.5});
        assert!(parse(def).is_err());
    }
    #[test]
    fn click_step_requires_exactly_one_non_blank_selector_or_target() {
        let mut def = template();
        def["steps"][1] = json!({"action":"click","label":"Click","selector":" ","target":"Go"});
        assert!(parse(def).is_ok());
        let mut def = template();
        def["steps"][1] = json!({"action":"click","label":"Click","selector":"#go","target":" "});
        assert!(parse(def).is_ok());
        for step in [
            json!({"action":"click","label":"Click","selector":" "}),
            json!({"action":"click","label":"Click","selector":"#go","target":"Go"}),
            json!({"action":"click","label":"Click"}),
            json!({"action":"click","label":"Click","selector":""}),
        ] {
            let mut def = template();
            def["steps"][1] = step;
            assert!(parse(def).is_err());
        }
    }

    #[test]
    fn name_and_click_blank_checks_use_js_trim_like_zod() {
        // U+0085 NEXT LINE is whitespace to Rust `trim` but not to JS
        // `String.prototype.trim` (zod `.trim()`), so it must survive both
        // the stored workflow name and the click non-blank test.
        let mut def = template();
        def["name"] = json!("\u{85}Test\u{85}");
        assert_eq!(parse(def).unwrap()["name"], "\u{85}Test\u{85}");
        let mut def = template();
        def["steps"][1] = json!({"action":"click","label":"Click","selector":"\u{85}"});
        assert!(parse(def).is_ok());
    }

    #[test]
    fn rejects_credentials_invalid_urls_and_oversized_substitutions_before_effects() {
        let mut def = template();
        def["steps"][0]["url"] = json!("{{a}}");
        let def = parse(def).unwrap();
        for v in [
            "file:///etc/hosts",
            "https://someone:password@example.test",
            "data:text/plain,x",
            "about:blank",
        ] {
            assert!(resolve(&def, &json!({"a":v})).is_err());
        }
        let mut def = template();
        def["steps"][1]["text"] = json!("{{a}}".repeat(800));
        assert!(resolve(&parse(def).unwrap(), &json!({"a":"x".repeat(4000)})).is_err());
    }
}
