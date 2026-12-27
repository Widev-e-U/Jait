/// ECMAScript whitespace (Rust's Unicode whitespace differs at NEL/BOM).
pub fn js_whitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}
pub fn js_trim(value: &str) -> &str {
    value.trim_matches(js_whitespace)
}

/// JS RegExp `i`-flag Canonicalize (non-Unicode mode): fold each char by
/// its single-char Unicode uppercase; chars whose uppercase is not one
/// char (e.g. `ß`, ligatures) stay unfolded, exactly like the spec. This
/// folds `ſ`→`S` like JS, where ASCII-only lowering leaves it unfolded.
pub fn js_i_fold(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

/// Zod `.int()`-style unsigned integer param: JSON integers pass directly,
/// integral floats (`10.0` lexemes from LLM-produced args) pass like TS
/// `Number.isInteger`, and non-integral, negative, or non-number values
/// are rejected — where `Value::as_u64` alone rejects every float lexeme.
/// Callers apply their own min/max bounds.
pub fn js_unsigned_integer(value: &serde_json::Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(n);
    }
    let n = value.as_f64()?;
    // Casting u64::MAX to f64 rounds up to 2^64. Exclude it before the saturating cast.
    if n.fract() == 0.0 && (0.0..u64::MAX as f64).contains(&n) {
        Some(n as u64)
    } else {
        None
    }
}

/// `Number(string)` (`StringNumericLiteral`): empty/whitespace is `0`, `Infinity` and
/// base prefixes are accepted, and a base prefix may not carry a sign — `Number("+0x800")`
/// and `Number("-0b1")` are `NaN` because the sign is consumed by the decimal grammar
/// only. Anything else must be a plain decimal literal.
pub fn parse_js_number_string(raw: &str) -> f64 {
    let text = js_trim(raw);
    if text.is_empty() {
        return 0.0;
    }
    match text {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Radix literals are recognised before the sign is stripped, so a signed literal falls
    // through to the decimal grammar and is rejected there.
    if let Some(value) = parse_js_radix_literal(text) {
        return value;
    }
    let unsigned = match text.as_bytes().first() {
        Some(b'+' | b'-') => &text[1..],
        _ => text,
    };
    let mut digits = 0_usize;
    let mut saw_dot = false;
    let mut saw_exponent = false;
    let mut chars = unsigned.chars().peekable();
    while let Some(character) = chars.peek().copied() {
        match character {
            '0'..='9' => {
                digits += 1;
                chars.next();
            }
            '.' if !saw_dot && !saw_exponent => {
                saw_dot = true;
                chars.next();
            }
            'e' | 'E' if !saw_exponent && digits > 0 => {
                saw_exponent = true;
                chars.next();
                if matches!(chars.peek(), Some('+' | '-')) {
                    chars.next();
                }
                let mut exponent_digits = 0_usize;
                while let Some(digit) = chars.peek().copied() {
                    if digit.is_ascii_digit() {
                        exponent_digits += 1;
                        chars.next();
                    } else {
                        break;
                    }
                }
                if exponent_digits == 0 {
                    return f64::NAN;
                }
            }
            _ => return f64::NAN,
        }
    }
    if digits == 0 {
        return f64::NAN;
    }
    text.parse::<f64>().unwrap_or(f64::NAN)
}

/// The `0x` / `0o` / `0b` `StringIntegerLiteral` forms, converted exactly.
///
/// ECMAScript reads the digits as an arbitrary-precision integer and rounds once to the
/// nearest `f64`, so a fixed-width accumulator is wrong in two ways: it overflows for
/// literals above `u128` (`Number("0x" + "f".repeat(100))` is finite, ~2^400), and it
/// double-rounds. The digits are therefore collected as bits and rounded once at the
/// 53-bit mantissa boundary, half-to-even. `None` means "not a radix literal", which lets
/// the decimal grammar have the text.
fn parse_js_radix_literal(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'0' {
        return None;
    }
    // Both prefix cases are legal: probed `Number("0X10") === 16`, `Number("0O10") === 8`
    // and `Number("0B1") === 1`. A trailing sign or an interior non-digit still yields
    // NaN (`Number("0xg")`, `Number("+0x800")`), and a bare prefix is NaN (`Number("0x")`).
    let (radix, width) = match bytes[1] {
        b'x' | b'X' => (16_u32, 4_u32),
        b'o' | b'O' => (8, 3),
        b'b' | b'B' => (2, 1),
        _ => return None,
    };
    if bytes.len() == 2 {
        // A prefix with no digits is a malformed literal: `Number("0x")` is NaN.
        return Some(f64::NAN);
    }
    let mut bits: Vec<bool> = Vec::with_capacity(text.len() * 4);
    for character in text[2..].chars() {
        let Some(digit) = character.to_digit(radix) else {
            return Some(f64::NAN);
        };
        for shift in (0..width).rev() {
            bits.push((digit >> shift) & 1 == 1);
        }
    }
    let first_set = bits.iter().position(|bit| *bit).unwrap_or(bits.len());
    let significant = &bits[first_set..];
    if significant.is_empty() {
        return Some(0.0);
    }
    if significant.len() <= 53 {
        let mut value = 0_u64;
        for bit in significant {
            value = (value << 1) | u64::from(*bit);
        }
        return Some(value as f64);
    }
    let mut mantissa = 0_u64;
    for bit in &significant[..53] {
        mantissa = (mantissa << 1) | u64::from(*bit);
    }
    let rest_set = significant[54..].iter().any(|bit| *bit);
    if significant[53] && (rest_set || (mantissa & 1) == 1) {
        mantissa += 1;
    }
    let mut exponent = (significant.len() - 53) as i32;
    if mantissa == 1_u64 << 53 {
        mantissa >>= 1;
        exponent += 1;
    }
    Some((mantissa as f64) * 2_f64.powi(exponent))
}

/// JS `s.slice(0, max)` measured in UTF-16 code units. Where JS would keep a lone
/// surrogate, Rust `String` cannot, so it becomes U+FFFD.
pub fn utf16_truncate(s: &str, max: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(max).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::js_unsigned_integer;
    use serde_json::json;

    #[test]
    fn unsigned_integer_rejects_float_overflow() {
        let bound = 2_f64.powi(64);
        assert_eq!(js_unsigned_integer(&json!(u64::MAX)), Some(u64::MAX));
        assert_eq!(
            js_unsigned_integer(&json!(bound - 2048.0)),
            Some(u64::MAX - 2047)
        );
        assert_eq!(js_unsigned_integer(&json!(bound)), None);
        assert_eq!(js_unsigned_integer(&json!(bound * 2.0)), None);
        assert_eq!(js_unsigned_integer(&json!(-0.0)), Some(0));
        assert_eq!(js_unsigned_integer(&json!(1.5)), None);
    }
}
