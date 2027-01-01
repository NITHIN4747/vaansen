use std::collections::VecDeque;

use silero::{BUNDLED_MODEL, SampleRate, Session, StreamState};

use crate::error::AudioError;

pub const FRAME_SAMPLES_16K: usize = 512;

#[derive(Clone, Debug, PartialEq)]
pub enum VadEvent {
    Start { probability: f32, energy: f32 },
    Energy(f32),
    End { samples: Vec<f32> },
}

#[derive(Clone, Copy, Debug)]
pub struct VadConfig {
    pub start_threshold: f32,
    pub end_threshold: f32,
    pub min_silence_frames: usize,
    pub pre_speech_frames: usize,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            start_threshold: 0.55,
            end_threshold: 0.35,
            min_silence_frames: 24, // ~768 ms at 32 ms/frame so natural pauses don't split sentences
            pre_speech_frames: 7,   // ~224 ms lookback to prevent clipping initial consonants
        }
    }
}

pub struct SileroVad {
    session: Session,
    stream: StreamState,
    config: VadConfig,
    in_speech: bool,
    silence_frames: usize,
    pre_buffer: VecDeque<f32>,
    speech_buffer: Vec<f32>,
}

impl SileroVad {
    pub fn new_bundled(config: VadConfig) -> Result<Self, AudioError> {
        let session = Session::from_memory(BUNDLED_MODEL)?;
        let stream = StreamState::new(SampleRate::Rate16k);
        let pre_cap = config.pre_speech_frames.saturating_mul(FRAME_SAMPLES_16K);
        Ok(Self {
            session,
            stream,
            config,
            in_speech: false,
            silence_frames: 0,
            pre_buffer: VecDeque::with_capacity(pre_cap),
            speech_buffer: Vec::new(),
        })
    }

    pub fn reset(&mut self) {
        self.stream.reset();
        self.in_speech = false;
        self.silence_frames = 0;
        self.pre_buffer.clear();
        self.speech_buffer.clear();
    }

    pub fn process_frame(&mut self, frame: &[f32]) -> Result<Vec<VadEvent>, AudioError> {
        let prob = self.session.infer_chunk(&mut self.stream, frame)?;
        let energy = rms_energy(frame);
        let mut events = Vec::with_capacity(2);

        if !self.in_speech {
            if prob >= self.config.start_threshold {
                self.in_speech = true;
                self.silence_frames = 0;
                self.speech_buffer.clear();
                self.speech_buffer.extend(self.pre_buffer.drain(..));
                self.speech_buffer.extend_from_slice(frame);
                events.push(VadEvent::Start {
                    probability: prob,
                    energy,
                });
            } else {
                self.push_pre_buffer(frame);
            }
        } else {
            self.speech_buffer.extend_from_slice(frame);
            events.push(VadEvent::Energy(energy));

            if prob < self.config.end_threshold {
                self.silence_frames = self.silence_frames.saturating_add(1);
                if self.silence_frames >= self.config.min_silence_frames {
                    self.in_speech = false;
                    self.silence_frames = 0;
                    let completed = std::mem::take(&mut self.speech_buffer);
                    events.push(VadEvent::End { samples: completed });
                }
            } else {
                self.silence_frames = 0;
            }
        }

        Ok(events)
    }

    fn push_pre_buffer(&mut self, frame: &[f32]) {
        let max_samples = self
            .config
            .pre_speech_frames
            .saturating_mul(FRAME_SAMPLES_16K);
        if max_samples == 0 {
            return;
        }
        for &sample in frame {
            if self.pre_buffer.len() >= max_samples {
                let _ = self.pre_buffer.pop_front();
            }
            self.pre_buffer.push_back(sample);
        }
    }
}

#[must_use]
pub fn rms_energy(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / (samples.len() as f32)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silero_vad_loads_bundled_model_and_ignores_silence() {
        let mut vad = SileroVad::new_bundled(VadConfig::default()).expect("load bundled silero");
        let silence = [0.0_f32; FRAME_SAMPLES_16K];
        for _ in 0..5 {
            let events = vad.process_frame(&silence).expect("infer silence");
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, VadEvent::Start { .. } | VadEvent::End { .. }))
            );
        }
        assert_eq!(rms_energy(&silence), 0.0);
        assert!((rms_energy(&[0.5, -0.5]) - 0.5).abs() < 1e-6);
    }
}
