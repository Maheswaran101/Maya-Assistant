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
/// interpreters executing inline code/untrusted scripts, and any binary not in
/// `ALLOWED_SHELL_BINARIES`.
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
    let mut parts = trimmed.split_whitespace();
    let first = parts.next().unwrap_or_default().to_ascii_lowercase();
    if !ALLOWED_SHELL_BINARIES.contains(&first.as_str()) {
        return false;
    }
    let args: Vec<String> = parts.map(|p| p.to_ascii_lowercase()).collect();

    match first.as_str() {
        // Restrict scripting runtimes to version checks only to prevent inline/script RCE.
        "python" | "python3" | "node" => {
            !args.is_empty()
                && args
                    .iter()
                    .all(|a| matches!(a.as_str(), "--version" | "-v"))
        }
        // Restrict npm to safe read-only commands.
        "npm" => match args.first().map(String::as_str) {
            Some("--version" | "-v" | "version" | "ls" | "list" | "outdated" | "audit" | "view" | "info") => true,
            Some("config") => matches!(args.get(1).map(String::as_str), Some("get" | "list")),
            _ => false,
        },
        // Restrict docker to safe read-only inspection commands.
        "docker" => matches!(
            args.first().map(String::as_str),
            Some("--version" | "-v" | "version" | "ps" | "images" | "info" | "stats" | "logs" | "inspect")
        ),
        // Reject git config/exec override flags that can execute arbitrary commands.
        "git" => !args.iter().any(|a| {
            a == "-c"
                || a.starts_with("-c") && a.contains('=')
                || a.starts_with("--exec-path")
                || a.starts_with("--upload-pack")
                || a.starts_with("--receive-pack")
                || a == "config"
        }),
        _ => true,
    }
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

fn is_blocked_ipv4(ip: std::net::Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.octets()[0] == 0
}

fn is_blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_blocked_ipv4(v4),
        std::net::IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.to_ipv4_mapped().is_some()
                || v6.to_ipv4().is_some()
                || (seg0 & 0xfe00) == 0xfc00 // fc00::/7 unique local
                || (seg0 & 0xffc0) == 0xfe80 // fe80::/10 link-local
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
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    // Strip optional userinfo (user:pass@host)
    let host_port = authority.rsplit('@').next().unwrap_or_default();

    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host_port.split(':').next().unwrap_or_default()
    };

    if host.is_empty() {
        return Err("Missing host in research URL".to_string());
    }

    let normalized_host = host.trim_end_matches('.');
    let blocked_hostname =
        normalized_host == "localhost" || normalized_host.ends_with(".localhost");

    let blocked_ip = normalized_host
        .parse::<std::net::IpAddr>()
        .map(is_blocked_ip)
        .unwrap_or(false);

    if blocked_hostname || blocked_ip {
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
        assert!(validate_research_url("http://127.0.0.2/secret").is_err());
        assert!(validate_research_url("http://127.1.2.3/secret").is_err());
        assert!(validate_research_url("http://0.0.0.0/").is_err());
        assert!(validate_research_url("http://10.0.0.1/internal").is_err());
        assert!(validate_research_url("http://172.16.0.1/internal").is_err());
        assert!(validate_research_url("http://172.31.255.254/internal").is_err());
        assert!(validate_research_url("http://192.168.1.1/router").is_err());
        assert!(validate_research_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_research_url("http://[::1]:8080/secret").is_err());
        assert!(validate_research_url("http://[::]/").is_err());
        assert!(validate_research_url("http://[fc00::1]/internal").is_err());
        assert!(validate_research_url("http://[fd12:3456::1]/internal").is_err());
        assert!(validate_research_url("http://[fe80::1]/link-local").is_err());
        assert!(validate_research_url("http://[::ffff:127.0.0.1]/mapped").is_err());
        assert!(validate_research_url("http://[::ffff:8.8.8.8]/mapped").is_err());
        assert!(validate_research_url("http://localhost:8888/admin").is_err());
        assert!(validate_research_url("http://sub.localhost/admin").is_err());
        assert!(validate_research_url("http://user@127.0.0.1/admin").is_err());
        assert!(validate_research_url("http://172.32.0.1/public").is_ok());
        assert!(validate_research_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn allows_only_whitelisted_shell_commands() {
        assert!(is_allowed_shell_command("echo hello"));
        assert!(is_allowed_shell_command("git status"));
        assert!(is_allowed_shell_command("cargo test --workspace"));
        assert!(is_allowed_shell_command("python --version"));
        assert!(is_allowed_shell_command("node --version"));
        assert!(!is_allowed_shell_command("python -c \"import os\""));
        assert!(!is_allowed_shell_command("python3 -cprint(1)"));
        assert!(!is_allowed_shell_command("python evil.py"));
        assert!(!is_allowed_shell_command("node -e \"console.log(1)\""));
        assert!(!is_allowed_shell_command("node --eval 1+1"));
        assert!(!is_allowed_shell_command("npm exec some-pkg"));
        assert!(!is_allowed_shell_command("docker run alpine sh"));
        assert!(!is_allowed_shell_command("git -c core.pager=calc log"));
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
