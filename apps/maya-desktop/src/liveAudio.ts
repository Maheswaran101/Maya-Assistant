/**
 * Lightweight browser Web Audio helpers for Gemini Live voice streaming:
 * - Downsamples Float32 mic frames to 16 kHz mono PCM16 base64.
 * - Queues and plays 24 kHz mono PCM16 base64 chunks with instant barge-in flush.
 */

export function downsampleToPcm16Base64(
  input: Float32Array,
  inputRate: number,
  targetRate = 16000,
): string {
  const ratio = inputRate / targetRate;
  const outLen = Math.max(1, Math.floor(input.length / ratio));
  const pcm = new Int16Array(outLen);
  const lastIdx = input.length - 1;
  for (let i = 0; i < outLen; i++) {
    const pos = i * ratio;
    const idx0 = Math.min(lastIdx, Math.floor(pos));
    const idx1 = Math.min(lastIdx, idx0 + 1);
    const frac = pos - idx0;
    const interpolated = input[idx0] * (1 - frac) + input[idx1] * frac;
    const sample = Math.max(-1, Math.min(1, interpolated));
    pcm[i] = Math.round(sample * 0x7fff);
  }

  const bytes = new Uint8Array(pcm.buffer);
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary);
}

export class Pcm24kPlayer {
  private ctx: AudioContext | null = null;
  private nextTime = 0;
  private activeSources: Set<AudioBufferSourceNode> = new Set();

  private ensureContext(): AudioContext {
    if (!this.ctx) {
      this.ctx = new AudioContext({ sampleRate: 24000 });
    }
    if (this.ctx.state === "suspended") {
      void this.ctx.resume();
    }
    return this.ctx;
  }

  playBase64(base64Pcm: string): void {
    const binary = atob(base64Pcm);
    const sampleCount = Math.floor(binary.length / 2);
    if (sampleCount === 0) return;

    const bytes = new Uint8Array(sampleCount * 2);
    for (let i = 0; i < bytes.length; i++) {
      bytes[i] = binary.charCodeAt(i);
    }
    const view = new DataView(bytes.buffer);
    const floats = new Float32Array(sampleCount);
    for (let i = 0; i < sampleCount; i++) {
      floats[i] = view.getInt16(i * 2, true) / 32768;
    }

    const ctx = this.ensureContext();
    const buffer = ctx.createBuffer(1, sampleCount, 24000);
    buffer.copyToChannel(floats, 0);

    const src = ctx.createBufferSource();
    src.buffer = buffer;
    src.connect(ctx.destination);

    const startAt = Math.max(ctx.currentTime, this.nextTime);
    src.start(startAt);
    this.nextTime = startAt + buffer.duration;
    this.activeSources.add(src);
    src.onended = () => {
      this.activeSources.delete(src);
    };
  }

  /** Immediately cuts playback and clears queued audio (barge-in / pause / stop). */
  flush(): void {
    for (const src of this.activeSources) {
      try {
        src.stop();
      } catch {
        // Already ended
      }
    }
    this.activeSources.clear();
    if (this.ctx) {
      this.nextTime = this.ctx.currentTime;
    }
  }

  close(): void {
    this.flush();
    if (this.ctx) {
      void this.ctx.close();
      this.ctx = null;
    }
    this.nextTime = 0;
  }
}
