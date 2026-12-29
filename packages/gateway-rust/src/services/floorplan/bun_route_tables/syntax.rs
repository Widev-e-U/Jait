use std::collections::{HashMap, HashSet};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind<'a> {
    Word(&'a str),
    Quoted(Option<&'a str>),
    Punctuation(u8),
}

struct Token<'a> {
    kind: Kind<'a>,
    line: u64,
    end: usize,
}

impl<'a> Token<'a> {
    fn key(&self) -> Option<&'a str> {
        match self.kind {
            Kind::Word(key) | Kind::Quoted(Some(key)) => Some(key),
            _ => None,
        }
    }

    fn is(&self, byte: u8) -> bool {
        self.kind == Kind::Punctuation(byte)
    }
}

fn word_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$')
}

fn word_byte(byte: u8) -> bool {
    word_start(byte) || byte.is_ascii_digit()
}

fn tokens(source: &str) -> Option<Vec<Token<'_>>> {
    use Kind::*;
    let bytes = source.as_bytes();
    let mut tokens = Vec::<Token<'_>>::new();
    let mut open = Vec::<(u8, usize)>::new();
    let mut index = 0;
    let mut line = 1;
    while let Some(&byte) = bytes.get(index) {
        let start = index;
        index += 1;
        let kind = match byte {
            b'\n' => {
                line += 1;
                continue;
            }
            byte if byte.is_ascii_whitespace() => continue,
            b'/' if bytes.get(index) == Some(&b'/') => {
                index = bytes[index..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |offset| index + offset);
                continue;
            }
            b'/' if bytes.get(index) == Some(&b'*') => {
                let body = &source[index + 1..];
                let end = body.find("*/")?;
                line += body.as_bytes()[..end]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count() as u64;
                index += end + 3;
                continue;
            }
            b'\'' | b'"' => {
                let mut escaped = false;
                while *bytes.get(index)? != byte {
                    match bytes[index] {
                        b'\n' | b'\r' => return None,
                        b'\\' => {
                            if !bytes.get(index + 1)?.is_ascii()
                                || matches!(bytes[index + 1], b'\n' | b'\r')
                            {
                                return None;
                            }
                            escaped = true;
                            index += 1;
                        }
                        _ => {}
                    }
                    index += 1;
                }
                let literal = (!escaped).then(|| &source[start + 1..index]);
                index += 1;
                Quoted(literal)
            }
            b'/' | b'`' | 0 => return None,
            byte if word_byte(byte) => {
                while bytes.get(index).is_some_and(|&byte| word_byte(byte)) {
                    index += 1;
                }
                Word(&source[start..index])
            }
            byte if byte.is_ascii() => Punctuation(byte),
            _ => return None,
        };
        let offset = tokens.len();
        match byte {
            b'{' => open.push((b'}', offset)),
            b'(' => open.push((b')', offset)),
            b'[' => open.push((b']', offset)),
            b'}' | b')' | b']' => {
                let (expected, matching) = open.pop()?;
                if byte != expected {
                    return None;
                }
                tokens[matching].end = offset + 1;
            }
            _ => {}
        }
        tokens.push(Token {
            kind,
            line,
            end: offset + 1,
        });
    }
    open.is_empty().then_some(tokens)
}

struct Entry<'a> {
    key: &'a str,
    line: u64,
    value: Range<usize>,
}

fn object<'a>(tokens: &[Token<'a>], value: Range<usize>) -> Option<Vec<Entry<'a>>> {
    let opening = tokens.get(value.start)?;
    if !opening.is(b'{') || opening.end != value.end {
        return None;
    }
    let close = value.end - 1;
    let mut cursor = value.start + 1;
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    while cursor < close {
        let key = tokens[cursor].key()?;
        if !seen.insert(key) || !tokens.get(cursor + 1)?.is(b':') {
            return None;
        }
        let start = cursor + 2;
        let mut end = start;
        while end < close && !tokens[end].is(b',') {
            end = tokens[end].end;
        }
        if end == start {
            return None;
        }
        entries.push(Entry {
            key,
            line: tokens[cursor].line,
            value: start..end,
        });
        cursor = end + 1;
    }
    Some(entries)
}

fn property<'a, 'b>(entries: &'b [Entry<'a>], key: &str) -> Option<&'b Entry<'a>> {
    entries.iter().find(|entry| entry.key == key)
}

pub(in super::super) struct FetchBody<'a> {
    pub line: u64,
    pub method: &'a str,
    pub url: &'a str,
    pub body: &'a str,
}

