// Ported from Tinycast c2690533874e22df6bef89e8288b2e4e246bc258 (AGPL-3.0-or-later):
// Tinycast/Features/Dictation/Model/{DictationMode,DictationDestination,DictationAudioChunks,
// DictationTextFormatter,DictationVolumeSnapshot}.swift and
// Tinycast/Features/Dictation/Service/DictationCoordinator.swift.
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::chord::Chord;

pub const PREFERENCES_FILE: &str = "dictation.json";
pub const VOLUME_FILE: &str = "dictation-volume.json";
pub const LOCAL_FILES: [&str; 2] = [PREFERENCES_FILE, VOLUME_FILE];
pub const SAMPLE_RATE: usize = 16_000;
pub const MAX_SAMPLES: usize = SAMPLE_RATE * 60 * 5;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub enabled: bool,
    pub shortcut: Option<Chord>,
    pub mode: Mode,
    pub destination: Destination,
}

impl Preferences {
    pub fn from_json(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(self) -> String {
        serde_json::to_string(&self).expect("Dictation preferences are serializable")
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Toggle,
    Hold,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Destination {
    #[default]
    Paste,
    Copy,
    PasteAndCopy,
}

impl Destination {
    pub fn pastes(self) -> bool {
        self != Self::Copy
    }

    pub fn copies(self) -> bool {
        self != Self::Paste
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Recording,
    Transcribing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Press {
    Start,
    Finish,
    Cancel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Token(u64);

impl Token {
    /// Returns the opaque session number used by the native host.
    #[must_use]
    pub fn wire(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Default)]
pub struct Session {
    generation: u64,
    phase: Option<Phase>,
}

impl Session {
    /// No key-down latch: a release lost to a prompt, Secure Input or sleep must not block the next
    /// press. Carbon hot keys do not repeat, and Hold ignores presses while recording.
    pub fn press(&self, mode: Mode) -> Option<Press> {
        match self.phase {
            None => Some(Press::Start),
            Some(Phase::Recording) => (mode == Mode::Toggle).then_some(Press::Finish),
            Some(Phase::Transcribing) => Some(Press::Cancel),
        }
    }

    pub fn start(&mut self) -> Option<Token> {
        self.phase.is_none().then(|| {
            self.generation = self.generation.wrapping_add(1);
            self.phase = Some(Phase::Recording);
            Token(self.generation)
        })
    }

    pub fn phase(&self) -> Option<Phase> {
        self.phase
    }

    pub fn current(&self, token: Token) -> bool {
        self.phase.is_some() && self.generation == token.0
    }

    pub fn finish(&mut self) -> bool {
        if self.phase != Some(Phase::Recording) {
            return false;
        }
        self.phase = Some(Phase::Transcribing);
        true
    }

    pub fn release(&mut self, mode: Mode) -> bool {
        mode == Mode::Hold && self.finish()
    }

    pub fn cancel(&mut self) {
        self.phase = None;
    }

    pub fn complete(&mut self, token: Token) -> bool {
        if !self.current(token) || self.phase != Some(Phase::Transcribing) {
            return false;
        }
        self.cancel();
        true
    }
}

#[derive(Default)]
pub struct Audio(Vec<f32>);

impl Audio {
    /// Returns true once, when the recording first reaches the cap.
    pub fn push(&mut self, samples: &[f32]) -> bool {
        let available = MAX_SAMPLES - self.0.len();
        self.0
            .extend_from_slice(&samples[..samples.len().min(available)]);
        available > 0 && samples.len() >= available
    }

    pub fn into_samples(self) -> Vec<f32> {
        self.0
    }
}

pub fn chunk_ranges(samples: &[f32], maximum: usize) -> impl Iterator<Item = Range<usize>> + '_ {
    assert!(maximum > 0);
    const WINDOW: usize = 3_200;
    let mut start = 0;
    std::iter::from_fn(move || {
        if start == samples.len() {
            return None;
        }
        let limit = start.saturating_add(maximum).min(samples.len());
        let mut end = limit;
        if limit < samples.len() && limit - start >= WINDOW {
            let mut quietest = f32::INFINITY;
            for offset in (start.max(limit.saturating_sub(48_000))..=limit - WINDOW).step_by(160) {
                let energy: f32 = samples[offset..offset + WINDOW]
                    .iter()
                    .map(|sample| sample * sample)
                    .sum();
                if energy <= quietest {
                    quietest = energy;
                    end = offset + WINDOW / 2;
                }
            }
        }
        let range = start..end;
        start = end;
        Some(range)
    })
}

pub fn format_text(transcript: &str, caret: Option<(&str, &str)>) -> String {
    let mut text = transcript.trim().to_owned();
    let (Some((before, after)), Some(first)) = (caret, text.chars().next()) else {
        return text;
    };
    let previous = before.trim_end();
    let whitespace = &before[previous.len()..];
    if first.is_alphabetic() {
        let sentence = previous.ends_with(['.', '!', '?'])
            || previous.is_empty()
            || whitespace.contains(['\n', '\r']);
        let replacement = if sentence {
            first.to_uppercase().to_string()
        } else {
            first.to_lowercase().to_string()
        };
        text.replace_range(..first.len_utf8(), &replacement);
    }
    const CLOSING: &str = ".,!?;:)]}/\"'”";
    if before
        .chars()
        .next_back()
        .is_some_and(|ch| !ch.is_whitespace() && !"([{/\"'‘’“—-".contains(ch))
        && !CLOSING.contains(first)
    {
        text.insert(0, ' ');
    }
    if after
        .chars()
        .next()
        .is_some_and(|ch| !ch.is_whitespace() && !CLOSING.contains(ch))
    {
        text.push(' ');
    }
    text
}

#[derive(Debug, Deserialize, Serialize)]
pub struct VolumeSnapshot {
    pub device_uid: String,
    pub original: f32,
    /// What the output reported after the write: a quantized output settles away from the request.
    pub ducked: f32,
}

impl VolumeSnapshot {
    pub fn is_valid(&self) -> bool {
        !self.device_uid.is_empty()
            && (0.0..=1.0).contains(&self.original)
            && (0.0..=1.0).contains(&self.ducked)
    }

    pub fn restore_volume(&self, uid: &str, volume: f32) -> Option<f32> {
        (self.is_valid() && self.device_uid == uid && (volume - self.ducked).abs() < 0.01)
            .then_some(self.original)
    }
}

#[cfg(test)]
mod tests;
