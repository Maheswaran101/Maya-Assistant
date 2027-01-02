import "./style.css";
import "wobnimo/element";
import { Pcm24kPlayer, downsampleToPcm16Base64 } from "./liveAudio";
import type { MayaState, RuntimeSnapshot } from "./state";

const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let currentState: MayaState = "idle";
let backgroundActive = false;
let paused = false;
let micActive = false;
let micStream: MediaStream | null = null;
let audioCtx: AudioContext | null = null;
let processorNode: ScriptProcessorNode | null = null;
let vadTimer: number | null = null;
let liveUnlisten: (() => void) | null = null;
let lastAudioSendErrorAt = 0;
let liveToastTimer: number | null = null;
const pcmPlayer = new Pcm24kPlayer();

// Pure voice-only floating mascot orb: no chat panel, no mini popup.
// Search, CUA, desktop monitoring, RNNoise + VAD, and Auto EN/தமிழ்/Tanglish are always ON.
const app = document.querySelector<HTMLDivElement>("#app")!;
app.innerHTML = `
  <main class="maya compact" id="maya-root">
    <section class="avatar-area">
      <wobnimo-mascot
        id="mascot"
        character="mochi"
        state="idle"
        title="Click: Voice ON/OFF · Drag: move · Stop: Ctrl+Shift+Esc"
      ></wobnimo-mascot>
      <div
        id="live-toast"
        role="status"
        aria-live="polite"
        hidden
        style="position:fixed;left:6px;right:6px;bottom:4px;padding:4px 7px;border-radius:8px;font-size:10px;line-height:1.25;text-align:center;color:#fecaca;background:rgba(127,29,29,0.92);border:1px solid rgba(248,113,113,0.6);box-shadow:0 4px 12px rgba(0,0,0,0.45);pointer-events:none;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;z-index:10;"
      ></div>
    </section>
  </main>
`;

const mascot = document.querySelector("#mascot")!;
const liveToast = document.querySelector<HTMLDivElement>("#live-toast")!;

function showLiveError(message: string) {
  console.error("[maya:live]", message);
  liveToast.textContent = message;
  liveToast.title = message;
  liveToast.hidden = false;
  if (liveToastTimer !== null) {
    window.clearTimeout(liveToastTimer);
  }
  liveToastTimer = window.setTimeout(() => {
    liveToast.hidden = true;
    liveToastTimer = null;
  }, 6000);
}

function clearLiveError() {
  if (liveToastTimer !== null) {
    window.clearTimeout(liveToastTimer);
    liveToastTimer = null;
  }
  liveToast.hidden = true;
  liveToast.textContent = "";
}

function render(tooltip?: string) {
  mascot.setAttribute("state", currentState);
  if (tooltip) {
    mascot.setAttribute("title", tooltip);
  }
}

async function invokeBackend<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T | null> {
  if (!isTauri) return null;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

function applySnapshot(snap: RuntimeSnapshot | null) {
  if (!snap) return;
  currentState = snap.state;
  backgroundActive = snap.background_active;
  paused = snap.paused;
  render();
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
    micStream.getTracks().forEach((t) => t.stop());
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
  if (isTauri) {
    void invokeBackend("stop_live_voice").catch(() => {});
  }
}

async function startVoiceCapture() {
  if (micActive) return;

  try {
    if (isTauri) {
      const { listen } = await import("@tauri-apps/api/event");
      liveUnlisten = await listen<{
        kind: string;
        data?: string;
        text?: string;
        time_left?: string | null;
      }>("maya://live-event", (evt) => {
        const payload = evt.payload;
        if (!payload) return;
        if (payload.kind === "setup_complete") {
          console.debug("[maya:live] setup_complete");
          clearLiveError();
          if (micActive && !paused) {
            currentState = "listening";
            render("Maya connected — listening");
          }
        } else if (payload.kind === "audio_base64" && payload.data) {
          currentState = "speaking";
          render();
          pcmPlayer.playBase64(payload.data);
        } else if (payload.kind === "input_transcript" && payload.text) {
          console.debug("[maya:live] user:", payload.text);
          render(`You: ${payload.text.slice(0, 100)}`);
        } else if (payload.kind === "output_transcript" && payload.text) {
          console.debug("[maya:live] maya:", payload.text);
          render(`Maya: ${payload.text.slice(0, 100)}`);
        } else if (payload.kind === "text_delta" && payload.text) {
          console.debug("[maya:live] text:", payload.text);
          render(`Maya: ${payload.text.slice(0, 100)}`);
        } else if (payload.kind === "interrupted") {
          pcmPlayer.flush();
          currentState = "listening";
          render();
        } else if (payload.kind === "tool_call") {
          currentState = "working";
          render();
        } else if (payload.kind === "turn_complete") {
          if (micActive && !paused) {
            currentState = "listening";
            render();
          }
        } else if (payload.kind === "go_away") {
          const detail = payload.time_left
            ? `Voice disconnected: ${payload.time_left}`
            : "Voice disconnected — click to reconnect";
          stopVoiceCapture();
          currentState = "error";
          render(detail);
          showLiveError(detail);
        }
      });

      await invokeBackend("start_live_voice");
    }

    // Hardware/browser AEC + AGC; disable duplicate noiseSuppression because Rust runs RNNoise.
    micStream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: false,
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
        void invokeBackend("send_live_audio", { pcm16Base64: b64 }).catch(
          (err) => {
            const now = Date.now();
            if (now - lastAudioSendErrorAt >= 5000) {
              lastAudioSendErrorAt = now;
              console.error("[maya:live] send_live_audio failed:", err);
            }
          },
        );
      };
      source.connect(processorNode);
      processorNode.connect(silentGain);
      silentGain.connect(audioCtx.destination);
    }

    clearLiveError();
    micActive = true;
    currentState = "listening";
    render("Maya is listening (Search + CUA + Auto EN/தமிழ்/Tanglish ON)");

    const samples = new Float32Array(analyser.fftSize);
    vadTimer = window.setInterval(() => {
      analyser.getFloatTimeDomainData(samples);
      let sum = 0;
      for (let i = 0; i < samples.length; i++) {
        sum += samples[i] * samples[i];
      }
      const rms = Math.sqrt(sum / samples.length);
      if (
        currentState !== "speaking" &&
        currentState !== "working" &&
        currentState !== "thinking" &&
        currentState !== "error" &&
        !paused
      ) {
        const next: MayaState = rms >= 0.025 ? "listening" : "idle";
        if (currentState !== next) {
          currentState = next;
          render();
        }
      }
    }, 80);
  } catch (err) {
    const msg = `Voice error: ${String(err)}`;
    stopVoiceCapture();
    currentState = "error";
    render(msg);
    showLiveError(msg);
  }
}