fn unshadowed_fetch_tokens(source: &str) -> Option<Vec<Token<'_>>> {
    use Kind::*;
    let tokens = tokens(source)?;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            Word("fetch") => {
                let previous = index.checked_sub(1).and_then(|i| tokens.get(i))?;
                if previous.kind != Word("await")
                    || !tokens.get(index + 1).is_some_and(|next| next.is(b'('))
                {
                    return None;
                }
            }
            Word("eval" | "Function" | "with")
            | Quoted(None | Some("fetch"))
            | Punctuation(b'\\') => return None,
            _ => {}
        }
    }

    Some(tokens)
}

/// Recognize a single awaited Fetch statement on a line. Keep the existing
/// scan if the destination segment could also come from elsewhere in the file.
pub(in super::super) fn literal_fetch_bodies(source: &str) -> Option<Vec<FetchBody<'_>>> {
    let tokens = unshadowed_fetch_tokens(source)?;
    let mut found = Vec::new();
    let mut start = 0;
    for line in tokens.chunk_by(|left, right| left.line == right.line) {
        let end = start + line.len();
        if let Some(call) = literal_fetch_body(&tokens, start..end) {
            let segment = &call.body[1..];
            if source.match_indices(segment).nth(1).is_none() {
                found.push(call);
            }
        }
        start = end;
    }
    Some(found)
}

fn literal_fetch_options<'a>(
    tokens: &[Token<'a>],
    range: Range<usize>,
) -> Option<(u64, &'a str, Vec<Entry<'a>>)> {
    use Kind::*;
    let [await_kw, fetch, paren, url, comma, .., close, semicolon] = &tokens[range.clone()] else {
        return None;
    };
    if await_kw.kind != Word("await")
        || fetch.kind != Word("fetch")
        || !paren.is(b'(')
        || paren.end != range.end - 1
        || !comma.is(b',')
        || !close.is(b')')
        || !semicolon.is(b';')
    {
        return None;
    }
    let Quoted(Some(url)) = url.kind else {
        return None;
    };
    Some((
        await_kw.line,
        url,
        object(tokens, range.start + 5..range.end - 2)?,
    ))
}

fn string_property<'a>(tokens: &[Token<'a>], entries: &[Entry<'a>], key: &str) -> Option<&'a str> {
    match &tokens[property(entries, key)?.value.clone()] {
        [
            Token {
                kind: Kind::Quoted(Some(value)),
                ..
            },
        ] => Some(*value),
        _ => None,
    }
}

fn literal_fetch_body<'a>(tokens: &[Token<'a>], range: Range<usize>) -> Option<FetchBody<'a>> {
    let (line, url, fields) = literal_fetch_options(tokens, range)?;
    if fields.len() != 2 {
        return None;
    }
    let method = string_property(tokens, &fields, "method")?;
    let body = string_property(tokens, &fields, "body")?;
    if !matches!(method, "POST" | "PUT" | "PATCH" | "DELETE")
        || url == body
        || !url
            .strip_prefix('/')
            .is_some_and(|path| path.split('/').all(path_segment))
        || !body.strip_prefix('/').is_some_and(path_segment)
    {
        return None;
    }
    Some(FetchBody {
        line,
        method,
        url,
        body,
    })
}

pub(in super::super) fn literal_path(path: &str) -> bool {
    path.strip_prefix('/')
        .is_some_and(|path| path.split('/').all(path_segment))
}

pub(in super::super) fn explicit_fetch_paths(source: &str) -> Option<Vec<(u64, &str)>> {
    let tokens = unshadowed_fetch_tokens(source)?;
    let mut found = Vec::new();
    let mut start = 0;
    for line in tokens.chunk_by(|left, right| left.line == right.line) {
        let end = start + line.len();
        if let Some((line, url, fields)) = literal_fetch_options(&tokens, start..end)
            && fields.len() == 1
            && matches!(
                string_property(&tokens, &fields, "method"),
                Some("GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS")
            )
            && literal_path(url)
        {
            found.push((line, url));
        }
        start = end;
    }
    Some(found)
}

