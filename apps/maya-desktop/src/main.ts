import "./style.css";
import "wobnimo/element";
import { Pcm24kPlayer, downsampleToPcm16Base64 } from "./liveAudio";
import {
  LANGUAGE_LABELS,
  STATUS_COPY,
  nextLanguageMode,
  type GeminiStatus,
  type GroundingSource,
  type LanguageMode,
  type MayaChatReply,
  type MayaResearchReply,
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
let micActive = false;
let micStream: MediaStream | null = null;
let audioCtx: AudioContext | null = null;
let processorNode: ScriptProcessorNode | null = null;
let vadTimer: number | null = null;
let liveUnlisten: (() => void) | null = null;
const pcmPlayer = new Pcm24kPlayer();

let compactMode = true;

const app = document.querySelector<HTMLDivElement>("#app")!;
app.innerHTML = `
  <main class="maya compact" id="maya-root">
    <header class="topbar" data-tauri-drag-region>
      <div class="brand-group" data-tauri-drag-region>
        <span class="status-dot" id="dot" data-state="idle"></span>
        <span class="brand">MAYA</span>
        <span class="key-badge" id="key-badge" title="Gemini API key status">Key?</span>
      </div>
      <div class="top-actions">
        <button id="stop" class="icon-btn danger" title="Emergency stop (Ctrl+Shift+Esc)" aria-label="Emergency stop">■</button>
        <button id="hide" class="icon-btn" title="Shrink to orb" aria-label="Shrink to orb">−</button>
      </div>
    </header>

    <section class="avatar-area" data-tauri-drag-region>
      <wobnimo-mascot id="mascot" character="mochi" state="idle" title="Click: ON/OFF · Drag: move · Double-click: open chat"></wobnimo-mascot>
    </section>

    <div class="vad-meter" id="vad-meter" aria-hidden="true">
      <div class="vad-fill" id="vad-fill"></div>
    </div>

    <p class="status" id="status">Ready for Mahes</p>

    <section class="controls">
      <button id="activate" class="primary">Activate</button>
      <button id="pause">Pause</button>
      <button id="voice">Voice: Off</button>
      <button id="language">Auto (EN · தமிழ் · Ta)</button>
    </section>

    <section class="chat-panel">
      <div class="chat-log" id="chat-log">
        <div class="msg maya-msg">
          <div class="msg-text">Hey Mahes — ask or speak in English, தமிழ், or Tanglish.</div>
        </div>
      </div>

      <form class="chat-form" id="chat-form">
        <input
          id="chat-input"
          type="text"
          placeholder="Message or research topic..."
          autocomplete="off"
        />
        <button type="submit" id="send-btn" class="primary">Send</button>
      </form>

      <div class="chat-meta">
        <div class="chip-group">
          <button type="button" id="search-toggle" class="chip">Search: Off</button>
          <button type="button" id="cua-toggle" class="chip">CUA: Off</button>
          <button type="button" id="research-btn" class="chip accent">Research</button>
        </div>
        <button type="button" id="clear-chat" class="chip">Clear</button>
      </div>
    </section>

    <footer class="hint" id="hint">Ctrl + Space to toggle · Stop: Ctrl + Shift + Esc</footer>
  </main>
`;

const mayaRoot = document.querySelector<HTMLElement>("#maya-root")!;
const mascot = document.querySelector("#mascot")!;
const dot = document.querySelector<HTMLSpanElement>("#dot")!;
const keyBadge = document.querySelector<HTMLSpanElement>("#key-badge")!;
const statusEl = document.querySelector<HTMLParagraphElement>("#status")!;
const vadMeter = document.querySelector<HTMLDivElement>("#vad-meter")!;
const vadFill = document.querySelector<HTMLDivElement>("#vad-fill")!;
const activateBtn = document.querySelector<HTMLButtonElement>("#activate")!;
const pauseBtn = document.querySelector<HTMLButtonElement>("#pause")!;
const voiceBtn = document.querySelector<HTMLButtonElement>("#voice")!;
const languageBtn = document.querySelector<HTMLButtonElement>("#language")!;
const stopBtn = document.querySelector<HTMLButtonElement>("#stop")!;
const hideBtn = document.querySelector<HTMLButtonElement>("#hide")!;
const hintEl = document.querySelector<HTMLElement>("#hint")!;
const chatLog = document.querySelector<HTMLDivElement>("#chat-log")!;
const chatForm = document.querySelector<HTMLFormElement>("#chat-form")!;
const chatInput = document.querySelector<HTMLInputElement>("#chat-input")!;
const sendBtn = document.querySelector<HTMLButtonElement>("#send-btn")!;
const searchToggle = document.querySelector<HTMLButtonElement>("#search-toggle")!;
const cuaToggle = document.querySelector<HTMLButtonElement>("#cua-toggle")!;
const researchBtn = document.querySelector<HTMLButtonElement>("#research-btn")!;
const clearChatBtn = document.querySelector<HTMLButtonElement>("#clear-chat")!;
let cuaEnabled = true;

async function setCompactMode(next: boolean) {
  compactMode = next;
  mayaRoot.classList.toggle("compact", next);
  try {
    await invokeBackend("set_compact_mode", { compact: next });
  } catch (err) {
    console.error(err);
  }
}

function render(customMessage?: string) {
  mayaRoot.classList.toggle("compact", compactMode);
  mascot.setAttribute("state", currentState);
  dot.dataset.state = currentState;
  statusEl.textContent =
    customMessage ?? STATUS_COPY[currentState][currentLanguage];
  activateBtn.textContent = backgroundActive ? "Active" : "Activate";
  activateBtn.classList.toggle("is-active", backgroundActive);
  pauseBtn.textContent = paused ? "Resume" : "Pause";
  voiceBtn.textContent = micActive ? "Voice: On" : "Voice: Off";
  voiceBtn.classList.toggle("is-active", micActive);
  vadMeter.classList.toggle("is-visible", micActive);
  languageBtn.textContent = LANGUAGE_LABELS[currentLanguage];
  searchToggle.textContent = searchEnabled ? "Search: On" : "Search: Off";
  searchToggle.classList.toggle("is-on", searchEnabled);
  cuaToggle.textContent = cuaEnabled ? "CUA: On" : "CUA: Off";
  cuaToggle.classList.toggle("is-on", cuaEnabled);
  sendBtn.disabled = sending;
  researchBtn.disabled = sending;
  chatInput.disabled = sending;
  hintEl.textContent = `${activeShortcut} to toggle · Stop: Ctrl + Shift + Esc`;
}

function appendApprovalCard(call: { name: string; args: unknown }) {
  const argsObj = (call.args ?? {}) as Record<string, unknown>;
  let action: Record<string, unknown> | null = null;
  let summary = "";

  if (call.name === "open_app" && typeof argsObj.name === "string") {
    action = { type: "open_app", name: argsObj.name };
    summary = `Open app: ${argsObj.name}`;
  } else if (call.name === "run_shell" && typeof argsObj.command === "string") {
    action = { type: "run_shell", command: argsObj.command };
    summary = `Run command: ${argsObj.command}`;
  } else {
    return;
  }

  const card = document.createElement("div");
  card.className = "msg approval-card";
  const meta = document.createElement("div");
  meta.className = "msg-meta";
  meta.textContent = "Approval required (CUA)";
  const body = document.createElement("div");
  body.className = "msg-text";
  body.textContent = summary;

  const actions = document.createElement("div");
  actions.className = "approval-actions";
  const approveBtn = document.createElement("button");
  approveBtn.textContent = "Approve";
  approveBtn.className = "primary";
  const denyBtn = document.createElement("button");
  denyBtn.textContent = "Deny";

  const resolve = async (approved: boolean) => {
    approveBtn.disabled = true;
    denyBtn.disabled = true;
    try {
      const res = await invokeBackend<{ success: boolean; message: string }>(
        "approve_cua_action",
        { action, approved },
      );
      if (res) {
        appendMessage(res.success ? "maya" : "error", res.message, "CUA");
      }
    } catch (err) {
      appendMessage("error", String(err), "CUA");
    }
    card.remove();
  };

  approveBtn.addEventListener("click", () => {
    void resolve(true);
  });
  denyBtn.addEventListener("click", () => {
    void resolve(false);
  });

  actions.appendChild(approveBtn);
  actions.appendChild(denyBtn);
  card.appendChild(meta);
  card.appendChild(body);
  card.appendChild(actions);
  chatLog.appendChild(card);
  chatLog.scrollTop = chatLog.scrollHeight;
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
    for (const src of sources.slice(0, 4)) {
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
    ? `Connected: ${status.text_model} · Live: ${status.live_model}`
    : "Set GEMINI_API_KEY in .env and restart Maya";
}

function stopVoiceCapture() {
  if (vadTimer !== null) {
    window.clearInterval(vadTimer);
    vadTimer = null;
  }
  if (processorNode) {
    processorNode.disconnect();
    processorNode.onaudioprocess = null;
    processorNode = null;
  }
  if (micStream) {
    for (const track of micStream.getTracks()) {
      track.stop();
    }
    micStream = null;
  }
  if (audioCtx) {
    void audioCtx.close();
    audioCtx = null;
  }
  if (liveUnlisten) {
    liveUnlisten();
    liveUnlisten = null;
  }
  pcmPlayer.close();
  micActive = false;
  vadFill.style.width = "0%";
  if (isTauri) {
    void invokeBackend("stop_live_voice").catch(() => {});
  }
}

async function toggleVoiceCapture() {
  if (micActive) {
    stopVoiceCapture();
    currentState = backgroundActive ? "working" : paused ? "sleeping" : "idle";
    render();
    return;
  }

  try {
    if (isTauri) {
      const { listen } = await import("@tauri-apps/api/event");
      let liveUserBody: HTMLDivElement | null = null;
      let liveMayaBody: HTMLDivElement | null = null;
      const updateStreamingBubble = (role: "user" | "maya", chunk: string) => {
        const existing = role === "user" ? liveUserBody : liveMayaBody;
        if (existing) {
          existing.textContent = `${existing.textContent ?? ""}${chunk}`;
          chatLog.scrollTop = chatLog.scrollHeight;
          return;
        }
        const wrapper = document.createElement("div");
        wrapper.className = `msg ${role}-msg`;
        const meta = document.createElement("div");
        meta.className = "msg-meta";
        meta.textContent = role === "user" ? "Voice" : "Live";
        const body = document.createElement("div");
        body.className = "msg-text";
        body.textContent = chunk;
        wrapper.appendChild(meta);
        wrapper.appendChild(body);
        chatLog.appendChild(wrapper);
        chatLog.scrollTop = chatLog.scrollHeight;
        if (role === "user") {
          liveUserBody = body;
        } else {
          liveMayaBody = body;
        }
      };

      liveUnlisten = await listen<{
        kind: string;
        data?: string;
        text?: string;
        time_left?: string | null;
      }>("maya://live-event", (event) => {
        const payload = event.payload;
        if (payload.kind === "audio_base64" && payload.data) {
          currentState = "speaking";
          render();
          pcmPlayer.playBase64(payload.data);
        } else if (payload.kind === "interrupted") {
          pcmPlayer.flush();
          liveUserBody = null;
          liveMayaBody = null;
          currentState = "listening";
          render("Interrupted — listening...");
        } else if (payload.kind === "output_transcript" && payload.text) {
          updateStreamingBubble("maya", payload.text);
        } else if (payload.kind === "input_transcript" && payload.text) {
          updateStreamingBubble("user", payload.text);
        } else if (payload.kind === "turn_complete") {
          liveUserBody = null;
          liveMayaBody = null;
          if (micActive && !paused) {
            currentState = "listening";
            render();
          }
        } else if (payload.kind === "go_away") {
          stopVoiceCapture();
          currentState = "error";
          render("Live voice disconnected — click Voice to reconnect");
        }
      });

      await invokeBackend("start_live_voice");
    }

    // Hardware/browser noise cancellation + echo cancellation + AGC (CPU-friendly).
    micStream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
        channelCount: 1,
      },
    });
    audioCtx = new AudioContext();
    const source = audioCtx.createMediaStreamSource(micStream);
    const analyser = audioCtx.createAnalyser();
    analyser.fftSize = 512;
    source.connect(analyser);

    if (isTauri) {
      processorNode = audioCtx.createScriptProcessor(2048, 1, 1);
      const silentGain = audioCtx.createGain();
      silentGain.gain.value = 0;
      const sampleRate = audioCtx.sampleRate;
      processorNode.onaudioprocess = (evt) => {
        if (!micActive || paused) return;
        const input = evt.inputBuffer.getChannelData(0);
        const b64 = downsampleToPcm16Base64(input, sampleRate, 16000);
        void invokeBackend("send_live_audio", { pcm16Base64: b64 }).catch(() => {});
      };
      source.connect(processorNode);
      processorNode.connect(silentGain);
      silentGain.connect(audioCtx.destination);
    }

    const data = new Float32Array(analyser.fftSize);
    micActive = true;
    currentState = "listening";
    render();

    vadTimer = window.setInterval(() => {
      analyser.getFloatTimeDomainData(data);
      let sum = 0;
      for (let i = 0; i < data.length; i++) {
        sum += data[i] * data[i];
      }
      const rms = Math.sqrt(sum / data.length);
      const pct = Math.min(100, Math.round(rms * 420));
      vadFill.style.width = `${pct}%`;

      if (!sending && !paused && currentState !== "speaking") {
        const next: MayaState = rms >= 0.025 ? "listening" : backgroundActive ? "working" : "idle";
        if (currentState !== next) {
          currentState = next;
          render();
        }
      }
    }, 60);
  } catch (err) {
    stopVoiceCapture();
    currentState = "error";
    render("Live voice unavailable");
    appendMessage("error", `Voice error: ${String(err)}`);
  }
}

