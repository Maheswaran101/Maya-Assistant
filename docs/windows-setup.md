# Windows 11 Setup Guide (16 GB RAM, No GPU)

## Prerequisites

1. **Rust:** https://rustup.rs/
2. **Node.js LTS (20+):** https://nodejs.org/
3. **Microsoft C++ Build Tools:** https://visualstudio.microsoft.com/visual-cpp-build-tools/ (select *Desktop development with C++*)
4. **WebView2 Runtime:** https://developer.microsoft.com/en-us/microsoft-edge/webview2/ (usually preinstalled on Windows 11)
5. **Docker Desktop (WSL2 backend):** https://docs.docker.com/desktop/setup/install/windows-install/
6. **Git:** https://git-scm.com/downloads/win

Verify in PowerShell:

```powershell
rustc --version
cargo --version
node --version
npm --version
docker --version
docker compose version
```

## Run Maya Desktop (Phase 1)

```powershell
git clone https://github.com/Maheswaran101/Maya-Assistant.git
cd Maya-Assistant
copy .env.example .env
# Edit .env and set GEMINI_API_KEY and POSTGRES_PASSWORD

# Verify Rust core crates
cargo test

# Install frontend dependencies and launch Maya
cd apps\maya-desktop
npm install
npm run tauri dev
```

Expected result:
- Maya opens as a floating, always-on-top rounded window with the animated **Wobnimo** `mochi` mascot.
- **Activate** switches Maya to `working` (background mode).
- **Pause / Resume** toggles `sleeping` / `idle`.
- **Auto (EN · தமிழ் · Ta)** cycles language modes.
- **Ctrl + Space** hides/shows Maya (falls back to **Ctrl + Shift + Space** if occupied).
- **Ctrl + Shift + Esc** triggers the emergency stop flag in `maya-security`.

## Start Local Memory Services (Optional in Phase 1)

```powershell
cd Maya-Assistant
docker compose -f services\docker-compose.yml --env-file .env up -d
docker ps
```

Resource limits in `services/docker-compose.yml` cap PostgreSQL at `1536M` / `1.5` CPUs and Hindsight at `2560M` / `2.0` CPUs (~4 GB total) so plenty of RAM stays free on your 16 GB laptop.
