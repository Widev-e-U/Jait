//! Named and numeric HTML character references in text and quoted attributes.

pub(crate) fn decode_entities(value: &str, in_attribute: bool) -> String {
    static ENTITIES: std::sync::OnceLock<std::collections::BTreeMap<String, String>> =
        std::sync::OnceLock::new();
    let entities = ENTITIES.get_or_init(|| {
        serde_json::from_str(include_str!("html-named-entities.json")).expect("HTML named entities")
    });
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'&' {
            let character = value[index..].chars().next().expect("character");
            out.push(character);
            index += character.len_utf8();
            continue;
        }
        let start = index + 1;
        if bytes.get(start) == Some(&b'#') {
            let mut end = start + 1;
            let hex = matches!(bytes.get(end), Some(b'x' | b'X'));
            if hex {
                end += 1;
            }
            let digits = end;
            let mut code = 0u32;
            while let Some(digit) = bytes
                .get(end)
                .and_then(|b| (*b as char).to_digit(if hex { 16 } else { 10 }))
            {
                code = code
                    .saturating_mul(if hex { 16 } else { 10 })
                    .saturating_add(digit);
                end += 1;
            }
            if end > digits {
                const C1: [u32; 32] = [
                    0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030,
                    0x160, 0x2039, 0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d,
                    0x2022, 0x2013, 0x2014, 0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e,
                    0x178,
                ];
                if (0x80..=0x9f).contains(&code) {
                    code = C1[(code - 0x80) as usize];
                }
                out.push(if code == 0 {
                    '\u{fffd}'
                } else {
                    char::from_u32(code).unwrap_or('\u{fffd}')
                });
                index = end + usize::from(bytes.get(end) == Some(&b';'));
                continue;
            }
        } else {
            let mut end = start;
            while bytes.get(end).is_some_and(u8::is_ascii_alphanumeric) && end - start < 32 {
                end += 1;
            }
            if bytes.get(end) == Some(&b';') {
                end += 1;
            }
            let mut found = None;
            for candidate in (start + 1..=end).rev() {
                if let Some(replacement) = entities.get(&value[start..candidate]) {
                    let terminated = bytes[candidate - 1] == b';';
                    let ambiguous = bytes
                        .get(candidate)
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'=');
                    if terminated || !in_attribute || !ambiguous {
                        found = Some((candidate, replacement));
                    }
                    break;
                }
            }
            if let Some((end, replacement)) = found {
                out.push_str(replacement);
                index = end;
                continue;
            }
        }
        out.push('&');
        index += 1;
    }
    out
}