async function handleActivate() {
  if (backgroundActive) {
    stopVoiceCapture();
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
      backgroundActive = true;
      paused = false;
      currentState = "working";
      render();
    }
    const dialogues = [
      "Naan oru thadava sonna, nooru thadava sonna maadhiri!",
      "En vazhi, thani vazhi!",
      "I am waiting!",
      "Oru katha sollattuma sir?",
      "Vaazhkkai oru vattam da!",
      "Chumma adhirudhulla!",
      "Singam eppovum thaniya thaan varum!",
      "Enaku thaa Maya irukaala!",
    ];
    const line = dialogues[Math.floor(Math.random() * dialogues.length)];
    render(`Hi Mahes! "${line}"`);
    appendMessage("maya", `Hi Mahes! "${line}"`);

    // Also start Gemini Live voice immediately on one-click bot activation.
    if (!micActive) {
      await toggleVoiceCapture();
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
      stopVoiceCapture();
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
  stopVoiceCapture();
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
      const badge = reply.guardrail_note
        ? `${reply.detected_language} · 🛡 ${reply.guardrail_note}`
        : reply.detected_language;
      appendMessage("maya", reply.text || (reply.function_calls.length > 0 ? "Action requested below:" : "(No text returned)"), badge, reply.grounding_sources);
      for (const call of reply.function_calls) {
        appendApprovalCard(call);
      }
      setTimeout(() => {
        if (!paused) {
          currentState = backgroundActive ? "working" : "idle";
          render();
        }
      }, 1400);
    }
  } catch (err) {
    currentState = "error";
    render("Request blocked or failed");
    appendMessage("error", String(err));
  } finally {
    sending = false;
    render();
    chatInput.focus();
  }
}

