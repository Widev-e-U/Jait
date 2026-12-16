//! A task can read only descendants of its path claims. A protected
//! directory also protects every descendant. Wildcards are segment-local
//! except for a complete ** component, which can span directories.
use super::{TaskClaims, workflow_path};
use wildmatch::WildMatch;
fn covers(keys: &[String], path: &str) -> bool {
    keys.iter().filter(|s| !s.starts_with("name:")).any(|s| {
        s == "."
            || s == path
            || path
                .strip_prefix(s)
                .is_some_and(|tail| tail.starts_with('/'))
    })
}
// The reference matcher treats ? as a single UTF-16 code unit. Encode
// surrogate units into distinct non-BMP characters for the wildcard library.
fn units(text: &str) -> std::borrow::Cow<'_, str> {
    if text.is_ascii() {
        return text.into();
    }
    text.encode_utf16()
        .map(|unit| {
            char::from_u32(u32::from(unit)).unwrap_or_else(|| {
                char::from_u32(0x10000 + u32::from(unit)).expect("surrogate mapped to a scalar")
            })
        })
        .collect::<String>()
        .into()
}
fn protected(entry: &str, path: &str) -> bool {
    if entry.starts_with("name:") {
        return false;
    }
    if entry == "." {
        return true;
    }
    let parts = path.split('/').collect::<Vec<_>>();
    let mut matched = vec![false; parts.len() + 1];
    matched[0] = true;
    for segment in entry.split('/') {
        if segment == "**" {
            for i in 1..matched.len() {
                matched[i] |= matched[i - 1];
            }
        } else {
            let glob = segment
                .contains(['*', '?'])
                .then(|| WildMatch::new(&units(segment)));
            for i in (0..parts.len()).rev() {
                matched[i + 1] = matched[i]
                    && glob
                        .as_ref()
                        .map_or_else(|| parts[i] == segment, |m| m.matches(&units(parts[i])));
            }
            matched[0] = false;
        }
    }
    matched[1..].iter().any(|ok| *ok)
}

impl TaskClaims {
    pub(crate) fn permits_write(&self, path: &str) -> bool {
        path != "."
            && workflow_path(path).as_deref() == Some(path)
            && covers(&self.writes, path)
            && !self.protects.iter().any(|p| protected(p, path))
    }
    pub(crate) fn has_writes(&self) -> bool {
        self.writes.iter().any(|p| !p.starts_with("name:"))
    }
    pub(crate) fn has_files(&self) -> bool {
        self.has_writes() || self.reads.iter().any(|p| !p.starts_with("name:"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_globs_cover_directories_and_use_js_code_units() {
        for (entry, path, want) in [
            ("**/tests", "tests/a.rs", true),
            ("**/tests", "nested/tests/a.rs", true),
            ("**/tests", "testsuite/a.rs", false),
            ("**/*.test.*", "src/a.test.ts", true),
            ("src/*.rs", "src/sub/a.rs", false),
            ("src/**/tests/**", "src/tests/fixture.txt", true),
            ("**/a?", "src/a📁", false),
            ("**/a??", "src/a📁", true),
            ("src/[abc]", "src/a", false),
            ("src/[abc]", "src/[abc]/nest", true),
            ("name:one", "name:one", false),
        ] {
            assert_eq!(protected(entry, path), want, "{entry} vs {path}");
        }
    }
    #[test]
    fn settings_and_git_internals_never_become_write_targets() {
        let claims = TaskClaims {
            writes: vec![".".into()],
            ..TaskClaims::default()
        };
        for path in [
            "../other",
            "a/.git/HEAD",
            "sub/.env.local",
            ".aws/credentials",
            "a/../b",
            "./foo",
            "./",
            "secret\\other",
            "name:foo",
        ] {
            assert!(!claims.permits_write(path), "{path}");
        }
        assert!(claims.permits_write("src/lib.rs"));
    }
}
