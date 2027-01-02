use crate::{f32_to_pcm16_le, pcm16_le_to_f32, resample_linear, GEMINI_INPUT_SAMPLE_RATE};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use nnnoiseless::DenoiseState;

/// RNNoise native sample rate (48 kHz mono).
pub const RNNOISE_SAMPLE_RATE: u32 = 48_000;

/// RNNoise fixed frame size (480 samples = 10 ms at 48 kHz).
pub const RNNOISE_FRAME_SIZE: usize = DenoiseState::FRAME_SIZE;

/// Result of running a PCM16 chunk through the neural RNNoise denoiser.
#[derive(Debug, Clone, PartialEq)]
pub struct DenoiseResult {
    /// Denoised 16 kHz mono PCM16 bytes encoded as base64 (ready for Gemini Live).
    pub pcm16_base64: String,
    /// Peak neural speech probability (`0.0..=1.0`) reported by RNNoise for this chunk.
    pub vad_probability: f32,
    /// Number of 10 ms neural frames processed.
    pub processed_frames: usize,
}

/// Stateful pure-Rust RNNoise denoiser (`nnnoiseless`) safe to run on CPU with zero GPU.
pub struct RnnoisePipeline {
    state: Box<DenoiseState<'static>>,
    pending_48k: Vec<f32>,
    speech_hangover: u8,
    noise_count: u32,
    noise_mean: f32,
    noise_m2: f32,
}