async function handleQuickResearch() {
  const topic = chatInput.value.trim() || "LLM inference efficiency";
  if (sending) return;

  chatInput.value = "";
  appendMessage("user", `Deep research: ${topic}`);

  if (!isTauri) {
    appendMessage(
      "maya",
      "Run `npm run tauri dev` to run fast live arXiv + GitHub research.",
      "Preview",
    );
    return;
  }

  sending = true;
  currentState = "working";
  render("Researching arXiv + GitHub...");

  try {
    const reply = await invokeBackend<MayaResearchReply>("run_deep_research", {
      topic,
    });
    if (reply) {
      currentState = "celebrating";
      render();
      const sources: GroundingSource[] = reply.briefing.items.map((item) => ({
        title: `${item.evidence === "preprint" ? "arXiv" : "GH"}: ${item.title}`,
        uri: item.url,
      }));
      appendMessage(
        "maya",
        reply.summary,
        `${reply.detected_language} · Fast Research`,
        sources,
      );
      setTimeout(() => {
        if (!paused) {
          currentState = backgroundActive ? "working" : "idle";
          render();
        }
      }, 1500);
    }
  } catch (err) {
    currentState = "error";
    render("Research failed");
    appendMessage("error", String(err));
  } finally {
    sending = false;
    render();
  }
}

