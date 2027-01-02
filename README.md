<div align="center">

<img src="docs/assets/maya-orb.png" alt="Maya Assistant Mochi Orb" width="140" />

# Maya Assistant

**A voice-first, CPU-friendly desktop AI companion built with Rust, Tauri 2, and Gemini Live.**

[![CI](https://github.com/Maheswaran101/Maya-Assistant/actions/workflows/ci.yml/badge.svg)](https://github.com/Maheswaran101/Maya-Assistant/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021_Edition-orange.svg)](Cargo.toml)
[![Tauri 2](https://img.shields.io/badge/Tauri-2.x-24C8DB.svg)](apps/maya-desktop/src-tauri/tauri.conf.json)
[![Gemini Live](https://img.shields.io/badge/Gemini_Live-WebSocket-4285F4.svg)](crates/maya-live-voice)

Real-time bidirectional voice · Multilingual (English / Tamil / Tanglish) · Windows UI Automation · Grounded Deep Research · Offline-First Memory

</div>

---

## Overview

Maya Assistant is a lightweight, floating desktop orb powered by [Wobnimo](https://github.com/Pouryaak/wobnimo) (`mochi`) and a modular 12-crate Rust backend. Designed for everyday laptops without a dedicated GPU, it runs audio denoising, UI Automation, security guardrails, and background memory sync locally on CPU while streaming low-latency voice and reasoning through the Gemini API.

### Key Capabilities

| Area | Details |
| --- | --- |
| **Live Voice & Barge-In** | Bidirectional WebSocket streaming (`BidiGenerateContent`) using `gemini-live-1` with `contextWindowCompression`, live transcripts, `audioStreamEnd` flush, and WebSocket close/error diagnostics surfaced via `#live-toast`. |
| **Audio Pipeline** | Browser WebRTC AEC/AGC + pure-Rust **RNNoise** (`nnnoiseless`) + adaptive VAD speech gate with linear-interpolation resampling to suppress steady background noise without dropping quiet speech. |
| **Multilingual** | Automatic **English, Tamil (தமிழ்), and Tanglish** detection and matching while preserving technical terminology. |
| **Context-Aware Help & Deep Research** | `get_desktop_context` captures active window title, recent tabs, and a live `GetForegroundWindow()` UI Automation snapshot; `deep_research` combines bounded **arXiv + GitHub** lookups with **Gemini Google Search grounding** for step-by-step guidance. |
| **Windows Computer Control (CUA)** | Native `open_app`, `focus_window`, `inspect_ui_tree`, `click_element`, `click`, `type_text` (base64 UTF-8 clipboard paste supporting Unicode/Tamil with clipboard restore), `press_key`, `get_screen_info`, and allow-listed `run_shell`. |
| **Offline-First Memory** | Dockerized **Hindsight** (6 auto-created banks) + **PostgreSQL 17 (`pgvector`)** + **Graphify**, backed by a durable local queue (`data/pending_memories.json`) that syncs automatically every 45s. |
| **Security & Guardrails** | Secret redaction, sensitive-path blocking, destructive-command & interpreter flag filtering, SSRF IPv4/IPv6 protection, SendKeys/`cmd` escaping, configurable approval gating, and `Ctrl+Shift+Esc` emergency stop. |

---

## Architecture

```mermaid
flowchart LR
    U[Microphone & Desktop] --> D[Tauri 2 + Wobnimo Orb]
    D --> A[maya-audio<br/>RNNoise + Adaptive VAD]
    A --> LV[maya-live-voice<br/>Gemini Live WebSocket]
    LV <--> G[Gemini API<br/>gemini-live-1 / gemini-3.5-flash-lite]
    LV --> S[maya-security<br/>Guardrails & Policy]
    S --> C[maya-cua<br/>UI Automation + Clipboard Paste]
    LV --> R[maya-research<br/>arXiv + GitHub + Search]
    D --> O[maya-observer<br/>Active Window & Offline Queue]
    O --> M[maya-memory<br/>Hindsight + pgvector]
    R --> GR[maya-graph<br/>Graphify Knowledge Graph]
```

### Desktop Controls

- **Single-click orb** — Toggle Maya Live Voice ON / OFF (starts/stops background scheduler, watcher, and memory sync).
- **Drag** — Move the transparent floating orb anywhere on screen.
- **Emergency stop** — `Ctrl+Shift+Esc` immediately halts voice and CUA actions.
- **Auto-start** — Optional Windows login launch via `tauri-plugin-autostart`.

---

## Repository Layout

```text
apps/maya-desktop/      Tauri 2 + Wobnimo floating desktop app (standalone Windows binary)
crates/
  maya-core/            State machine, TOML config loader, runtime snapshot
  maya-security/        Permission gate, shell allow-list, redaction, SSRF & emergency stop
  maya-language/        English / Tamil / Tanglish detection & prompt rules
  maya-gemini/          Gemini REST client (chat, function calling, Search grounding)
  maya-audio/           Pure-Rust RNNoise denoiser, adaptive VAD gate, PCM16 helpers
  maya-live-voice/      Gemini Live WebSocket client & barge-in controller
  maya-research/        Bounded arXiv + GitHub research engine
  maya-memory/          Hindsight REST client (6 auto-created banks, secret redaction)
  maya-graph/           Graphify CLI wrapper + personal research knowledge graph
  maya-observer/        Approved-project observer, offline sync queue & insights
  maya-cua/             Windows UI Automation, clipboard paste typing & guarded executor
  maya-scheduler/       Background research, watcher & Hindsight sync scheduler
config/maya.toml        Runtime configuration (models, hotkey, approved folders, security)
services/
  docker-compose.yml    postgres (55432), hindsight (18888 / 19999), graphify
  graphify/Dockerfile   Graphify container image
docs/windows-setup.md   Windows 11 setup guide
```

---

## Getting Started

### Prerequisites

- **Rust** (stable toolchain, 2021 edition)
- **Node.js** 20+ and npm
- **Docker Desktop** (for Hindsight + PostgreSQL `pgvector` + Graphify)
- **Google AI Studio API key** (`GEMINI_API_KEY` — standard or `AQ.` authorization key)

### 1. Configure Environment

```bash
cp .env.example .env
```

Set `GEMINI_API_KEY` (and optional overrides) in `.env`:

| Variable | Purpose | Default |
| --- | --- | --- |
| `GEMINI_API_KEY` | Gemini REST & Live API key (kept strictly in Rust backend) | *(required)* |
| `MAYA_GEMINI_TEXT_MODEL` | Overrides `gemini.text_model` in `config/maya.toml` | `gemini-3.5-flash-lite` |
| `MAYA_GEMINI_LIVE_MODEL` | Overrides `gemini.live_model` in `config/maya.toml` | `gemini-live-1` |
| `HINDSIGHT_API_URL` | Local Hindsight REST API endpoint | `http://localhost:18888` |
| `POSTGRES_PASSWORD` | Password for local Docker `maya-assistant-postgres` | *(set locally)* |

> **Note:** Never commit `.env`. Security policy defaults can be tuned under `[security]` in [config/maya.toml](config/maya.toml) (`require_approval_for_consequential_actions`, `cua_enabled_by_default`).

### 2. Start Memory Services (Optional)

```bash
docker compose -f services/docker-compose.yml --env-file .env up -d
```

| Service | Host Port | Description |
| --- | --- | --- |
| `maya-assistant-postgres` | `127.0.0.1:55432` | PostgreSQL 17 with `pgvector` |
| `maya-assistant-hindsight` | `127.0.0.1:18888` (API) / `19999` (UI) | Long-term memory banks |
| `maya-assistant-graphify` | internal | Knowledge graph container |

### 3. Build & Run on Windows 11

```powershell
cd apps\maya-desktop
npm install
npm run tauri build
```

For full Windows setup and troubleshooting, see [docs/windows-setup.md](docs/windows-setup.md).

---

## Verification

```bash
# Run all unit tests across the 12 Rust crates
cargo test --workspace

# Run Clippy lints
cargo clippy --workspace --all-targets

# Type-check and build the desktop frontend
npm --prefix apps/maya-desktop run build

# Validate Docker Compose config
docker compose -f services/docker-compose.yml config --quiet
```

---

## Security

See [SECURITY.md](SECURITY.md) for the guardrail architecture, shell/SSRF protections, and vulnerability reporting instructions.

## License

Released under the [MIT License](LICENSE). Built by [Maheswaran R M (@Maheswaran101)](https://github.com/Maheswaran101).
