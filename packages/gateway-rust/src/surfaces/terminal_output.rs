//! Command-local output slices and bounded live tails for retained PTY chunks.
pub fn terminal_output_slice(
    buffer: &[String],
    chunk_count: usize,
    offset: f64,
    end: Option<f64>,
    lines: f64,
    trim_done: bool,
) -> String {
    let offset = if offset.is_finite() {
        offset.trunc().max(0.0)
    } else {
        0.0
    };
    let bounded = end.is_some_and(f64::is_finite);
    let end = if bounded {
        end.unwrap().trunc().max(offset)
    } else {
        chunk_count as f64
    };
    let retained_start = chunk_count.saturating_sub(buffer.len()) as f64;
    let offset_index = (offset - retained_start).clamp(0.0, buffer.len() as f64) as usize;
    let end_index = (end - retained_start)
        .min(buffer.len() as f64)
        .max(offset_index as f64) as usize;
    let start = if bounded {
        offset_index as f64
    } else if lines.is_nan() {
        f64::NAN
    } else {
        (end_index as f64 - lines).max(offset_index as f64)
    };
    // Empty command ranges cannot reconnect to a preceding partial line.
    if start == end_index as f64 {
        return String::new();
    }
    // ECMAScript slice truncates fractional indices and treats NaN as zero.
    let start_index = (start as usize).min(buffer.len());
    let mut output = if start_index <= end_index {
        buffer[start_index..end_index].concat()
    } else {
        String::new()
    };
    if trim_done && let Some(index) = output.rfind("\u{1b}]633;D") {
        output.truncate(index);
    }
    if start != offset_index as f64 || offset_index == 0 {
        return output;
    }
    let prefix = buffer[..offset_index].concat();
    let line_start = prefix.rfind(['\n', '\r']).map(|i| i + 1).unwrap_or(0);
    format!("{}{}", &prefix[line_start..], output)
}

/// Redact GitHub App credentials in a terminal stream without retaining token bodies.
#[derive(Default)]
pub(crate) struct TerminalOutputRedactor {
    prefix_fragment: String,
    in_token: bool,
}

impl TerminalOutputRedactor {
    pub(crate) fn push(&mut self, data: &str) -> String {
        const PREFIX: &str = "ghs_";
        let mut chunk = std::mem::take(&mut self.prefix_fragment);
        chunk.push_str(data);
        let mut pending = chunk.as_str();
        let mut output = String::new();
        while !pending.is_empty() {
            if self.in_token {
                pending = pending.trim_start_matches(|c: char| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '*' | '-')
                });
                if pending.is_empty() {
                    break;
                }
                self.in_token = false;
            }
            if let Some((before, after)) = pending.split_once(PREFIX) {
                output.push_str(before);
                output.push_str("[redacted GitHub App token]");
                pending = after;
                self.in_token = true;
                continue;
            }

            // Only a partial prefix can affect how the next chunk is read.
            let keep = (1..PREFIX.len())
                .rev()
                .find(|&length| pending.ends_with(&PREFIX[..length]))
                .unwrap_or(0);
            let (ready, fragment) = pending.split_at(pending.len() - keep);
            output.push_str(ready);
            self.prefix_fragment.push_str(fragment);
            break;
        }
        output
    }
}

#[cfg(test)]
mod redaction_tests {
    use super::TerminalOutputRedactor;

    #[test]
    fn terminal_redaction_preserves_split_ordinary_text_and_discards_token_body() {
        let mut redactor = TerminalOutputRedactor::default();
        assert_eq!(redactor.push("notes g"), "notes ");
        assert_eq!(redactor.push("h"), "");
        assert_eq!(redactor.push("x and gh"), "ghx and ");
        assert_eq!(
            redactor.push("s_fixture.payload."),
            "[redacted GitHub App token]"
        );
        assert_eq!(redactor.push("****"), "");
        assert_eq!(redactor.push("\r\n"), "\r\n");
    }
}