async function handleToggleMaya() {
  if (backgroundActive || micActive) {
    stopVoiceCapture();
    currentState = "idle";
    backgroundActive = false;
    paused = false;
    render("Click: Voice ON · Drag: move");
    try {
      applySnapshot(await invokeBackend<RuntimeSnapshot>("pause_maya"));
    } catch {
      // Ignore shutdown race
    }
    return;
  }

  currentState = "thinking";
  render("Maya starting...");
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
    await startVoiceCapture();
  } catch (err) {
    const msg = `Maya error: ${String(err)}`;
    currentState = "error";
    render(msg);
    showLiveError(msg);
  }
}

async function handleEmergencyStop() {
  stopVoiceCapture();
  currentState = "sleeping";
  backgroundActive = false;
  paused = true;
  render("Emergency stop active — click to restart");
  try {
    applySnapshot(
      await invokeBackend<RuntimeSnapshot>("trigger_emergency_stop"),
    );
  } catch {
    // Ignore
  }
}

// Drag mascot smoothly anywhere on screen; single-click toggles Maya voice ON/OFF.
let dragStartX = 0;
let dragStartY = 0;
let pointerDownOnMascot = false;
let didDrag = false;

mascot.addEventListener("pointerdown", (e) => {
  const evt = e as PointerEvent;
  if (evt.button !== 0) return;
  pointerDownOnMascot = true;
  didDrag = false;
  dragStartX = evt.screenX;
  dragStartY = evt.screenY;
});

window.addEventListener("pointermove", (e) => {
  if (!pointerDownOnMascot || didDrag) return;
  const dist = Math.hypot(e.screenX - dragStartX, e.screenY - dragStartY);
  if (dist > 4) {
    didDrag = true;
    pointerDownOnMascot = false;
    if (isTauri) {
      void (async () => {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        await getCurrentWindow().startDragging();
      })();
    }
  }
});

window.addEventListener("pointerup", () => {
  pointerDownOnMascot = false;
});

mascot.addEventListener("click", () => {
  if (!didDrag) {
    void handleToggleMaya();
  }
});

async function initDesktopIntegration() {
  if (!isTauri) return;
  try {
    await invokeBackend("set_compact_mode", { compact: true });
    await invokeBackend("toggle_cua_enabled", { enabled: true });
    const { register } = await import("@tauri-apps/plugin-global-shortcut");
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const win = getCurrentWindow();

    // Ctrl+Shift+Esc emergency stop immediately halts voice & CUA.
    await register("Ctrl+Shift+Escape", () => {
      void handleEmergencyStop();
    }).catch((err) => {
      console.error("[maya:shortcut] failed to register Ctrl+Shift+Escape:", err);
    });

    // Ctrl+Space shows/hides the floating orb.
    await register("Ctrl+Space", async () => {
      if (await win.isVisible()) {
        await win.hide();
      } else {
        await win.show();
        await win.setFocus();
      }
    }).catch((err) => {
      console.error("[maya:shortcut] failed to register Ctrl+Space:", err);
    });

    // Auto-start Maya voice + CUA + Search + desktop monitoring on launch.
    void handleToggleMaya();
  } catch (err) {
    console.error("Maya init error:", err);
  }
}

void initDesktopIntegration();
