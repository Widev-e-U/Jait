//! Native prompt resolution. Prose is embedded immutable data; all selection,
//! context assembly, filesystem loading and UTF-16 bounds execute in Rust.
use jait_gateway_core::{
    contracts::bounded_json::Utf16Text,
    text::{js_trim, js_whitespace},
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{Arc, LazyLock},
};

fn assets() -> &'static Value {
    static DATA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("assets.json")).expect("embedded prompt assets")
    });
    &DATA
}
fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}
fn constant(key: &str) -> &'static str {
    text(&assets()["constants"][key])
}
pub fn default_identity() -> &'static str {
    constant("identity")
}
pub fn default_safety() -> &'static str {
    constant("safety")
}
pub fn default_reminder() -> &'static str {
    constant("reminder")
}
pub fn shared(key: &str) -> Option<&'static str> {
    assets()["shared"].get(key).and_then(Value::as_str)
}
pub fn mode_instructions(mode: &str) -> &'static str {
    text(&assets()["modes"][mode])
}
pub fn response_style(style: &str) -> Option<&'static str> {
    assets()["styles"][style].as_str()
}
pub fn is_response_style(style: &str) -> bool {
    ["normal", "simple", "caveman", "caveman-ultra"].contains(&style)
}
/// The `<responseStyle>` block for a style. The default style has no block.
pub fn response_style_block(style: Option<&str>) -> Option<String> {
    let text = response_style(style?)?;
    Some(format!("<responseStyle>\n{text}\n</responseStyle>"))
}
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEndpoint {
    pub model: String,
    pub base_url: String,
    pub backend: Option<String>,
}
pub trait AgentPrompt: Send + Sync {
    fn name(&self) -> &str;
    fn family_prefixes(&self) -> Vec<&str> {
        vec![]
    }
    fn matches_model(&self, _endpoint: &ModelEndpoint) -> bool {
        false
    }
    fn system(&self, mode: &str, endpoint: &ModelEndpoint) -> String;
    fn reminder(&self, _mode: &str, _endpoint: &ModelEndpoint) -> Option<String> {
        None
    }
    fn identity(&self, _endpoint: &ModelEndpoint) -> Option<String> {
        None
    }
    fn safety(&self, _endpoint: &ModelEndpoint) -> Option<String> {
        None
    }
    fn internal(&self) -> bool {
        false
    }
}
pub struct BuiltinPrompt {
    name: String,
}
impl BuiltinPrompt {
    pub fn named(name: &str) -> Option<Self> {
        assets()["resolvers"]
            .as_array()?
            .iter()
            .any(|r| r["name"] == name)
            .then(|| Self { name: name.into() })
    }
    fn data(&self) -> &Value {
        assets()["resolvers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == self.name)
            .unwrap()
    }
    fn variant(&self, endpoint: &ModelEndpoint) -> &Value {
        let model = endpoint.model.to_lowercase();
        let variant = match self.name.as_str() {
            "anthropic"
                if ["claude-sonnet-4", "claude-sonnet-4-20250514"].contains(&model.as_str()) =>
            {
                "sonnet4"
            }
            "anthropic" if model.contains("4-5") || model.contains("4.5") => "claude45",
            "gemini" if model.contains("experimental") || model.contains("hidden") => "alternate",
            "gpt5" if model == "gpt-5-mini" => "mini",
            _ => "default",
        };
        &self.data()["variants"][variant]
    }
}
fn gpt_minor(model: &str, version: &str) -> bool {
    model
        .strip_prefix(version)
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('-'))
}

