//! Strict wire format for the Teams passkey request. Preserve the strings
//! verbatim because an active flow is selected by its exact start timestamp.
use regex::Regex;
use serde::{Deserialize, Deserializer};
use std::sync::LazyLock;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Request {
    pub started_at: String,
    #[serde(default, deserialize_with = "present_reference")]
    pub reference_id: Option<String>,
}

// Omission is allowed, but an explicit null must not select the default flow.
fn present_reference<'de, D: Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

fn valid_reference(raw: &str) -> bool {
    if raw == "00000000-0000-0000-0000-000000000000"
        || raw == "ffffffff-ffff-ffff-ffff-ffffffffffff"
    {
        return true;
    }
    raw.len() == 36
        && Uuid::parse_str(raw).is_ok_and(|id| {
            (1..=8).contains(&id.get_version_num()) && id.get_variant() == uuid::Variant::RFC4122
        })
}

pub(super) fn parse(bytes: &[u8]) -> Option<Request> {
    // Serde also accepts positional arrays for structs. This endpoint requires
    // an object. Deserialize it directly so duplicate fields are still visible.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let input: Request = serde_json::from_slice(bytes).ok()?;
    static UTC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-5][0-9](?:\.[0-9]+)?Z$")
            .expect("UTC timestamp syntax")
    });
    if !UTC.is_match(&input.started_at)
        || chrono::DateTime::parse_from_rfc3339(&input.started_at).is_err()
        || !input.reference_id.as_deref().is_none_or(valid_reference)
    {
        return None;
    }
    Some(input)
}