/// Recognize a plain Express app module with literal route registrations.
pub(in super::super) fn express_all_routes(source: &str) -> Option<Vec<(u64, &str)>> {
    use Kind::*;
    let tokens = tokens(source)?;
    let [
        import,
        binding,
        from,
        module,
        delimiter,
        declaration,
        app,
        equals,
        factory,
        open,
        close,
        end,
        ..,
    ] = &tokens[..]
    else {
        return None;
    };
    let (Word(binding), Word(app)) = (binding.kind, app.kind) else {
        return None;
    };
    if import.kind != Word("import")
        || from.kind != Word("from")
        || module.kind != Quoted(Some("express"))
        || !delimiter.is(b';')
        || declaration.kind != Word("const")
        || app == binding
        || !equals.is(b'=')
        || factory.kind != Word(binding)
        || !open.is(b'(')
        || !close.is(b')')
        || !end.is(b';')
    {
        return None;
    }

    let mut found = Vec::new();
    let mut cursor = 12;
    while cursor < tokens.len() {
        let [receiver, dot, method, open, route, comma, ..] = &tokens[cursor..] else {
            return None;
        };
        let Quoted(Some(path)) = route.kind else {
            return None;
        };
        if receiver.kind != Word(app)
            || !dot.is(b'.')
            || !matches!(
                method.kind,
                Word("get" | "head" | "post" | "put" | "patch" | "delete" | "options" | "all")
            )
            || !open.is(b'(')
            || !comma.is(b',')
            || !literal_path(path)
            || open.end <= cursor + 7
            || !tokens.get(open.end).is_some_and(|end| end.is(b';'))
            || tokens[cursor + 6..open.end - 1].iter().any(|token| {
                matches!(token.kind, Word("eval" | "Function" | "with"))
                    || token.kind == Word(app)
                    || token.kind == Word(binding)
            })
        {
            return None;
        }
        if method.kind == Word("all") {
            found.push((receiver.line, path));
        }
        cursor = open.end + 1;
    }
    Some(found)
}

fn path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn routes<'a>(tokens: &[Token<'a>], entries: &[Entry<'a>]) -> Option<Vec<Entry<'a>>> {
    if let Some(routes) = property(entries, "routes") {
        return object(tokens, routes.value.clone());
    }
    Some(Vec::new())
}

fn add_paths<'a>(found: &mut Vec<(u64, &'a str)>, routes: Vec<Entry<'a>>) {
    found.extend(
        routes
            .into_iter()
            .filter(|entry| entry.key.starts_with('/'))
            .map(|entry| (entry.line, entry.key)),
    );
}

/// Identify paths from unused local configuration and nested development options.
/// A dynamic server argument or an object form we cannot attribute leaves the file alone.
pub(super) fn unrelated_paths(source: &str) -> Option<HashSet<(u64, &str)>> {
    use Kind::*;
    if !source.contains("Bun.serve") {
        return None;
    }
    let tokens = tokens(source)?;
    let mut words = HashMap::<_, usize>::new();
    let mut literals = HashMap::<_, usize>::new();
    for token in &tokens {
        match token.kind {
            Word(word) => *words.entry(word).or_default() += 1,
            Quoted(Some(text)) => *literals.entry((token.line, text)).or_default() += 1,
            _ => {}
        }
    }
    if words.contains_key("eval") || words.contains_key("Function") {
        return None;
    }

    let mut unrelated = Vec::new();
    let mut saw_served_table = false;
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != Word("Bun") {
            continue;
        }
        let rest = tokens.get(index + 1..)?;
        if rest.first()?.is(b'.') && rest.get(1)?.kind == Word("file") {
            continue;
        }
        let dot = rest.first()?;
        let serve = rest.get(1)?;
        let open = rest.get(2)?;
        let argument = rest.get(3)?;
        if !dot.is(b'.')
            || serve.kind != Word("serve")
            || !open.is(b'(')
            || index
                .checked_sub(1)
                .is_some_and(|previous| tokens[previous].is(b'.'))
            || argument.end != open.end.checked_sub(1)?
        {
            return None;
        }
        let entries = object(&tokens, index + 4..argument.end)?;
        saw_served_table |= routes(&tokens, &entries)?
            .iter()
            .any(|entry| entry.key.starts_with('/'));
        if let Some(development) = property(&entries, "development") {
            if tokens[development.value.start].is(b'{') {
                let nested = object(&tokens, development.value.clone())?;
                add_paths(&mut unrelated, routes(&tokens, &nested)?);
            }
        }
    }
    if !saw_served_table {
        return None;
    }

    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        let statement = index == 0 || tokens[index - 1].is(b';');
        if statement && token.kind == Word("const") {
            if let Some([name, equals, opening]) = tokens.get(index + 1..index + 4) {
                if let Word(name) = name.kind {
                    if words.get(name) == Some(&1)
                        && equals.is(b'=')
                        && opening.is(b'{')
                        && tokens.get(opening.end).is_some_and(|next| next.is(b';'))
                    {
                        if let Some(entries) = object(&tokens, index + 3..opening.end) {
                            if let Some(routes) = routes(&tokens, &entries) {
                                add_paths(&mut unrelated, routes);
                            }
                        }
                    }
                }
            }
        }
        index = token.end;
    }

    Some(
        unrelated
            .into_iter()
            .filter(|path| literals.get(path) == Some(&1))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: &str =
        "Bun.serve({ routes: { '/live': { GET: handler }, '/asset': Bun.file('x') } });";
    const PREVIEW: &str = "const preview = { routes: { '/preview': { GET: handler } } };";

    #[test]
    fn only_finds_unrelated_literals() {
        let source = format!(
            "{PREVIEW}\n{LIVE}\nBun.serve({{ development: {{ routes: {{ '/nested': handler }} }}, fetch: handler }});"
        );
        assert_eq!(
            unrelated_paths(&source).unwrap(),
            HashSet::from([(1, "/preview"), (3, "/nested")])
        );
    }

    #[test]
    fn preserves_ambiguity_and_offers_no_correction_from_strings() {
        let referenced = format!("{PREVIEW}\n{LIVE}\nconsume(preview);");
        let duplicated = format!("{PREVIEW} consume('/preview');\n{LIVE}");
        let comment = format!("/*{PREVIEW}*/\n{LIVE}");
        let nested = format!("function x() {{ {PREVIEW} }}\n{LIVE}");
        let exported = format!("export {PREVIEW}\n{LIVE}");
        for source in [referenced, duplicated, comment, nested, exported] {
            assert!(unrelated_paths(&source).unwrap().is_empty(), "{source}");
        }
        for source in [
            format!("{PREVIEW}\n{LIVE}\nBun.serve(options);"),
            format!("{PREVIEW}\nBun.serve({{...preview, routes: {{ '/live': handler }} }});"),
            format!("{PREVIEW}\nconst fake = \"{LIVE}\";"),
            format!("{PREVIEW}\nconst handle = Bun.serve;\n{LIVE}"),
        ] {
            assert!(unrelated_paths(&source).is_none(), "{source}");
        }
    }
}

