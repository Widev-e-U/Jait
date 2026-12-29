//! Dependency-free shell-prompt recognition shared by terminal consumers.
use regex::Regex;
use std::sync::LazyLock;
static POWERSHELL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)(^|[\\/])(pwsh|powershell)(\.exe)?$").unwrap());
static PS_PROMPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^PS [^\n\r\x{2028}\x{2029}]+?>").unwrap());
static USER_PROMPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^@\n]+@[^:]+:[^\n\r\x{2028}\x{2029}]*[$#]$").unwrap());
static PATH_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:~|/|\.{1,2}(?:/|$)|[A-Za-z]:[\\/])[^\n\r\x{2028}\x{2029}]*[$#%]$").unwrap()
});
static HOST_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z][A-Za-z0-9_.-]*[\x{0009}-\x{000d}\x{0020}\x{00a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}]*[%$#]$").unwrap()
});
static CMD_SHELL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(^|[\\/])cmd(\.exe)?$").unwrap());
static FISH_SHELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(^|[\\/])fish$").unwrap());
static CMD_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z]:\\[^\n\r\x{2028}\x{2029}]*|[A-Za-z]:[^\n\r\x{2028}\x{2029}]*)\\?>$")
        .unwrap()
});
static FISH_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:~|/|\.{1,2}(?:/|$)|[^@\s]+@[^:\s]+)[^\n\r\x{2028}\x{2029}]*>$").unwrap()
});
pub fn is_powershell_shell(shell: &str) -> bool {
    POWERSHELL.is_match(shell)
}
pub fn is_shell_prompt_line(line: &str, shell: &str) -> bool {
    let line = jait_gateway_core::text::js_trim(line);
    if line.is_empty() {
        return false;
    }
    if is_powershell_shell(shell) {
        return PS_PROMPT.is_match(line);
    }
    if CMD_SHELL.is_match(shell) && CMD_PROMPT.is_match(line) {
        return true;
    }
    if FISH_SHELL.is_match(shell) && FISH_PROMPT.is_match(line) {
        return true;
    }
    USER_PROMPT.is_match(line) || PATH_PROMPT.is_match(line) || HOST_PROMPT.is_match(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_powershell_executables() {
        assert!(is_powershell_shell("pwsh"));
        assert!(is_powershell_shell("/usr/bin/pwsh"));
        assert!(is_powershell_shell(
            "C:\\Program Files\\PowerShell\\pwsh.exe"
        ));
        assert!(is_powershell_shell("/usr/bin/powershell.exe"));
        assert!(!is_powershell_shell("/bin/bash"));
        assert!(!is_powershell_shell("mypwsh"));
    }

    #[test]
    fn recognises_common_posix_prompts() {
        assert!(is_shell_prompt_line("user@host:~$", "/bin/bash"));
        assert!(is_shell_prompt_line("root@box:/etc#", "/bin/sh"));
        assert!(is_shell_prompt_line("/home/jakob/project$", "/bin/zsh"));
        assert!(is_shell_prompt_line("~/src%", "/bin/zsh"));
        assert!(is_shell_prompt_line("project$", "/bin/sh"));
        assert!(is_shell_prompt_line("  user@host:~$  ", "/bin/bash"));
    }

    #[test]
    fn recognises_powershell_prompts_only_for_powershell() {
        assert!(is_shell_prompt_line("PS C:\\Users\\me>", "pwsh"));
        // TS `/^PS .+?>/` needs a space after PS, so the bare "PS>" is not a prompt.
        assert!(!is_shell_prompt_line("PS>", "powershell.exe"));
        assert!(is_shell_prompt_line("PS /home/me>", "powershell.exe"));
        assert!(!is_shell_prompt_line("PS C:\\Users\\me>", "/bin/bash"));
    }

    #[test]
    fn recognises_windows_cmd_and_fish_prompts_for_their_shells() {
        assert!(is_shell_prompt_line("C:\\Users\\me>", "cmd"));
        assert!(!is_shell_prompt_line(
            "cmd.exe",
            "C:\\Windows\\System32\\cmd.exe"
        ));
        assert!(is_shell_prompt_line(
            "D:\\work\\repo>",
            "C:\\Windows\\System32\\cmd.exe"
        ));
        assert!(!is_shell_prompt_line("C:\\Users\\me>", "/bin/bash"));
        assert!(is_shell_prompt_line("user@host ~/src>", "fish"));
        assert!(is_shell_prompt_line("/home/me/project>", "/usr/bin/fish"));
        assert!(!is_shell_prompt_line("<html>", "fish"));
        assert!(!is_shell_prompt_line(r"C:\work>", "fish"));
        assert!(is_shell_prompt_line(r"C:\work>", "cmd.exe"));
        assert!(is_shell_prompt_line(r"C:\work$", "fish"));
        assert!(!is_shell_prompt_line("user@host ~/src>", "/bin/bash"));
    }

    #[test]
    fn unrelated_output_is_not_a_prompt() {
        assert!(!is_shell_prompt_line("", "/bin/bash"));
        assert!(!is_shell_prompt_line("   ", "/bin/bash"));
        assert!(!is_shell_prompt_line("total 12", "/bin/bash"));
        assert!(!is_shell_prompt_line("C:\\Users\\me>", "/bin/bash"));
    }
}
