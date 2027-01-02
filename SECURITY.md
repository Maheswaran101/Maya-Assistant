# Security Policy

## Security Architecture

Maya Assistant is designed around defense-in-depth guardrails enforced in Rust before any AI-requested action executes:

- **Secrets stay local:** `GEMINI_API_KEY` is loaded only inside the Rust backend from `.env` (never exposed to the frontend bundle or committed to Git).
- **Redaction & sensitive paths:** Common credential files (`.env`, SSH keys, `credentials.json`, etc.) are blocked from inspection/memory retention, and detected secrets are redacted before leaving the machine.
- **Command & URL guardrails:**
  - Destructive shell patterns (`rm -rf /`, `format c:`, `shutdown /s`, etc.) are always blocked.
  - Shell execution is restricted to an explicit allow-list (blocking inline script execution flags for interpreters like `python`, `node`, and unsafe `git`/`npm`/`docker` subcommands).
  - Research URL validation blocks loopback, private RFC 1918 ranges (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), link-local, unspecified, and IPv6-mapped/private addresses.
- **CUA safety controls:**
  - `Win32` / `SendKeys` / `cmd /C start` inputs are validated and escaped against command-injection metacharacters.
  - Action approval is configurable via `security.require_approval_for_consequential_actions` in `config/maya.toml`.
  - Global emergency stop (`Ctrl+Shift+Esc`) immediately halts active voice and computer-control actions.

## Reporting a Vulnerability

If you discover a security issue in Maya Assistant, please **do not** open a public issue with exploit details. Contact the maintainer privately via GitHub ([@Maheswaran101](https://github.com/Maheswaran101)) or open a private security advisory in the repository's **Security** tab.
