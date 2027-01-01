import "./style.css";
import "wobnimo/element";
import {
  LANGUAGE_LABELS,
  STATUS_COPY,
  nextLanguageMode,
  type LanguageMode,
  type MayaState,
  type RuntimeSnapshot,
} from "./state";

const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let currentState: MayaState = "idle";
let currentLanguage: LanguageMode = "auto";
let backgroundActive = false;
let paused = false;
let activeShortcut = "Ctrl+Space";

const app = document.querySelector<HTMLDivElement>("#app")!;
app.innerHTML = `
  <main class="maya" data-tauri-drag-region>
    <header class="topbar" data-tauri-drag-region>
      <div class="brand-group" data-tauri-drag-region>
        <span class="status-dot" id="dot" data-state="idle"></span>
        <span class="brand">MAYA</span>
      </div>
      <div class="top-actions">
        <button id="stop" class="icon-btn danger" title="Emergency stop (Ctrl+Shift+Esc)" aria-label="Emergency stop">■</button>
        <button id="hide" class="icon-btn" title="Hide Maya" aria-label="Hide Maya">−</button>
      </div>
    </header>

    <section class="avatar-area" data-tauri-drag-region>
      <wobnimo-mascot id="mascot" character="mochi" state="idle"></wobnimo-mascot>
    </section>

    <p class="status" id="status">Maya is ready</p>

    <section class="controls">
      <button id="activate" class="primary">Activate</button>
      <button id="pause">Pause</button>
      <button id="language" class="wide">Auto (EN · தமிழ் · Ta)</button>
    </section>

    <footer class="hint" id="hint">Ctrl + Space to toggle · Stop: Ctrl + Shift + Esc</footer>
  </main>
`;

const mascot = document.querySelector("#mascot")!;
const dot = document.querySelector<HTMLSpanElement>("#dot")!;
const statusEl = document.querySelector<HTMLParagraphElement>("#status")!;
const activateBtn = document.querySelector<HTMLButtonElement>("#activate")!;
const pauseBtn = document.querySelector<HTMLButtonElement>("#pause")!;
const languageBtn = document.querySelector<HTMLButtonElement>("#language")!;
const stopBtn = document.querySelector<HTMLButtonElement>("#stop")!;
const hideBtn = document.querySelector<HTMLButtonElement>("#hide")!;
const hintEl = document.querySelector<HTMLElement>("#hint")!;

function render(customMessage?: string) {
  mascot.setAttribute("state", currentState);
  dot.dataset.state = currentState;
  statusEl.textContent =
    customMessage ?? STATUS_COPY[currentState][currentLanguage];
  activateBtn.textContent = backgroundActive ? "Active" : "Activate";
  activateBtn.classList.toggle("is-active", backgroundActive);
  pauseBtn.textContent = paused ? "Resume" : "Pause";
  languageBtn.textContent = LANGUAGE_LABELS[currentLanguage];
  hintEl.textContent = `${activeShortcut} to toggle · Stop: Ctrl + Shift + Esc`;
}

async function invokeBackend<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T | null> {
  if (!isTauri) return null;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<T>(cmd, args);
  } catch (err) {
    console.error(`Maya command '${cmd}' failed:`, err);
    return null;
  }
}

function applySnapshot(snapshot: RuntimeSnapshot | null) {
  if (!snapshot) return;
  currentState = snapshot.state;
  backgroundActive = snapshot.background_active;
  paused = snapshot.paused;
  activeShortcut = snapshot.global_shortcut;
  mascot.setAttribute("character", snapshot.mascot);
  render();
}

async function handleActivate() {
  if (backgroundActive) {
    currentState = "idle";
    backgroundActive = false;
    paused = false;
    render();
    const snap = await invokeBackend<RuntimeSnapshot>("resume_maya");
    applySnapshot(snap);
    return;
  }

  currentState = "thinking";
  render();
  const snap = await invokeBackend<RuntimeSnapshot>("activate_maya_background");
  if (snap) {
    applySnapshot(snap);
  } else {
    setTimeout(() => {
      backgroundActive = true;
      paused = false;
      currentState = "working";
      render();
    }, 350);
  }
}

async function handlePauseToggle() {
  if (paused) {
    paused = false;
    currentState = "idle";
    render();
    applySnapshot(await invokeBackend<RuntimeSnapshot>("resume_maya"));
  } else {
    paused = true;
    backgroundActive = false;
    currentState = "sleeping";
    render();
    applySnapshot(await invokeBackend<RuntimeSnapshot>("pause_maya"));
  }
}

async function handleLanguageCycle() {
  currentLanguage = nextLanguageMode(currentLanguage);
  render();
  await invokeBackend("set_language_mode", { mode: currentLanguage });
}

async function handleEmergencyStop() {
  paused = true;
  backgroundActive = false;
  currentState = "sleeping";
  render("Emergency stop active");
  await invokeBackend("trigger_emergency_stop");
}

async function setupTauriWindow() {
  if (!isTauri) return;

  const snap = await invokeBackend<RuntimeSnapshot>("get_runtime_snapshot");
  applySnapshot(snap);

  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const { register } = await import("@tauri-apps/plugin-global-shortcut");
  const win = getCurrentWindow();

  hideBtn.addEventListener("click", async () => {
    await win.hide();
  });

  const toggleWindow = async () => {
    if (await win.isVisible()) {
      await win.hide();
    } else {
      await win.show();
      await win.setFocus();
    }
  };

  try {
    await register(activeShortcut, toggleWindow);
  } catch (err) {
    console.warn(`${activeShortcut} unavailable, trying Ctrl+Shift+Space:`, err);
    activeShortcut = "Ctrl+Shift+Space";
    render();
    try {
      await register(activeShortcut, toggleWindow);
    } catch (fallbackErr) {
      console.error("Failed to register fallback shortcut:", fallbackErr);
    }
  }

  try {
    await register("Ctrl+Shift+Escape", handleEmergencyStop);
  } catch (err) {
    console.warn("Could not register emergency stop shortcut:", err);
  }
}

activateBtn.addEventListener("click", handleActivate);
pauseBtn.addEventListener("click", handlePauseToggle);
languageBtn.addEventListener("click", handleLanguageCycle);
stopBtn.addEventListener("click", handleEmergencyStop);

if (!isTauri) {
  hideBtn.addEventListener("click", () => {
    currentState = currentState === "sleeping" ? "idle" : "sleeping";
    paused = currentState === "sleeping";
    render();
  });
}

render();
void setupTauriWindow();
