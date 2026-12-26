//! Presentation-only extraction of a single tool from an ACP Code Mode call.
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use super::acp_provider::JaitMcpCall;
use crate::tools::tool_names::parse_jait_mcp_tool_reference;

type ResolveName<'a> = dyn Fn(Option<&str>, &str) -> String + 'a;

pub(super) fn describe(
    update: &Value,
    direct: Option<&JaitMcpCall>,
    resolve: &ResolveName<'_>,
) -> Option<JaitMcpCall> {
    let gateway_script = direct.is_some_and(|call| call.tool == "tools.execute");
    if direct.is_some() && !gateway_script {
        return None;
    }
    if let Some(entries) = result_calls(&update["rawOutput"], 0) {
        let mut calls = Vec::new();
        for entry in entries {
            let Some(name) = ["tool", "name", "toolName"]
                .into_iter()
                .find_map(|key| entry[key].as_str())
            else {
                continue;
            };
            let name = name.trim();
            let tool = if matches!(name, "search" | "tools.search") {
                "tools.search".to_owned()
            } else if let Some((server, name)) = code_mode_reference(name) {
                resolve(Some(server), name)
            } else {
                continue;
            };
            let args = ["input", "args", "arguments"]
                .into_iter()
                .find_map(|key| {
                    let value = &entry[key];
                    value.as_object().cloned().or_else(|| {
                        serde_json::from_str::<Map<String, Value>>(value.as_str()?).ok()
                    })
                })
                .unwrap_or_default();
            let call = JaitMcpCall { tool, args };
            if !calls.contains(&call) {
                calls.push(call);
            }
        }
        // Discovery can accompany a single operation in the same script.
        if calls.iter().any(|call| call.tool != "tools.search") {
            calls.retain(|call| call.tool != "tools.search");
        }
        return (calls.len() == 1).then(|| calls.remove(0));
    }

    let input = &update["rawInput"];
    let args = direct.map(|call| &call.args).or_else(|| input.as_object());
    let code = args
        .and_then(|args| args.get("code").or_else(|| args.get("Code")))
        .and_then(Value::as_str)
        .or_else(|| input.as_str())?;
    if code.len() > 1_000_000 {
        return None;
    }
    script_call(code, gateway_script, resolve)
}

fn code_mode_reference(name: &str) -> Option<(&'static str, &str)> {
    let dotted = name.strip_prefix("tools.").unwrap_or(name);
    for server in ["jait_core", "jait"] {
        if let Some(tool) = dotted
            .strip_prefix(server)
            .and_then(|rest| rest.strip_prefix('.'))
            && !tool.is_empty()
        {
            return Some((server, tool));
        }
    }
    parse_jait_mcp_tool_reference(name)
}

fn result_calls(value: &Value, depth: usize) -> Option<Vec<Value>> {
    if depth > 4 {
        return None;
    }
    let parsed;
    let record = if let Some(text) = value.as_str() {
        parsed = serde_json::from_str::<Value>(text).ok()?;
        parsed.as_object()?
    } else {
        value.as_object()?
    };
    if let Some(calls) = record
        .get("toolCalls")
        .or_else(|| {
            record
                .get("metadata")
                .and_then(|metadata| metadata.get("toolCalls"))
        })
        .and_then(Value::as_array)
        .filter(|calls| !calls.is_empty())
    {
        return Some(calls.clone());
    }
    ["result", "data", "metadata"]
        .into_iter()
        .find_map(|key| result_calls(record.get(key)?, depth + 1))
}

// Tokenize strings and comments before looking for call syntax, so text inside
// either cannot masquerade as an invocation. The lexer never executes code.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)//[^\r\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|[A-Za-z_$][A-Za-z0-9_$]*|[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?|[^\s]"#)
        .expect("valid Code Mode token pattern")
});