impl Default for RnnoisePipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl RnnoisePipeline {
    pub fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            pending_48k: Vec::with_capacity(RNNOISE_FRAME_SIZE * 2),
            speech_hangover: 0,
            noise_count: 0,
            noise_mean: 0.0,
            noise_m2: 0.0,
        }
    }

    /// Clears buffered samples and calibration stats when pausing or starting a fresh voice session.
    pub fn reset(&mut self) {
        self.pending_48k.clear();
        self.speech_hangover = 0;
        self.noise_count = 0;
        self.noise_mean = 0.0;
        self.noise_m2 = 0.0;
        self.state = DenoiseState::new();
    }

    /// Computes an adaptive VAD threshold (`μ + k·σ`) from observed ambient non-speech frames,
    /// clamped to `[0.15, 0.65]`. Falls back to `0.22` before calibration stabilizes so quiet or
    /// distant speech is not silently dropped.
    pub fn adaptive_threshold(&self, k_sigma: f32) -> f32 {
        if self.noise_count < 10 {
            return 0.22;
        }
        let variance = (self.noise_m2 / (self.noise_count - 1) as f32).max(0.0);
        let sigma = variance.sqrt();
        (self.noise_mean + k_sigma * sigma).clamp(0.15, 0.65)
    }

    /// Updates the running ambient noise-floor estimate (Welford's online algorithm)
    /// and gates speech using the adaptive threshold (`μ + 2.0·σ`) with 12-frame hangover.
    pub fn should_forward_speech_adaptive(&mut self, vad_probability: f32) -> bool {
        let threshold = self.adaptive_threshold(2.0);
        let is_speech = vad_probability >= threshold;

        // Only update the noise floor on non-speech frames (capped to keep stats responsive).
        if !is_speech && self.noise_count < 500 {
            self.noise_count += 1;
            let n = self.noise_count as f32;
            let delta = vad_probability - self.noise_mean;
            self.noise_mean += delta / n;
            let delta2 = vad_probability - self.noise_mean;
            self.noise_m2 += delta * delta2;
        }

        self.should_forward_speech(vad_probability, threshold)
    }

    /// Returns `true` when this denoised chunk likely contains near-field user speech
    /// (with hangover frames so word endings are never clipped).
    pub fn should_forward_speech(&mut self, vad_probability: f32, threshold: f32) -> bool {
        if vad_probability >= threshold {
            self.speech_hangover = 12;
            true
        } else if self.speech_hangover > 0 {
            self.speech_hangover -= 1;
            true
        } else {
            false
        }
    }

    /// Denoises a base64-encoded 16 kHz mono PCM16 chunk using RNNoise neural filtering.
    pub fn denoise_pcm16_base64(&mut self, input_b64: &str) -> Option<DenoiseResult> {
        let raw_bytes = BASE64.decode(input_b64.trim()).ok()?;
        let samples_16k = pcm16_le_to_f32(&raw_bytes);
        if samples_16k.is_empty() {
            return None;
        }

        // Upsample 16 kHz -> 48 kHz and scale to RNNoise's expected [-32768, 32767] range.
        let upsampled = resample_linear(&samples_16k, GEMINI_INPUT_SAMPLE_RATE, RNNOISE_SAMPLE_RATE);
        self.pending_48k
            .extend(upsampled.into_iter().map(|s| s * i16::MAX as f32));

        let mut denoised_48k = Vec::with_capacity(self.pending_48k.len());
        let mut out_frame = [0.0f32; RNNOISE_FRAME_SIZE];
        let mut peak_vad = 0.0f32;
        let mut frames = 0usize;

        while self.pending_48k.len() >= RNNOISE_FRAME_SIZE {
            let mut in_frame = [0.0f32; RNNOISE_FRAME_SIZE];
            in_frame.copy_from_slice(&self.pending_48k[..RNNOISE_FRAME_SIZE]);
            self.pending_48k.drain(0..RNNOISE_FRAME_SIZE);

            let vad = self.state.process_frame(&mut out_frame, &in_frame);
            if vad > peak_vad {
                peak_vad = vad;
            }
            denoised_48k.extend(out_frame.iter().map(|s| (s / i16::MAX as f32).clamp(-1.0, 1.0)));
            frames += 1;
        }

        if frames == 0 {
            return None;
        }

        let denoised_16k =
            resample_linear(&denoised_48k, RNNOISE_SAMPLE_RATE, GEMINI_INPUT_SAMPLE_RATE);
        let out_bytes = f32_to_pcm16_le(&denoised_16k);

        Some(DenoiseResult {
            pcm16_base64: BASE64.encode(out_bytes),
            vad_probability: peak_vad,
            processed_frames: frames,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rnnoise_processes_16khz_pcm16_and_buffers_partial_frames() {
        let mut pipe = RnnoisePipeline::new();

        // Tiny chunk smaller than one 10 ms frame is buffered cleanly.
        let tiny_b64 = BASE64.encode(f32_to_pcm16_le(&[0.0; 16]));
        assert!(pipe.denoise_pcm16_base64(&tiny_b64).is_none());

        // 20 ms chunk at 16 kHz (320 samples) -> produces denoised frames & valid VAD probability.
        let silence_b64 = BASE64.encode(f32_to_pcm16_le(&vec![0.0; 320]));
        let result = pipe.denoise_pcm16_base64(&silence_b64).unwrap();
        assert!(result.processed_frames >= 2);
        assert!((0.0..=1.0).contains(&result.vad_probability));
        assert!(!result.pcm16_base64.is_empty());
    }

    #[test]
    fn rnnoise_reset_clears_buffer() {
        let mut pipe = RnnoisePipeline::new();
        let tiny_b64 = BASE64.encode(f32_to_pcm16_le(&[0.0; 80]));
        let _ = pipe.denoise_pcm16_base64(&tiny_b64);
        pipe.reset();
        assert!(pipe.pending_48k.is_empty());
        assert_eq!(pipe.speech_hangover, 0);
    }

    #[test]
    fn vad_gate_holds_hangover_then_suppresses_background() {
        let mut pipe = RnnoisePipeline::new();
        assert!(!pipe.should_forward_speech(0.1, 0.45));
        assert!(pipe.should_forward_speech(0.8, 0.45));
        for _ in 0..12 {
            assert!(pipe.should_forward_speech(0.1, 0.45));
        }
        assert!(!pipe.should_forward_speech(0.1, 0.45));
    }

    #[test]
    fn adaptive_threshold_calibrates_from_ambient_noise() {
        let mut pipe = RnnoisePipeline::new();
        assert!((pipe.adaptive_threshold(2.0) - 0.22).abs() < 1e-4);

        for i in 0..20 {
            let ambient = if i % 2 == 0 { 0.14 } else { 0.18 };
            assert!(!pipe.should_forward_speech_adaptive(ambient));
        }

        let thr = pipe.adaptive_threshold(2.0);
        assert!((0.15..=0.25).contains(&thr), "unexpected thr={thr}");
        assert!(pipe.should_forward_speech_adaptive(0.26));
        assert!(pipe.should_forward_speech_adaptive(0.85));
    }
}