fn identifier<'a>(token: &Token<'a>) -> Option<&'a str> {
    match token.kind {
        Kind::Word(name) if name.bytes().next().is_some_and(word_start) => Some(name),
        _ => None,
    }
}

fn plain_script_tokens(source: &str) -> Option<Vec<Token<'_>>> {
    // Preserve sources whose identifiers or line boundaries the tokenizer cannot
    // account for, including escaped JavaScript identifiers.
    if !source.is_ascii()
        || source.contains('\\')
        || source
            .bytes()
            .enumerate()
            .any(|(index, byte)| byte == b'\r' && source.as_bytes().get(index + 1) != Some(&b'\n'))
    {
        return None;
    }

    tokens(source)
}

pub(in super::super) fn single_named_import(source: &str) -> Option<(&str, &str)> {
    // The pinned extractor also searches quoted text for these markers.
    if source.matches("import").count() != 1
        || source.matches("from").count() != 1
        || source.contains("require")
    {
        return None;
    }
    let tokens = plain_script_tokens(source)?;
    let [start, open, binding, close, from, path, end] = tokens.get(..7)? else {
        return None;
    };
    let Kind::Quoted(Some(path)) = path.kind else {
        return None;
    };
    if start.kind != Kind::Word("import")
        || !open.is(b'{')
        || !close.is(b'}')
        || from.kind != Kind::Word("from")
        || !end.is(b';')
    {
        return None;
    }
    Some((identifier(binding)?, path))
}

pub(in super::super) fn literal_only_call_names(source: &str) -> Option<HashSet<&str>> {
    let tokens = plain_script_tokens(source)?;
    let identifiers: HashSet<_> = tokens.iter().filter_map(identifier).collect();
    let mut calls = HashSet::new();
    for token in &tokens {
        let Kind::Quoted(Some(literal)) = token.kind else {
            continue;
        };
        let mut end = 0;
        while let Some(&first) = literal.as_bytes().get(end) {
            let start = end;
            end += 1;
            if !word_byte(first) {
                continue;
            }
            while literal
                .as_bytes()
                .get(end)
                .is_some_and(|&byte| word_byte(byte))
            {
                end += 1;
            }
            if word_start(first)
                && end - start <= 201
                && (start == 0 || literal.as_bytes()[start - 1] != b'.')
                && literal[end..]
                    .trim_start_matches(|character: char| character.is_ascii_whitespace())
                    .starts_with('(')
            {
                let name = &literal[start..end];
                if !identifiers.contains(name) {
                    calls.insert(name);
                }
            }
        }
    }
    Some(calls)
}

#[cfg(test)]
mod nuxt_tests {
    use super::*;