fn script_call(code: &str, gateway_script: bool, resolve: &ResolveName<'_>) -> Option<JaitMcpCall> {
    let tokens: Vec<_> = TOKEN
        .find_iter(code)
        .map(|token| token.as_str())
        .filter(|token| !token.starts_with("//") && !token.starts_with("/*"))
        .collect();
    let mut operations = Vec::new();
    let mut searches = Vec::new();
    for index in 0..tokens.len() {
        if index > 0 && tokens[index - 1] == "." {
            continue;
        }
        match &tokens[index..] {
            [
                "tools",
                ".",
                server @ ("jait" | "jait_core"),
                ".",
                name,
                "(",
                args @ ..,
            ] => {
                operations.push((resolve(Some(server), name), args));
            }
            ["call", "(", name, ",", args @ ..] if gateway_script => {
                operations.push((resolve(None, &literal_string(name)?), args));
            }
            ["tools", "[", name, "]", "(", args @ ..] if gateway_script => {
                operations.push((resolve(None, &literal_string(name)?), args));
            }
            ["search", "(", args @ ..] => searches.push(("tools.search".into(), args)),
            ["call", "(", ..] | ["tools", "[", ..] if gateway_script => return None,
            _ => {}
        }
    }
    let &[(ref tool, mut args)] = (if operations.is_empty() {
        &searches
    } else {
        &operations
    })
    .as_slice() else {
        return None;
    };
    let Value::Object(object) = literal(&mut args, 0)? else {
        return None;
    };
    // Reject expressions that merely begin with an object literal.
    if !matches!(args, [")", ..] | [",", ")", ..]) {
        return None;
    }
    Some(JaitMcpCall {
        tool: tool.clone(),
        args: object,
    })
}

fn take<'a>(tokens: &mut &[&'a str]) -> Option<&'a str> {
    let (token, rest) = tokens.split_first()?;
    *tokens = rest;
    Some(token)
}

fn literal(tokens: &mut &[&str], depth: usize) -> Option<Value> {
    if depth > 64 {
        return None;
    }
    let token = take(tokens)?;
    // Rune map/tuple literals carry a `#` sigil (`#{path: "x"}`); the
    // gateway's own Code Mode scripts use it, so presentation extraction
    // accepts it alongside the JavaScript `{...}` form.
    let token = if token == "#" { take(tokens)? } else { token };
    let closing = match token {
        "{" => "}",
        "[" => "]",
        _ => {
            return literal_string(token).map(Value::String).or_else(
                || match serde_json::from_str(token).ok()? {
                    value @ (Value::Bool(_) | Value::Null | Value::Number(_)) => Some(value),
                    _ => None,
                },
            );
        }
    };
    let mut object = Map::new();
    let mut array = Vec::new();
    while tokens.first().copied()? != closing {
        if token == "{" {
            let key = take(tokens)?;
            let key = literal_string(key).or_else(|| {
                key.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$'))
                    .then(|| key.to_owned())
            })?;
            if take(tokens)? != ":" {
                return None;
            }
            object.insert(key, literal(tokens, depth + 1)?);
        } else {
            array.push(literal(tokens, depth + 1)?);
        }
        if tokens.first().copied()? == closing {
            break;
        }
        if take(tokens)? != "," {
            return None;
        }
    }
    take(tokens)?;
    Some(if token == "{" {
        Value::Object(object)
    } else {
        Value::Array(array)
    })
}

fn literal_string(token: &str) -> Option<String> {
    let quote = token.chars().next()?;
    if !matches!(quote, '\'' | '"' | '`') || token.len() < 2 || !token.ends_with(quote) {
        return None;
    }
    let mut chars = token[1..token.len() - 1].chars().peekable();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        let c = match c {
            '$' if quote == '`' && chars.peek() == Some(&'{') => return None,
            '\n' | '\r' if quote != '`' => return None,
            '\\' => match chars.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'v' => '\u{b}',
                '0' if !chars.peek().is_some_and(char::is_ascii_digit) => '\0',
                '\n' => continue,
                '\r' => {
                    chars.next_if_eq(&'\n');
                    continue;
                }
                escape @ ('u' | 'x') => {
                    let count = if escape == 'u' { 4 } else { 2 };
                    let digits: String = chars.by_ref().take(count).collect();
                    if digits.len() != count {
                        return None;
                    }
                    char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?
                }
                digit if digit.is_ascii_digit() => return None,
                other => other,
            },
            other => other,
        };
        text.push(c);
    }
    Some(text)
}