impl AgentPrompt for BuiltinPrompt {
    fn name(&self) -> &str {
        &self.name
    }
    fn family_prefixes(&self) -> Vec<&str> {
        self.data()["prefixes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect()
    }
    fn matches_model(&self, endpoint: &ModelEndpoint) -> bool {
        let m = endpoint.model.to_lowercase();
        match self.name.as_str() {
            "deepseek" => {
                static MATCH: LazyLock<regex::Regex> = LazyLock::new(|| {
                    regex::Regex::new(r"(?i-u:(^|/)deepseek(?:[-/:]|$))").unwrap()
                });
                MATCH.is_match(&endpoint.model)
            }
            "qwen-ollama" => endpoint.backend.as_deref() == Some("ollama") && m.contains("qwen"),
            "ollama" => is_local_model_backend(endpoint.backend.as_deref()),
            "glm" => m.contains("glm"),
            "gpt5" => {
                (m.starts_with("gpt-5") || m.starts_with("o3") || m.starts_with("o4-"))
                    && !m.contains("codex")
            }
            "gpt5-codex" => m == "gpt-5-codex",
            "gpt52" => gpt_minor(&m, "gpt-5.2"),
            "gpt51" => gpt_minor(&m, "gpt-5.1") && !m.contains("codex"),
            _ => false,
        }
    }
    fn system(&self, mode: &str, endpoint: &ModelEndpoint) -> String {
        let mut prompt = text(&self.variant(endpoint)["system"]).to_string();
        let mode = mode_instructions(mode);
        if !mode.is_empty() {
            prompt.push('\n');
            prompt.push_str(mode);
        }
        if self.name == "ollama" {
            js_trim(&prompt).into()
        } else {
            prompt
        }
    }
    fn reminder(&self, _mode: &str, endpoint: &ModelEndpoint) -> Option<String> {
        self.variant(endpoint)["reminder"]
            .as_str()
            .map(String::from)
    }
    fn identity(&self, endpoint: &ModelEndpoint) -> Option<String> {
        self.variant(endpoint)["identity"]
            .as_str()
            .map(String::from)
    }
    fn safety(&self, endpoint: &ModelEndpoint) -> Option<String> {
        self.variant(endpoint)["safety"].as_str().map(String::from)
    }
    fn internal(&self) -> bool {
        self.data()["internal"] == true
    }
}
pub struct PromptRegistry {
    resolvers: Vec<Arc<dyn AgentPrompt>>,
}
impl Default for PromptRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}
impl PromptRegistry {
    pub fn builtin() -> Self {
        Self {
            resolvers: assets()["resolvers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    Arc::new(BuiltinPrompt::named(text(&r["name"])).unwrap())
                        as Arc<dyn AgentPrompt>
                })
                .collect(),
        }
    }
    /// Live chat uses the version-specific templates and their matching
    /// reminders. Keep standalone registration order and backend precedence.
    pub fn for_chat() -> Self {
        let mut registry = Self::builtin();
        let fallback = registry.resolvers.iter().position(|r| r.name() == "gpt5");
        let last_version = registry
            .resolvers
            .iter()
            .rposition(|r| matches!(r.name(), "gpt51" | "gpt52"));
        if let (Some(first), Some(last)) = (fallback, last_version)
            && first < last
        {
            registry.resolvers[first..=last].rotate_left(1);
        }
        registry
    }

    pub fn register(&mut self, resolver: Arc<dyn AgentPrompt>) {
        self.resolvers.insert(0, resolver);
    }
    pub fn list_resolvers(&self) -> Vec<&str> {
        self.resolvers.iter().map(|r| r.name()).collect()
    }
    pub fn resolve(&self, endpoint: &ModelEndpoint) -> Option<&dyn AgentPrompt> {
        if let Some(resolver) = self.resolvers.iter().find(|r| r.matches_model(endpoint)) {
            return Some(resolver.as_ref());
        }
        let model = endpoint.model.to_lowercase();
        self.resolvers
            .iter()
            .find(|r| {
                r.family_prefixes()
                    .iter()
                    .any(|p| model.starts_with(&p.to_lowercase()))
            })
            .or_else(|| self.resolvers.last())
            .map(AsRef::as_ref)
    }
    pub fn reminder(&self, mode: &str, endpoint: &ModelEndpoint) -> Option<String> {
        self.resolve(endpoint).map(|r| {
            r.reminder(mode, endpoint)
                .unwrap_or_else(|| constant("reminder").into())
        })
    }
    /// The gateway supplies the granted tool workflows and presentation guidance
    /// itself. Avoid serializing the standalone host's instructions only to strip
    /// them again. Both paths use the same model, mode, identity and safety text.
    pub fn model_instructions(&self, mode: &str, endpoint: &ModelEndpoint) -> Option<String> {
        let resolver = self.resolve(endpoint)?;
        let mut instructions = if is_local_model_backend(endpoint.backend.as_deref()) {
            String::new()
        } else {
            model_header(resolver, endpoint)
        };
        instructions.push_str(&resolver.system(mode, endpoint));
        Some(instructions)
    }

    /// Standalone prompts include the bundled host workflows.
    pub fn build(
        &self,
        mode: &str,
        endpoint: &ModelEndpoint,
        ctx: &PromptContext,
        global: Option<&Utf16Text>,
    ) -> Option<Utf16Text> {
        let resolver = self.resolve(endpoint)?;
        let local = is_local_model_backend(ctx.backend.as_deref())
            || is_local_model_backend(endpoint.backend.as_deref());
        let system = resolver.system(mode, endpoint);
        let mut prompt = Vec::new();
        if local {
            append(&mut prompt, &system);
            if let Some(root) = truthy(&ctx.project_root) {
                append(&mut prompt, &format!("\nProject: {root}"));
            }
        } else {
            append(&mut prompt, &model_header(resolver, endpoint));
            if !resolver.internal() {
                append(
                    &mut prompt,
                    &format!(
                        "<jaitExternalProvider>\n{}\n</jaitExternalProvider>\n\n",
                        shared("JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS").unwrap()
                    ),
                );
            }
            append(&mut prompt, &system);
            if let Some(root) = truthy(&ctx.project_root) {
                let mut parts = vec![format!("You are working in the project: {root}")];
                if let Some(platform) = truthy(&ctx.platform) {
                    parts.push(format!("OS: {platform}"));
                }
                if let Some(shell) = truthy(&ctx.shell) {
                    parts.push(format!("Shell: {shell} — write commands compatible with this shell. On PowerShell, use PowerShell syntax (e.g. $variable not bash-style). On bash/zsh, use POSIX syntax."));
                }
                if let Some(host) = truthy(&ctx.hostname) {
                    parts.push(format!("Host: {host}"));
                }
                parts.push("All relative file paths and searches default to this directory. Use relative paths when possible. Do not search from the drive root — scope operations to this project.".into());
                append(
                    &mut prompt,
                    &format!(
                        "\n\n<projectContext>\n{}\n</projectContext>",
                        parts.join("\n")
                    ),
                );
            }
            append(&mut prompt, &format_skills(&ctx.skills));
            if let Some(graph) = ctx
                .architecture_graph
                .as_deref()
                .map(js_trim)
                .filter(|s| !s.is_empty())
            {
                append(
                    &mut prompt,
                    "\n\n<projectArchitecture>\nA Mermaid diagram of this project's architecture (modules, dependencies, and data flow). Use it to orient yourself before exploring files.\n\n",
                );
                let units = graph.encode_utf16().collect::<Vec<_>>();
                prompt.extend(units.iter().take(4000));
                if units.len() > 4000 {
                    append(&mut prompt, "\n%% …truncated");
                }
                append(&mut prompt, "\n</projectArchitecture>");
            }
            if let Some(block) = response_style_block(ctx.response_style.as_deref()) {
                append(&mut prompt, &format!("\n\n{block}"));
            }
        }
        for (needle, tag, key) in [
            (
                "jait.catalog",
                "jaitCapabilities",
                "JAIT_CATALOG_INSTRUCTIONS",
            ),
            (
                "tools.search",
                "toolDiscovery",
                "TOOL_DISCOVERY_INSTRUCTIONS",
            ),
        ] {
            let units = needle.encode_utf16().collect::<Vec<_>>();
            if !prompt.windows(units.len()).any(|w| w == units) {
                append(
                    &mut prompt,
                    &format!("\n\n<{tag}>\n{}\n</{tag}>", shared(key).unwrap()),
                );
            }
        }
        let plain_needle: Vec<u16> = "Write to the person reading you in plain language"
            .encode_utf16()
            .collect();
        if !prompt
            .windows(plain_needle.len())
            .any(|w| w == plain_needle)
        {
            append(
                &mut prompt,
                &format!(
                    "\n\n<plainLanguage>\n{}\n</plainLanguage>",
                    shared("PLAIN_LANGUAGE_INSTRUCTIONS").unwrap()
                ),
            );
        }
        append(
            &mut prompt,
            &format!("\n\n{}", shared("OPENUI_INSTRUCTIONS").unwrap()),
        );
        append(
            &mut prompt,
            &format!(
                "\n\n<liveBrowserUpdates>\n{}\n</liveBrowserUpdates>",
                shared("LIVE_BROWSER_UPDATE_INSTRUCTIONS").unwrap()
            ),
        );
        if truthy(&ctx.project_root).is_some() {
            append(
                &mut prompt,
                &format!(
                    "\n\n<projectArtifacts>\n{}\n</projectArtifacts>",
                    shared("PROJECT_ARTIFACT_INSTRUCTIONS").unwrap()
                ),
            );
        }
        if let Some(global) = global.filter(|g| !g.0.is_empty()) {
            append(
                &mut prompt,
                "\n\n<globalJaitInstructions>\nUser-level instructions loaded from the Jait global instruction file. These apply across projects and providers unless a higher-priority instruction conflicts.\n\n",
            );
            prompt.extend(&global.0);
            append(&mut prompt, "\n</globalJaitInstructions>");
        }
        if let Some(instructions) = ctx
            .project_instructions
            .as_deref()
            .map(js_trim)
            .filter(|s| !s.is_empty())
        {
            append(
                &mut prompt,
                &format!(
                    "\n\n<projectInstructions>\nContext and instructions the user attached to this chat's project folder (and any folder above it), ordered from the outermost folder inwards. The innermost entry is the most specific — prefer it when two entries conflict. These outrank the global instruction file.\n\n{instructions}\n</projectInstructions>"
                ),
            );
        }
        if ctx.system_one {
            append(&mut prompt, &format!("\n\n{}", constant("systemOne")));
        }
        Some(Utf16Text(prompt))
    }
}
fn model_header(resolver: &dyn AgentPrompt, endpoint: &ModelEndpoint) -> String {
    let identity = resolver
        .identity(endpoint)
        .unwrap_or_else(|| default_identity().into());
    let safety = resolver
        .safety(endpoint)
        .unwrap_or_else(|| default_safety().into());
    format!("{identity}\n\n{safety}\n\n")
}

