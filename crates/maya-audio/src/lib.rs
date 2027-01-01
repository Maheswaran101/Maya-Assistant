pub mod rnnoise;

pub use rnnoise::{DenoiseResult, RnnoisePipeline, RNNOISE_FRAME_SIZE, RNNOISE_SAMPLE_RATE};

use serde::{Deserialize, Serialize};

/// Sample rate expected by Gemini Live audio input (16 kHz mono PCM16).
pub const GEMINI_INPUT_SAMPLE_RATE: u32 = 16_000;

/// Sample rate produced by Gemini Live audio output (24 kHz mono PCM16).
pub const GEMINI_OUTPUT_SAMPLE_RATE: u32 = 24_000;

/// Speech boundary event emitted by [`VadDetector`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechEvent {
    Silence,
    Started,
    Active,
    Ended,
}

/// Computes root-mean-square energy for normalized `[-1.0, 1.0]` PCM samples.
pub fn rms_energy(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

/// Lightweight CPU-friendly adaptive noise gate / soft noise suppressor.
#[derive(Debug, Clone)]
pub struct NoiseSuppressor {
    noise_floor: f32,
    suppression_gain: f32,
    adaptation_rate: f32,
}

impl NoiseSuppressor {
    pub fn new(initial_noise_floor: f32, suppression_gain: f32) -> Self {
        Self {
            noise_floor: initial_noise_floor.clamp(0.001, 0.2),
            suppression_gain: suppression_gain.clamp(0.0, 0.5),
            adaptation_rate: 0.05,
        }
    }

    pub fn noise_floor(&self) -> f32 {
        self.noise_floor
    }

    /// Attenuates low-energy background noise frames while leaving speech intact.
    pub fn process_frame(&mut self, samples: &mut [f32]) {
        let energy = rms_energy(samples);
        let gate_threshold = self.noise_floor * 1.8;

        if energy < gate_threshold {
            self.noise_floor =
                (1.0 - self.adaptation_rate) * self.noise_floor + self.adaptation_rate * energy;
            for sample in samples.iter_mut() {
                *sample *= self.suppression_gain;
            }
        }
    }
}

impl Default for NoiseSuppressor {
    fn default() -> Self {
        Self::new(0.012, 0.15)
    }
}

/// Energy-based Voice Activity Detector with hangover frames to avoid clipping words.
#[derive(Debug, Clone)]
pub struct VadDetector {
    threshold: f32,
    hangover_frames: u32,
    remaining_hangover: u32,
    in_speech: bool,
}

impl VadDetector {
    pub fn new(threshold: f32, hangover_frames: u32) -> Self {
        Self {
            threshold: threshold.max(0.001),
            hangover_frames,
            remaining_hangover: 0,
            in_speech: false,
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.in_speech
    }

    pub fn process_frame(&mut self, samples: &[f32]) -> SpeechEvent {
        let active = rms_energy(samples) >= self.threshold;

        if active {
            self.remaining_hangover = self.hangover_frames;
            if !self.in_speech {
                self.in_speech = true;
                SpeechEvent::Started
            } else {
                SpeechEvent::Active
            }
        } else if self.in_speech {
            if self.remaining_hangover > 0 {
                self.remaining_hangover -= 1;
                SpeechEvent::Active
            } else {
                self.in_speech = false;
                SpeechEvent::Ended
            }
        } else {
            SpeechEvent::Silence
        }
    }
}

impl Default for VadDetector {
    fn default() -> Self {
        Self::new(0.025, 6)
    }
}

/// Converts normalized `[-1.0, 1.0]` floats into little-endian PCM16 bytes.
pub fn f32_to_pcm16_le(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let value = (clamped * i16::MAX as f32).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Converts little-endian PCM16 bytes back into normalized `[-1.0, 1.0]` floats.
pub fn pcm16_le_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| {
            let value = i16::from_le_bytes([chunk[0], chunk[1]]);
            value as f32 / i16::MAX as f32
        })
        .collect()
}

/// Linear resampler for converting microphone sample rates to Gemini Live 16 kHz.
pub fn resample_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 || dst_rate == 0 || src_rate == dst_rate {
        return input.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = input.get(idx).copied().unwrap_or(0.0);
        let b = input.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vad_tracks_start_active_hangover_and_end() {
        let mut vad = VadDetector::new(0.05, 1);
        let quiet = vec![0.0; 160];
        let loud = vec![0.2; 160];

        assert_eq!(vad.process_frame(&quiet), SpeechEvent::Silence);
        assert_eq!(vad.process_frame(&loud), SpeechEvent::Started);
        assert_eq!(vad.process_frame(&loud), SpeechEvent::Active);
        assert_eq!(vad.process_frame(&quiet), SpeechEvent::Active);
        assert_eq!(vad.process_frame(&quiet), SpeechEvent::Ended);
        assert_eq!(vad.process_frame(&quiet), SpeechEvent::Silence);
    }

    #[test]
    fn noise_suppressor_attenuates_background_noise_only() {
        let mut ns = NoiseSuppressor::new(0.02, 0.1);
        let mut noise = vec![0.01; 128];
        ns.process_frame(&mut noise);
        assert!(rms_energy(&noise) < 0.005);

        let mut speech = vec![0.4; 128];
        ns.process_frame(&mut speech);
        assert!((rms_energy(&speech) - 0.4).abs() < 0.01);
    }

    #[test]
    fn pcm16_roundtrip_and_resampling_work() {
        let src = vec![0.0, 0.5, -0.5, 1.0, -1.0];
        let bytes = f32_to_pcm16_le(&src);
        let back = pcm16_le_to_f32(&bytes);
        assert_eq!(back.len(), src.len());
        for (a, b) in src.iter().zip(back.iter()) {
            assert!((a - b).abs() < 0.001);
        }

        let resampled = resample_linear(&vec![0.5; 480], 48_000, GEMINI_INPUT_SAMPLE_RATE);
        assert_eq!(resampled.len(), 160);
    }
}
