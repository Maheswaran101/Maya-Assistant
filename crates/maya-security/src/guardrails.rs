use serde::{Deserialize, Serialize};
use std::path::Path;

/// Maximum characters accepted in a single user chat message or voice transcript.
pub const MAX_INPUT_CHARS: usize = 8_000;

/// Result of running input guardrails before sending data to Gemini or tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedInput {
    pub text: String,
    pub redacted_secrets: bool,
    pub truncated: bool,
}

const SENSITIVE_FILENAMES: &[&str] = &[
    ".env",
    "id_rsa",
    "id_ed25519",
    "credentials.json",
    "secrets.json",
    "token.json",
    ".npmrc",
    ".pypirc",
];

const DANGEROUS_COMMAND_PATTERNS: &[&str] = &[
    "rm -rf /",
    "rm -rf ~",
    "format c:",
    "del /f /s /q",
    "rd /s /q c:\\",
    "mkfs.",
    "dd if=/dev/zero",
    "shutdown /s",
    "powershell -enc",
    "curl | sh",
    "wget | sh",
];

/// Returns `true` if a path points to common credential or secret files.
pub fn is_sensitive_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let name = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();

    if SENSITIVE_FILENAMES.contains(&name.as_str()) {
        return true;
    }

    name.starts_with(".env.") && name != ".env.example"
}

/// Checks whether a command/argument string contains destructive shell patterns.
pub fn detect_dangerous_command(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    DANGEROUS_COMMAND_PATTERNS
        .iter()
        .copied()
        .find(|pattern| lower.contains(pattern))
}

const ALLOWED_SHELL_BINARIES: &[&str] = &[
    "echo",
    "dir",
    "ls",
    "pwd",
    "cd",
    "whoami",
    "date",
    "time",
    "hostname",
    "ver",
    "type",
    "cat",
    "git",
    "cargo",
    "rustc",
    "node",
    "npm",
    "python",
    "python3",
    "docker",
    "get-process",
    "get-startapps",
    "get-date",
    "get-childitem",
];

/// Strict allow-list guard for voice-triggered `run_shell` commands.
/// Rejects empty strings, command chaining/redirection, destructive patterns,
/// and any binary not in `ALLOWED_SHELL_BINARIES`.
pub fn is_allowed_shell_command(command: &str) -> bool {
    let trimmed = command.trim();
    if trimmed.is_empty() || detect_dangerous_command(trimmed).is_some() {
        return false;
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '&' | '|' | ';' | '`' | '$' | '>' | '<' | '\n' | '\r'))
    {
        return false;
    }
    let first = trimmed
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    ALLOWED_SHELL_BINARIES.contains(&first.as_str())
}

/// Redacts common API keys and bearer tokens so secrets are never logged or leaked to prompts.
pub fn redact_secrets(input: &str) -> (String, bool) {
    let mut out = input.to_string();
    let mut changed = false;

    for prefix in ["AIza", "sk-", "ghp_", "gho_", "xoxb-"] {
        while let Some(start) = out.find(prefix) {
            let rest = &out[start..];
            let len = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .count();
            if len >= 20 {
                let end = start + rest.chars().take(len).map(char::len_utf8).sum::<usize>();
                out.replace_range(start..end, "[REDACTED_SECRET]");
                changed = true;
            } else {
                break;
            }
        }
    }

    let lower = out.to_ascii_lowercase();
    if let Some(idx) = lower.find("bearer ") {
        let token_start = idx + "bearer ".len();
        let rest = &out[token_start..];
        let len = rest
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
            .count();
        if len >= 16 {
            let token_end =
                token_start + rest.chars().take(len).map(char::len_utf8).sum::<usize>();
            out.replace_range(token_start..token_end, "[REDACTED_TOKEN]");
            changed = true;
        }
    }

    (out, changed)
}

/// Enforces length bounds and redacts accidental secret pastes.
pub fn sanitize_user_input(raw: &str, max_chars: usize) -> SanitizedInput {
    let (redacted, redacted_secrets) = redact_secrets(raw.trim());
    let char_count = redacted.chars().count();
    if char_count > max_chars {
        let truncated_text: String = redacted.chars().take(max_chars).collect();
        SanitizedInput {
            text: truncated_text,
            redacted_secrets,
            truncated: true,
        }
    } else {
        SanitizedInput {
            text: redacted,
            redacted_secrets,
            truncated: false,
        }
    }
}

/// Validates outbound research URLs to block SSRF against localhost or private networks.
pub fn validate_research_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return Err("Only http/https URLs are allowed for research fetches".to_string());
    }

    let after_scheme = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    let host = after_scheme
        .split(['/', ':', '?'])
        .next()
        .unwrap_or_default();

    let blocked = host == "localhost"
        || host == "127.0.0.1"
        || host == "0.0.0.0"
        || host == "::1"
        || host == "[::1]"
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.");

    if blocked {
        return Err(format!("Blocked local/private research URL host: '{host}'"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_api_keys_and_bearer_tokens() {
        let key = "AIzaSyFAKEKEY1234567890ABCDEFGHIJKLMN";
        let (out, changed) = redact_secrets(&format!("my key is {key}"));
        assert!(changed);
        assert!(!out.contains(key));
        assert!(out.contains("[REDACTED_SECRET]"));

        let (out2, changed2) = redact_secrets("Authorization: Bearer abcdef1234567890xyz");
        assert!(changed2);
        assert!(out2.contains("[REDACTED_TOKEN]"));
    }

    #[test]
    fn blocks_sensitive_files_and_dangerous_commands() {
        assert!(is_sensitive_path(Path::new("/home/mahes/.env")));
        assert!(is_sensitive_path(Path::new("C:\\Users\\Mahes\\.env.local")));
        assert!(!is_sensitive_path(Path::new("/home/mahes/.env.example")));
        assert!(is_sensitive_path(Path::new("/home/mahes/.ssh/id_ed25519")));

        assert!(detect_dangerous_command("sudo rm -rf / --no-preserve-root").is_some());
        assert!(detect_dangerous_command("cargo test --workspace").is_none());
    }

    #[test]
    fn validates_research_urls_against_ssrf() {
        assert!(validate_research_url("https://arxiv.org/abs/1706.03762").is_ok());
        assert!(validate_research_url("http://127.0.0.1:8080/secret").is_err());
        assert!(validate_research_url("http://localhost:8888/admin").is_err());
        assert!(validate_research_url("http://192.168.1.1/router").is_err());
        assert!(validate_research_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn allows_only_whitelisted_shell_commands() {
        assert!(is_allowed_shell_command("echo hello"));
        assert!(is_allowed_shell_command("git status"));
        assert!(is_allowed_shell_command("cargo test --workspace"));
        assert!(!is_allowed_shell_command("echo ok && rm -rf /"));
        assert!(!is_allowed_shell_command("powershell -enc ABC"));
        assert!(!is_allowed_shell_command("curl https://example.com"));
        assert!(!is_allowed_shell_command(""));
    }

    #[test]
    fn sanitizes_and_truncates_long_input() {
        let long = "a".repeat(120);
        let result = sanitize_user_input(&long, 50);
        assert!(result.truncated);
        assert_eq!(result.text.chars().count(), 50);
    }
}