pub fn is_local_model_backend(backend: Option<&str>) -> bool {
    matches!(backend, Some("ollama" | "vllm"))
}

fn append(output: &mut Vec<u16>, s: &str) {
    output.extend(s.encode_utf16());
}
fn truthy(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PromptContext {
    pub system_one: bool,
    pub project_root: Option<String>,
    pub skills: Vec<PromptSkill>,
    pub architecture_graph: Option<String>,
    pub response_style: Option<String>,
    pub backend: Option<String>,
    pub platform: Option<String>,
    pub shell: Option<String>,
    pub hostname: Option<String>,
    pub project_instructions: Option<String>,
}
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PromptSkill {
    pub name: String,
    pub description: String,
    pub file_path: String,
}
pub const SKILL_DISCOVERY_INSTRUCTIONS: &str = "Skills are available on demand. Discover skills.search and skills.read with tools.search. Search installed skills when specialized instructions could help; load a selected skill before applying it. Resolve an explicit /skill-id with skills.search, then read it. Resolve relative references against the returned baseDirectory. Do not list every installed skill.";

pub fn format_skills(skills: &[PromptSkill]) -> String {
    if skills.is_empty() {
        String::new()
    } else {
        format!("\n\n<skillDiscovery>\n{SKILL_DISCOVERY_INSTRUCTIONS}\n</skillDiscovery>")
    }
}
/// Explicit file-loading context: never discover credentials or mutate process env.
pub struct GlobalInstructions {
    pub soul_path: Option<String>,
    pub legacy_path: Option<String>,
    pub state_directory: PathBuf,
    pub home: PathBuf,
    pub cwd: PathBuf,
}
impl GlobalInstructions {
    pub fn path(&self) -> PathBuf {
        let raw = self
            .soul_path
            .as_deref()
            .map(js_trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.legacy_path
                    .as_deref()
                    .map(js_trim)
                    .filter(|s| !s.is_empty())
            });
        let path = match raw {
            Some("~") => self.home.clone(),
            Some(s) if s.starts_with("~/") || s.starts_with("~\\") => {
                let mut path = self.home.as_os_str().to_os_string();
                path.push("/");
                path.push(&s[2..]);
                PathBuf::from(path)
            }
            Some(s) => PathBuf::from(s),
            None => self.state_directory.join("SOUL.md"),
        };
        normalize_path(if path.is_absolute() {
            path
        } else {
            self.cwd.join(path)
        })
    }
    pub fn load(&self) -> Option<Utf16Text> {
        self.load_with(|path| std::fs::File::open(path).ok())
    }

    /// Decode the instructions from the descriptor accepted by the caller's opener.
    pub fn load_with(
        &self,
        open: impl FnOnce(&Path) -> Option<std::fs::File>,
    ) -> Option<Utf16Text> {
        read_instructions(open(&self.path())?)
    }
}

