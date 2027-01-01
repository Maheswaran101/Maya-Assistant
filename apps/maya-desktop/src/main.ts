import "./style.css";
import "wobnimo/element";
import {
  LANGUAGE_LABELS,
  STATUS_COPY,
  nextLanguageMode,
  type GeminiStatus,
  type GroundingSource,
  type LanguageMode,
  type MayaChatReply,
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
let searchEnabled = false;
let sending = false;

const app = document.querySelector<HTMLDivElement>("#app")!;
app.innerHTML = `
  <main class="maya">
    <header class="topbar" data-tauri-drag-region>
      <div class="brand-group" data-tauri-drag-region>
        <span class="status-dot" id="dot" data-state="idle"></span>
        <span class="brand">MAYA</span>
        <span class="key-badge" id="key-badge" title="Gemini API key status">Key?</span>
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

    <section class="chat-panel">
      <div class="chat-log" id="chat-log">
        <div class="msg maya-msg">
          <div class="msg-text">Ask me anything in English, தமிழ், or Tanglish.</div>
        </div>
      </div>

      <form class="chat-form" id="chat-form">
        <input
          id="chat-input"
          type="text"
          placeholder="Message Maya..."
          autocomplete="off"
        />
        <button type="submit" id="send-btn" class="primary">Send</button>
      </form>

      <div class="chat-meta">
        <button type="button" id="search-toggle" class="chip">Search: Off</button>
        <button type="button" id="clear-chat" class="chip">Clear</button>
      </div>
    </section>

    <footer class="hint" id="hint">Ctrl + Space to toggle · Stop: Ctrl + Shift + Esc</footer>
  </main>
`;

const mascot = document.querySelector("#mascot")!;
const dot = document.querySelector<HTMLSpanElement>("#dot")!;
const keyBadge = document.querySelector<HTMLSpanElement>("#key-badge")!;
const statusEl = document.querySelector<HTMLParagraphElement>("#status")!;
const activateBtn = document.querySelector<HTMLButtonElement>("#activate")!;
const pauseBtn = document.querySelector<HTMLButtonElement>("#pause")!;
const languageBtn = document.querySelector<HTMLButtonElement>("#language")!;
const stopBtn = document.querySelector<HTMLButtonElement>("#stop")!;
const hideBtn = document.querySelector<HTMLButtonElement>("#hide")!;
const hintEl = document.querySelector<HTMLElement>("#hint")!;
const chatLog = document.querySelector<HTMLDivElement>("#chat-log")!;
const chatForm = document.querySelector<HTMLFormElement>("#chat-form")!;
const chatInput = document.querySelector<HTMLInputElement>("#chat-input")!;
const sendBtn = document.querySelector<HTMLButtonElement>("#send-btn")!;
const searchToggle = document.querySelector<HTMLButtonElement>("#search-toggle")!;
const clearChatBtn = document.querySelector<HTMLButtonElement>("#clear-chat")!;

function render(customMessage?: string) {
  mascot.setAttribute("state", currentState);
  dot.dataset.state = currentState;
  statusEl.textContent =
    customMessage ?? STATUS_COPY[currentState][currentLanguage];
  activateBtn.textContent = backgroundActive ? "Active" : "Activate";
  activateBtn.classList.toggle("is-active", backgroundActive);
  pauseBtn.textContent = paused ? "Resume" : "Pause";
  languageBtn.textContent = LANGUAGE_LABELS[currentLanguage];
  searchToggle.textContent = searchEnabled ? "Search: On" : "Search: Off";
  searchToggle.classList.toggle("is-on", searchEnabled);
  sendBtn.disabled = sending;
  chatInput.disabled = sending;
  hintEl.textContent = `${activeShortcut} to toggle · Stop: Ctrl + Shift + Esc`;
}

function appendMessage(
  role: "user" | "maya" | "error",
  text: string,
  badge?: string,
  sources?: GroundingSource[],
) {
  const wrapper = document.createElement("div");
  wrapper.className = `msg ${role}-msg`;

  if (badge) {
    const meta = document.createElement("div");
    meta.className = "msg-meta";
    meta.textContent = badge;
    wrapper.appendChild(meta);
  }

  const body = document.createElement("div");
  body.className = "msg-text";
  body.textContent = text;
  wrapper.appendChild(body);

  if (sources && sources.length > 0) {
    const list = document.createElement("div");
    list.className = "msg-sources";
    for (const src of sources.slice(0, 3)) {
      const link = document.createElement("a");
      link.href = src.uri;
      link.target = "_blank";
      link.rel = "noreferrer";
      link.textContent = src.title;
      list.appendChild(link);
    }
    wrapper.appendChild(list);
  }

  chatLog.appendChild(wrapper);
  chatLog.scrollTop = chatLog.scrollHeight;
}

async function invokeBackend<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T | null> {
  if (!isTauri) return null;
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<T>(cmd, args);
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

function applyGeminiStatus(status: GeminiStatus | null) {
  if (!status) {
    keyBadge.textContent = "Preview";
    keyBadge.className = "key-badge";
    keyBadge.title = "Browser preview mode — run npm run tauri dev for Gemini backend";
    return;
  }
  keyBadge.textContent = status.api_key_configured ? "Gemini" : "No key";
  keyBadge.className = status.api_key_configured
    ? "key-badge ok"
    : "key-badge warn";
  keyBadge.title = status.api_key_configured
    ? `Connected model: ${status.text_model} (Live: ${status.live_model})`
    : "Set GEMINI_API_KEY in .env and restart Maya";
}

async function handleActivate() {
  if (backgroundActive) {
    currentState = "idle";
    backgroundActive = false;
    paused = false;
    render();
    try {
      applySnapshot(await invokeBackend<RuntimeSnapshot>("resume_maya"));
    } catch (err) {
      console.error(err);
    }
    return;
  }

  currentState = "thinking";
  render();
  try {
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
  } catch (err) {
    console.error(err);
    currentState = "error";
    render(String(err));
  }
}

async function handlePauseToggle() {
  try {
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
  } catch (err) {
    console.error(err);
  }
}

async function handleLanguageCycle() {
  currentLanguage = nextLanguageMode(currentLanguage);
  render();
  try {
    await invokeBackend("set_language_mode", { mode: currentLanguage });
  } catch (err) {
    console.error(err);
  }
}

async function handleEmergencyStop() {
  paused = true;
  backgroundActive = false;
  currentState = "sleeping";
  render("Emergency stop active");
  try {
    await invokeBackend("trigger_emergency_stop");
  } catch (err) {
    console.error(err);
  }
}

async function handleChatSubmit(event: SubmitEvent) {
  event.preventDefault();
  const message = chatInput.value.trim();
  if (!message || sending) return;

  chatInput.value = "";
  appendMessage("user", message);

  if (!isTauri) {
    appendMessage(
      "maya",
      "Run `npm run tauri dev` with your GEMINI_API_KEY in .env to talk to live Gemini.",
      "Preview",
    );
    return;
  }

  sending = true;
  currentState = "thinking";
  render();

  try {
    const reply = await invokeBackend<MayaChatReply>("chat_with_maya", {
      message,
      useSearch: searchEnabled,
    });
    if (reply) {
      currentState = "speaking";
      render();
      appendMessage(
        "maya",
        reply.text || "(No text returned)",
        reply.detected_language,
        reply.grounding_sources,
      );
      setTimeout(() => {
        if (!paused) {
          currentState = backgroundActive ? "working" : "idle";
          render();
        }
      }, 1400);
    }
  } catch (err) {
    currentState = "error";
    render("Gemini request failed");
    appendMessage("error", String(err));
  } finally {
    sending = false;
    render();
    chatInput.focus();
  }
}

async function setupTauriWindow() {
  if (!isTauri) {
    applyGeminiStatus(null);
    return;
  }

  try {
    applySnapshot(await invokeBackend<RuntimeSnapshot>("get_runtime_snapshot"));
    applyGeminiStatus(await invokeBackend<GeminiStatus>("get_gemini_status"));
  } catch (err) {
    console.error("Failed to load Maya status:", err);
  }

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
      chatInput.focus();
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
chatForm.addEventListener("submit", handleChatSubmit);
searchToggle.addEventListener("click", () => {
  searchEnabled = !searchEnabled;
  render();
});
clearChatBtn.addEventListener("click", async () => {
  chatLog.innerHTML = "";
  appendMessage("maya", "Chat cleared. Ask anything in EN, தமிழ், or Tanglish.");
  try {
    await invokeBackend("clear_chat_history");
  } catch (err) {
    console.error(err);
  }
});

if (!isTauri) {
  hideBtn.addEventListener("click", () => {
    currentState = currentState === "sleeping" ? "idle" : "sleeping";
    paused = currentState === "sleeping";
    render();
  });
}

render();
void setupTauriWindow();