async function setupTauriWindow() {
  if (!isTauri) {
    applyGeminiStatus(null);
    return;
  }

  try {
    applySnapshot(await invokeBackend<RuntimeSnapshot>("get_runtime_snapshot"));
    const gemStatus = await invokeBackend<GeminiStatus>("get_gemini_status");
    applyGeminiStatus(gemStatus);
    if (gemStatus?.api_key_configured) {
      await handleActivate();
    } else {
      // Keep local privacy-safe monitoring + offline memory queue running even without Gemini key.
      applySnapshot(await invokeBackend<RuntimeSnapshot>("activate_maya_background"));
    }
  } catch (err) {
    console.error("Failed to load Maya status:", err);
  }

  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const { register } = await import("@tauri-apps/plugin-global-shortcut");
  const win = getCurrentWindow();

  hideBtn.addEventListener("click", async () => {
    await setCompactMode(true);
  });

  const toggleWindow = async () => {
    if (compactMode) {
      await setCompactMode(false);
      await win.show();
      await win.setFocus();
      chatInput.focus();
    } else if (await win.isVisible()) {
      await setCompactMode(true);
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
    await register("Ctrl+Alt+Space", toggleWindow);
  } catch (err) {
    console.warn("Could not register Ctrl+Alt+Space shortcut:", err);
  }

  try {
    await register("Ctrl+Shift+Escape", handleEmergencyStop);
  } catch (err) {
    console.warn("Could not register emergency stop shortcut:", err);
  }
}

let mascotPointerDown: { x: number; y: number } | null = null;
let mascotDragging = false;

mascot.addEventListener("pointerdown", (event) => {
  const e = event as PointerEvent;
  if (e.button !== 0) return;
  mascotPointerDown = { x: e.clientX, y: e.clientY };
  mascotDragging = false;
});

window.addEventListener("pointermove", (event) => {
  if (!mascotPointerDown || mascotDragging) return;
  const dx = event.clientX - mascotPointerDown.x;
  const dy = event.clientY - mascotPointerDown.y;
  if (Math.hypot(dx, dy) > 4) {
    mascotDragging = true;
    mascotPointerDown = null;
    if (isTauri) {
      void import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) => getCurrentWindow().startDragging())
        .catch((err) => console.error("Drag failed:", err));
    }
  }
});

