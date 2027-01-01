# Maya Assistant

Your always-on, CPU-friendly personal AI research and work companion.

- **Primary AI:** Gemini API (text, reasoning, search grounding, tool calling) & Gemini Live (`gemini-live-1` configurable)
- **Desktop shell:** Rust + Tauri 2 + [Wobnimo](https://github.com/Pouryaak/wobnimo) 3D mascot
- **Languages:** Automatic **English, Tamil (தமிழ்), and Tanglish** detection & response mode
- **Memory (Docker):** Hindsight + PostgreSQL 17 (`pgvector`), capped for 16 GB RAM laptops (no GPU needed)
- **Code & Research Graphs (Phase 4):** Graphify CLI + personal research graph
- **Computer Control (Phase 6):** Pluggable host-side CUA adapter with Rust permission gate & emergency stop

## Repository layout

```text
apps/maya-desktop/      Tauri 2 + Wobnimo floating desktop companion
crates/
  maya-core/            State machine, TOML config loader, runtime snapshot
  maya-security/        Permission gate, approved-folder checks, emergency stop
  maya-language/        English / Tamil / Tanglish detection & prompt rules
config/maya.toml        Runtime configuration (models, hotkey, privacy defaults)
services/
  docker-compose.yml    Hindsight + PostgreSQL 17 (pgvector)
docs/windows-setup.md   Windows 11 PowerShell setup guide
```

## Phase 1 status

Implemented and ready to run:
- Rust workspace with `maya-core`, `maya-security`, and `maya-language` (with unit tests)
- Tauri 2 + Wobnimo (`<wobnimo-mascot>`) floating always-on-top desktop shell
- One-click **Activate**, **Pause/Resume**, **EN · தமிழ் · Tanglish** mode cycle, `Ctrl+Space` toggle (`Ctrl+Shift+Space` fallback), and `Ctrl+Shift+Escape` emergency stop
- Configurable `config/maya.toml`, `.env.example`, and CPU-friendly `services/docker-compose.yml`

## Quick verification (Linux / macOS / Windows)

```bash
# 1. Run Rust unit tests for core crates
cargo test

# 2. Build the Wobnimo desktop frontend
cd apps/maya-desktop
npm install
npm run build

# 3. Validate Docker Compose config
docker compose -f ../../services/docker-compose.yml config
```

For full Windows 11 launch instructions (`npm run tauri dev`), see [docs/windows-setup.md](docs/windows-setup.md).

## Roadmap

1. **Phase 1 (done):** Core crates, Tauri 2 + Wobnimo floating orb, shortcuts, config, Docker Compose
2. **Phase 2:** `maya-gemini` client (streaming chat, function calling, Search grounding)
3. **Phase 3:** `maya-audio` + `maya-live-voice` (Gemini Live, CPU noise suppression/VAD, barge-in)
4. **Phase 4:** `maya-memory` (Hindsight) + `maya-graph` (Graphify + research graph)
5. **Phase 5:** `maya-research` + `maya-observer` (arXiv/HF/GitHub, approved folder watcher, briefings)
6. **Phase 6:** `maya-cua` host driver integration + full control-room dashboard