    #[test]
    fn distinguishes_quoted_calls_from_identifiers_and_other_text() {
        let quoted = "export const help = \"Try useProjects () and obj.useOther()\";\r\n";
        assert_eq!(
            literal_only_call_names(quoted),
            Some(HashSet::from(["useProjects"]))
        );
        for source in [
            "const help = \"useProjects()\"; useProjects();",
            "const help = \"useProjects()\"; const load = useProjects;",
            "const help = \"useProjects\";",
            "const help = \"000useProjects()\";",
            "const help = \"otheruseProjects()\";",
            "// useProjects()",
        ] {
            assert!(
                !literal_only_call_names(source)
                    .unwrap()
                    .contains("useProjects"),
                "{source}"
            );
        }
    }

    #[test]
    fn preserves_ambiguous_javascript_syntax() {
        for source in [
            r#"const help = "useProjects()"; \u0075seProjects();"#,
            "const help = \"useProjects()\"; const real = `x ${useProjects()}`;",
            "const help = \"useProjects()\"; const pattern = /other/;",
            "const help = \"useProjects()\"; // comment\ruseProjects();",
            "const help = \"useProjects()\"; // comment\u{2028}useProjects();",
        ] {
            assert_eq!(literal_only_call_names(source), None, "{source}");
        }
    }
}

// Accept only modules made of function declarations and local named exports.
pub(in super::super) fn private_serverless_functions(source: &str) -> Option<HashSet<&str>> {
    let tokens = tokens(source)?;
    let mut declarations = HashSet::new();
    let mut exposed = HashSet::new();
    let mut externals = HashSet::new();
    let mut offset = 0;
    while let Some(token) = tokens.get(offset) {
        if token.is(b';') {
            offset += 1;
            continue;
        }
        let exported = token.kind == Kind::Word("export");
        offset += usize::from(exported);
        if exported && tokens.get(offset)?.is(b'{') {
            let close = tokens.get(offset)?.end - 1;
            offset += 1;
            while offset < close {
                let local = identifier(tokens.get(offset)?)?;
                offset += 1;
                let public = if tokens.get(offset)?.kind == Kind::Word("as") {
                    let name = identifier(tokens.get(offset + 1)?)?;
                    offset += 2;
                    name
                } else {
                    local
                };
                if !externals.insert(public) {
                    return None;
                }
                exposed.insert(local);
                if offset < close {
                    if !tokens.get(offset)?.is(b',') {
                        return None;
                    }
                    offset += 1;
                }
            }
            offset = close + 1;
            if tokens
                .get(offset)
                .is_some_and(|token| token.kind == Kind::Word("from"))
            {
                return None;
            }
            continue;
        }
        let start = tokens.get(offset)?;
        if start.kind == Kind::Word("async") {
            offset += 1;
            if tokens.get(offset)?.line != start.line {
                return None;
            }
        }
        if tokens.get(offset)?.kind != Kind::Word("function") {
            return None;
        }
        let name = identifier(tokens.get(offset + 1)?)?;
        let params = tokens.get(offset + 2)?;
        let body = tokens.get(params.end)?;
        if !params.is(b'(') || !body.is(b'{') || !declarations.insert(name) {
            return None;
        }
        if exported {
            if !externals.insert(name) {
                return None;
            }
            exposed.insert(name);
        }
        offset = body.end;
    }
    if externals.is_empty() || !exposed.is_subset(&declarations) {
        return None;
    }
    Some(
        declarations
            .into_iter()
            .filter(|name| !exposed.contains(name) && !externals.contains(name))
            .collect(),
    )
}

#[cfg(test)]
mod serverless_tests {
    use super::*;
    #[test]
    fn only_a_proven_private_function_can_be_omitted() {
        let source = "export function current() {}\nfunction removed() { return 1; }";
        assert_eq!(
            private_serverless_functions(source),
            Some(HashSet::from(["removed"]))
        );
        let alias = "function current() {}\nfunction privateFn() {}\nfunction aliased() {}\nexport { current, aliased as live };";
        assert_eq!(
            private_serverless_functions(alias),
            Some(HashSet::from(["privateFn"]))
        );
    }
    #[test]
    fn unsupported_or_ambiguous_modules_retain_all_routes() {
        for source in [
            "function hidden() {}\nexport { other } from './other';",
            "function hidden() {}\nexport * from './other';",
            "function hidden() {}\nmodule.exports = { hidden };",
            "function hidden() {}\nexport const handler = wrap(hidden);",
            "function hidden() {}\nexport { missing };",
            "function hidden() {}",
            "function hidden() {}\nexport function hidden() {}",
        ] {
            assert_eq!(private_serverless_functions(source), None, "{source}");
        }
    }
}