window.addEventListener("pointerup", (event) => {
  const wasPending = mascotPointerDown !== null;
  const wasDragging = mascotDragging;
  mascotPointerDown = null;
  mascotDragging = false;
  // Short left-click toggles Maya ON <-> OFF immediately; dragging moves her smoothly.
  if (wasPending && !wasDragging && event.button === 0) {
    void handleActivate();
  }
});

mascot.addEventListener("dblclick", () => {
  void setCompactMode(!compactMode);
});
mascot.addEventListener("contextmenu", (event) => {
  event.preventDefault();
  void setCompactMode(!compactMode);
});

activateBtn.addEventListener("click", handleActivate);
pauseBtn.addEventListener("click", handlePauseToggle);
voiceBtn.addEventListener("click", () => {
  void toggleVoiceCapture();
});
languageBtn.addEventListener("click", handleLanguageCycle);
stopBtn.addEventListener("click", handleEmergencyStop);
chatForm.addEventListener("submit", handleChatSubmit);
researchBtn.addEventListener("click", () => {
  void handleQuickResearch();
});
searchToggle.addEventListener("click", () => {
  searchEnabled = !searchEnabled;
  render();
});
cuaToggle.addEventListener("click", async () => {
  const next = !cuaEnabled;
  cuaEnabled = next;
  render();
  try {
    await invokeBackend("toggle_cua_enabled", { enabled: next });
  } catch (err) {
    cuaEnabled = !next;
    render();
    console.error(err);
  }
});
clearChatBtn.addEventListener("click", async () => {
  chatLog.innerHTML = "";
  appendMessage("maya", "Cleared. Ready whenever you are, Mahes.");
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