fn read_instructions(mut reader: impl Read) -> Option<Utf16Text> {
    const LIMIT: usize = 12_000;
    const MARKER: &str = "\n\n[truncated]";
    let mut units = Vec::new();
    let mut significant = 0;
    let mut buffer = [0; 8192];
    let mut pending = 0;
    loop {
        let n = match reader.read(&mut buffer[pending..]) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result.ok()?,
        };
        let end = pending + n;
        pending = 0;
        let mut chunks = buffer[..end].utf8_chunks().peekable();
        while let Some(chunk) = chunks.next() {
            // Only a partial final code point (at most three bytes) needs
            // the next read. At EOF it becomes one replacement character.
            let bad = chunk.invalid();
            if n != 0
                && !bad.is_empty()
                && chunks.peek().is_none()
                && std::str::from_utf8(bad).is_err_and(|e| e.error_len().is_none())
            {
                pending = bad.len();
            }
            let replacement =
                (!bad.is_empty() && pending == 0).then_some(char::REPLACEMENT_CHARACTER);
            for c in chunk.valid().chars().chain(replacement) {
                let space = js_whitespace(c);
                if space && (units.is_empty() || units.len() == LIMIT) {
                    continue;
                }
                // Keep possible interior spaces until we know where trim ends.
                let remaining = LIMIT - units.len();
                units.extend(c.encode_utf16(&mut [0; 2]).iter().take(remaining));
                if !space {
                    if c.len_utf16() > remaining {
                        // A late I/O error still invalidates the entire file.
                        std::io::copy(&mut reader, &mut std::io::sink()).ok()?;
                        append(&mut units, MARKER);
                        return Some(Utf16Text(units));
                    }
                    significant = units.len();
                }
            }
        }
        if n == 0 {
            units.truncate(significant);
            return (!units.is_empty()).then_some(Utf16Text(units));
        }
        buffer.copy_within(end - pending..end, 0);
    }
}

