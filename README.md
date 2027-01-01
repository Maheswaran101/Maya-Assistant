# Maya Assistant

Your always-on, CPU-friendly personal AI research and work companion — built for **Mahes**.

- **Primary AI (Cloud):** Gemini API (`gemini-3.5-flash-lite` for text, reasoning, search grounding, tool calling & Hindsight extraction) and Gemini Live (`gemini-live-1` for bidirectional voice over WebSocket). *Note: Cloud API is required because the target 16 GB RAM laptop has no dedicated GPU for local LLMs.*
- **Desktop shell:** Rust + Tauri 2 + [Wobnimo](https://github.com/Pouryaak/wobnimo) 3D mascot (`mochi`)
  - Compact transparent **`140×140` floating orb** docked at bottom-right (no extra dot or card clutter)
  - **Drag** anywhere on screen (`startDragging()`)
  - **Single-click** toggles Maya ON/OFF (starts/stops background scheduler, watcher, offline queue sync, and Gemini Live voice)
  - **Double-click / right-click / `Ctrl+Alt+Space`** opens the **`300×280` mini-chat popup**
  - **Auto-start** at Windows login via `tauri-plugin-autostart`
- **Audio & Noise Cancellation:** WebRTC AEC/NS/AGC + pure-Rust **RNNoise** (`nnnoiseless`) + **neural VAD speech-probability gate** (`12`-frame hangover) to suppress background noise and distant chatter (for loud nearby voices, a headset mic gives best results)
- **Languages:** Automatic **English, Tamil (தமிழ்), and Tanglish** detection & response mode (preserves technical terms)
- **Memory (Docker — `maya-assistant`):** Hindsight (all **6 memory banks** auto-created on startup via `PUT /v1/default/banks/{bank_id}`) + PostgreSQL 17 (`pgvector`) + Graphify (`graphifyy`)
  - `maya-assistant-postgres`: `127.0.0.1:55432 -> 5432`
  - `maya-assistant-hindsight`: `127.0.0.1:18888 -> 8888` (API) · `127.0.0.1:19999 -> 9999` (Control Plane UI)
  - `maya-assistant-graphify`: internal container (`graphifyy`)
- **Offline-First Work Observer:** Durable local queue (`data/pending_memories.json`), privacy-filtered active window titles, approved-folder `notify` watcher (`C:\Maya-Assistant` by default), and Git HEAD tracker; auto-syncs to Hindsight every 45s even while `GEMINI_API_KEY` is off
- **Deep Research:** Fast bounded arXiv + GitHub discovery (6s timeout) with evidence labels
- **Security & Guardrails:** Secret redaction, sensitive-path blocking (Windows & Unix), dangerous-command blocking, SSRF protection, and `Ctrl+Shift+Esc` emergency stop
- **Computer Control (CUA):** Native host `NativeCuaDriver` (`open_app`, `run_shell`, Windows UI Automation `InspectUiTree` + `FocusWindow`) behind `GuardedCuaExecutor` with Approve/Deny cards (ON by default, gated by safety policy)

## Repository layout

```text
apps/maya-desktop/      Tauri 2 + Wobnimo floating desktop companion (standalone Windows .exe)
crates/
  maya-core/            State machine, TOML config loader, runtime snapshot
  maya-security/        Permission gate, guardrails, redaction, SSRF & emergency stop
  maya-language/        English / Tamil / Tanglish detection & prompt rules
  maya-gemini/          Gemini API client (chat, function calling, Search grounding)
  maya-audio/           Pure-Rust RNNoise denoiser, neural VAD gate, PCM16 helpers
  maya-live-voice/      Gemini Live WebSocket client (BidiGenerateContent) & barge-in controller
  maya-research/        Fast bounded arXiv + GitHub research engine
  maya-memory/          Hindsight REST client (6 auto-created banks, secret redaction)
  maya-graph/           Graphify CLI wrapper + Personal Research Knowledge Graph
  maya-observer/        Approved-project work observer, offline sync queue & recurring-error insights
  maya-cua/             Native host CUA driver (including UI Automation) & guarded executor
  maya-scheduler/       Background research, watcher & Hindsight sync scheduler
config/maya.toml        Runtime configuration (models, hotkey, approved_folders, privacy defaults)
services/
  docker-compose.yml    maya-assistant-postgres (55432), hindsight (18888/19999), graphify
  graphify/Dockerfile   Reusable Graphify container image
docs/windows-setup.md   Windows 11 setup guide
```

## Quick verification

```bash
# 1. Run all Rust unit tests across the 12 crates
cargo test --workspace

# 2. Lint check
cargo clippy --workspace --all-targets -- -D warnings

# 3. Build the Wobnimo desktop frontend
npm --prefix apps/maya-desktop run build

# 4. Validate Docker Compose config
docker compose -f services/docker-compose.yml config
```

## Standalone Windows 11 Build (no CMD window)

```cmd
cd C:\Maya-Assistant
git checkout main
git pull origin main
docker compose -f services\docker-compose.yml --env-file .env up -d
cd apps\maya-desktop
npm install
npm run tauri build
```

Then run the generated installer at `apps\maya-desktop\src-tauri\target\release\bundle\nsis\Maya_0.1.0_x64-setup.exe`. For more setup details, see [docs/windows-setup.md](docs/windows-setup.md).
