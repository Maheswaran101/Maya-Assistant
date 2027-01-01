# Maya Assistant

Your always-on, CPU-friendly personal AI research and work companion — built for **Mahes**.

- **Primary AI:** Gemini API (text, reasoning, search grounding, tool calling) & Gemini Live (`gemini-live-1` configurable)
- **Desktop shell:** Rust + Tauri 2 + [Wobnimo](https://github.com/Pouryaak/wobnimo) 3D mascot
- **Languages:** Automatic **English, Tamil (தமிழ்), and Tanglish** detection & response mode
- **Memory (Docker):** Hindsight + PostgreSQL 17 (`pgvector`), capped at ~4 GB total RAM for 16 GB Windows 11 (no GPU needed)
- **Code & Research Graphs:** Graphify CLI wrapper (`graphifyy`) + Personal Research Knowledge Graph
- **Deep Research:** Fast bounded arXiv + GitHub discovery (6s timeout) with evidence labels
- **Work Observer:** Privacy-safe approved-folder event analysis (no screenshots or keystroke logging)
- **Security & Guardrails:** Secret redaction, sensitive-path blocking (Windows & Unix), dangerous-command blocking, SSRF protection, and `Ctrl+Shift+Esc` emergency stop
- **Computer Control:** Pluggable `CuaDriver` trait + `GuardedCuaExecutor` (disabled by default until authorized)

## Repository layout

```text
apps/maya-desktop/      Tauri 2 + Wobnimo floating desktop companion
crates/
  maya-core/            State machine, TOML config loader, runtime snapshot
  maya-security/        Permission gate, guardrails, redaction, SSRF & emergency stop
  maya-language/        English / Tamil / Tanglish detection & prompt rules
  maya-gemini/          Gemini API client (chat, function calling, Search grounding)
  maya-audio/           CPU-friendly VAD, adaptive noise suppressor, PCM16 helpers
  maya-live-voice/      Gemini Live WebSocket protocol & barge-in controller
  maya-research/        Fast bounded arXiv + GitHub research engine
  maya-memory/          Hindsight REST client (6 memory banks, secret redaction)
  maya-graph/           Graphify CLI wrapper + Personal Research Knowledge Graph
  maya-observer/        Approved-project work observer & recurring-error insights
  maya-cua/             Pluggable host CUA driver trait & guarded executor
config/maya.toml        Runtime configuration (models, hotkey, privacy defaults)
services/
  docker-compose.yml    Hindsight + PostgreSQL 17 (pgvector)
docs/windows-setup.md   Windows 11 PowerShell setup guide
```

## Quick verification

```bash
# 1. Run all Rust unit tests across the 11 crates
cargo test --workspace

# 2. Build the Wobnimo desktop frontend
cd apps/maya-desktop
npm install
npm run build

# 3. Validate Docker Compose config
docker compose -f ../../services/docker-compose.yml config
```

For Windows 11 launch instructions (`npm run tauri dev` and `docker compose up -d`), see [docs/windows-setup.md](docs/windows-setup.md).