fn normalize_path(path: PathBuf) -> PathBuf {
    let mut result = PathBuf::new();
    for component in Path::new(&path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_guidance_is_consistent_across_providers() {
        let rule = shared("THREAD_NOTIFICATION_RULE").unwrap();
        assert!(rule.contains("Skip greetings"));
        let embedded = include_str!("assets.json");
        for line in embedded
            .lines()
            .filter(|line| line.contains("For notifications from saved agent threads"))
        {
            assert!(line.contains(rule));
        }
        assert!(!embedded.contains("Hey <name>"));
    }

    struct ShortReads<'a> {
        bytes: &'a [u8],
        size: usize,
    }

    impl Read for ShortReads<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let count = buf.len().min(self.size);
            self.bytes.read(&mut buf[..count])
        }
    }

    #[test]
    fn large_instructions_keep_only_the_prompt_prefix() {
        let input = std::io::repeat(b'a').take(4 * 1024 * 1024);
        let text = read_instructions(input).unwrap().0;
        assert_eq!(
            text,
            ("a".repeat(12_000) + "\n\n[truncated]")
                .encode_utf16()
                .collect::<Vec<_>>()
        );
        assert!(
            text.capacity() <= 2 * text.len(),
            "retained {} units",
            text.capacity()
        );
    }

    #[test]
    fn instruction_boundaries_match_whole_file_decoding() {
        let mut cases = vec![
            vec![239, 187, 191, 97, 195, 40, 226, 130],
            (0..=255).collect(),
            vec![0xe2, 0x82, b'!', 0xf0, 0x9f, 0x8c, b'?', 0xff, 0xf0, 0x9f],
        ];
        for input in [
            format!(
                "\u{feff}{}ok{}",
                " ".repeat(20_000),
                "\u{3000}".repeat(40_000)
            ),
            "\r\n\u{feff}".repeat(5_000),
            "x".repeat(12_000) + &" ".repeat(33_000),
            "x".repeat(11_999) + "🌏",
            "y".to_string() + &" ".repeat(90_000) + "z",
            " \u{85}\u{a0}".into(),
            format!("{}🌏{}ö", " ".repeat(8191), " ".repeat(8191)),
        ] {
            cases.push(input.into_bytes());
        }
        for bytes in cases {
            let raw = String::from_utf8_lossy(&bytes);
            let mut expected = js_trim(&raw).encode_utf16().collect::<Vec<_>>();
            if expected.len() > 12_000 {
                expected.truncate(12_000);
                append(&mut expected, "\n\n[truncated]");
            }
            let expected = (!expected.is_empty()).then_some(expected);
            for size in [1, 2, 3, 7, 8192] {
                let reader = ShortReads {
                    bytes: &bytes,
                    size,
                };
                assert_eq!(
                    read_instructions(reader).map(|s| s.0),
                    expected,
                    "chunk size {size}"
                );
            }
        }
    }

    #[test]
    fn instruction_read_error_discards_even_a_truncated_prefix() {
        struct Failure;
        impl Read for Failure {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("late error"))
            }
        }
        assert!(read_instructions(std::io::repeat(b'a').take(30_000).chain(Failure)).is_none());
    }

    fn endpoint() -> ModelEndpoint {
        ModelEndpoint {
            model: "claude-sonnet-4".into(),
            base_url: String::new(),
            backend: None,
        }
    }

    fn built(ctx: &PromptContext) -> String {
        let text = PromptRegistry::builtin()
            .build("chat", &endpoint(), ctx, None)
            .expect("builtin registry must build a prompt");
        String::from_utf16(&text.0).expect("prompt must be valid UTF-16")
    }

    #[test]
    fn hosted_model_keeps_the_coding_and_mode_instructions_without_host_tutorials() {
        let registry = PromptRegistry::for_chat();
        assert!(default_identity().contains("personal assistant"));
        assert!(default_identity().contains("coding partner"));
        for (model, expected) in [
            ("gpt-5", "gpt5"),
            ("gpt-5-mini", "gpt5"),
            ("gpt-5.1", "gpt51"),
            ("gpt-5.1-mini", "gpt51"),
            ("gpt-5.2", "gpt52"),
            ("gpt-5.2-codex", "gpt52"),
            ("gpt-5.20", "gpt5"),
            ("gpt-5-codex", "gpt5-codex"),
        ] {
            let ep = ModelEndpoint {
                model: model.into(),
                ..Default::default()
            };
            assert_eq!(registry.resolve(&ep).unwrap().name(), expected, "{model}");
            let text = registry.model_instructions("plan", &ep).unwrap();
            assert!(text.contains(default_identity()));
            assert!(text.contains(mode_instructions("plan")));
            assert!(text.contains(default_safety()));
            assert!(text.contains("coding agent"));
            assert!(!text.contains("<openUI>") && !text.contains("<liveBrowserUpdates>"));
            assert!(!text.contains("<jaitExternalProvider>"));
        }
    }

    #[test]
    fn chat_specific_versions_preserve_standalone_and_local_precedence() {
        let ordinary = PromptRegistry::builtin();
        let chat = PromptRegistry::for_chat();
        for (model, selected) in [("gpt-5.1", "gpt51"), ("gpt-5.2", "gpt52")] {
            let mut ep = ModelEndpoint {
                model: model.into(),
                ..Default::default()
            };
            assert_eq!(ordinary.resolve(&ep).unwrap().name(), "gpt5");
            assert_eq!(chat.resolve(&ep).unwrap().name(), selected);
            let resolved = BuiltinPrompt::named(selected).unwrap();
            let expected = resolved
                .reminder("agent", &ep)
                .unwrap_or_else(|| default_reminder().into());
            assert_eq!(
                chat.reminder("agent", &ep).as_deref(),
                Some(expected.as_str())
            );
            ep.backend = Some("ollama".into());
            assert_eq!(chat.resolve(&ep).unwrap().name(), "ollama");
        }
    }

    #[test]
    fn plain_language_block_is_unconditional_and_once() {
        let plain = shared("PLAIN_LANGUAGE_INSTRUCTIONS").expect("shared plain-language text");
        // External resolver: the full external section already carries the
        // text, so the tagged block must not duplicate it.
        let external = built(&PromptContext::default());
        assert_eq!(external.matches(plain).count(), 1);
        assert_eq!(external.matches("<plainLanguage>").count(), 0);
        // Internal resolver: no external section, so the tagged block carries it.
        let glm = ModelEndpoint {
            model: "glm-4.7".into(),
            base_url: "https://openrouter.ai/api/v1".into(),
            backend: Some("openrouter".into()),
        };
        let internal = PromptRegistry::builtin()
            .build("agent", &glm, &PromptContext::default(), None)
            .expect("builtin registry must build a prompt");
        let internal = String::from_utf16(&internal.0).expect("prompt must be valid UTF-16");
        let expected = format!("\n\n<plainLanguage>\n{plain}\n</plainLanguage>");
        assert_eq!(internal.matches("<plainLanguage>").count(), 1);
        assert!(
            internal.contains(&expected),
            "plain-language block missing or altered"
        );
        assert_eq!(internal.matches(plain).count(), 1);
    }

    #[test]
    fn standalone_prompts_include_live_browser_updates() {
        let live = shared("LIVE_BROWSER_UPDATE_INSTRUCTIONS").expect("shared live-browser text");
        for ctx in [
            PromptContext::default(),
            PromptContext {
                project_root: Some("/tmp/p".into()),
                ..PromptContext::default()
            },
        ] {
            let prompt = built(&ctx);
            let expected = format!("\n\n<liveBrowserUpdates>\n{live}\n</liveBrowserUpdates>");
            assert_eq!(prompt.matches("<liveBrowserUpdates>").count(), 1);
            assert!(
                prompt.contains(&expected),
                "live-browser block missing or altered"
            );
        }
    }

    #[test]
    fn live_browser_updates_precedes_project_artifacts() {
        let ctx = PromptContext {
            project_root: Some("/tmp/p".into()),
            ..PromptContext::default()
        };
        let prompt = built(&ctx);
        let live = prompt.find("<liveBrowserUpdates>").unwrap();
        let artifacts = prompt.find("<projectArtifacts>").unwrap();
        assert!(
            live < artifacts,
            "live-browser block must precede projectArtifacts"
        );
    }

    #[test]
    fn external_provider_sections_match_the_reference_structure() {
        let artifacts = shared("PROJECT_ARTIFACT_INSTRUCTIONS").expect("shared project artifacts");
        let live = shared("LIVE_BROWSER_UPDATE_INSTRUCTIONS").expect("shared live-browser text");
        let openui = shared("OPENUI_INSTRUCTIONS").expect("shared openUI text");
        let plain = shared("PLAIN_LANGUAGE_INSTRUCTIONS").expect("shared plain-language text");
        let lite = shared("JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS_LITE").expect("shared lite text");
        assert!(
            lite.ends_with(&format!("\n{artifacts}\n{live}\n{openui}\n{plain}")),
            "lite external section must end with the artifacts, live-browser, OpenUI, and plain-language blocks"
        );

        let full = shared("JAIT_EXTERNAL_PROVIDER_INSTRUCTIONS").expect("shared full text");
        assert!(
            !full.contains(live) && !full.contains(openui),
            "full external section must omit the live-browser and OpenUI blocks"
        );
        assert!(
            full.contains(plain),
            "full external section must include the plain-language block"
        );
    }
}
