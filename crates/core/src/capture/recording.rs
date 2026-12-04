// Ported from the Swift capture reference, ScreenRecording/Model/{RecordingTarget,
// RecordingOptions,RecordingEncoding,RecordingTrim}.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later.

use std::path::{Path, PathBuf};

use crate::Rect;

use super::image::{between, bottom, contains, right, valid_point};
use super::{Point, Window};

/// User choices for a recording, read when capture starts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordingSettings {
    pub enabled: bool,
    pub system_audio: bool,
    pub microphone: bool,
    pub codec: Codec,
    pub container: Container,
    pub folder: Option<PathBuf>,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            system_audio: true,
            microphone: false,
            codec: Codec::H264,
            container: Container::Mov,
            folder: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Codec {
    H264,
    Hevc,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Container {
    Mov,
    Mp4,
}

impl Container {
    /// File extension of the chosen container.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mov => "mov",
            Self::Mp4 => "mp4",
        }
    }
}

/// Date format used in both the pending filename and the final export.
pub const RECORDING_NAME_FORMAT: &str = "Screen Recording %Y-%m-%d at %H.%M.%S";

/// Use the start time kept in a pending filename, falling back for older recordings.
pub fn recording_export_stem(source: &Path, fallback: impl FnOnce() -> String) -> String {
    source
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("pending-"))
        .and_then(|name| name.split_once('@'))
        .map(|(_, stem)| stem)
        .filter(|stem| chrono::NaiveDateTime::parse_from_str(stem, RECORDING_NAME_FORMAT).is_ok())
        .map_or_else(fallback, str::to_owned)
}

/// Owner PID embedded in a pending movie name, including legacy names without a timestamp.
pub fn pending_recording_owner(path: &Path) -> Option<i32> {
    if !matches!(path.extension()?.to_str()?, "mov" | "mp4") {
        return None;
    }
    let stem = path.file_stem()?.to_str()?.strip_prefix("pending-")?;
    let (pid, id) = stem.split_once('-')?;
    let pid: i32 = pid.parse().ok()?;
    let id = id.split_once('@').map_or(id, |(id, _)| id);
    (pid > 0 && uuid::Uuid::parse_str(id).is_ok()).then_some(pid)
}

/// A Quartz capture target, with an area in global points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecordingTarget {
    Area(u32, Rect),
    Window(u32),
    Screen(u32),
}

/// The display and window geometry available to the live recording selector.
#[derive(Debug)]
pub struct RecordingTargets {
    pub displays: Vec<(u32, Rect)>,
    pub windows: Vec<Window>,
}

impl RecordingTargets {
    pub fn screen_at(&self, pointer: Point) -> Option<RecordingTarget> {
        self.displays
            .iter()
            .find(|(_, bounds)| contains(*bounds, pointer))
            .or_else(|| self.displays.first())
            .map(|(id, _)| RecordingTarget::Screen(*id))
    }

    pub fn window_at(&self, pointer: Point) -> Option<Window> {
        self.windows
            .iter()
            .copied()
            .find(|window| window.eligible() && contains(window.frame, pointer))
    }

    pub fn area(&self, id: u32, start: Point, end: Point) -> Option<RecordingTarget> {
        if !valid_point(start)
            || !valid_point(end)
            || ((start.x - end.x).abs() < 4. && (start.y - end.y).abs() < 4.)
        {
            return None;
        }
        let (_, bounds) = self.displays.iter().find(|(display, _)| *display == id)?;
        let area = between(start, end);
        let x = area.x.max(bounds.x);
        let y = area.y.max(bounds.y);
        let area = Rect {
            x,
            y,
            width: right(area).min(right(*bounds)) - x,
            height: bottom(area).min(bottom(*bounds)) - y,
        };
        (area.width >= 1. && area.height >= 1.).then_some(RecordingTarget::Area(id, area))
    }
}

/// Native even pixel sizes accepted by H.264 and HEVC.
pub fn recording_size(width: f64, height: f64, scale: f64) -> Option<(usize, usize)> {
    if scale <= 0. {
        return None;
    }
    fn side(value: f64) -> Option<usize> {
        if !value.is_finite() || value <= 0. {
            return None;
        }
        let pixels = (value.floor().clamp(32., 16_386.) as usize) & !1;
        (pixels <= 16_384).then_some(pixels)
    }
    Some((side(width * scale)?, side(height * scale)?))
}

/// The kept interval within a clip, with handles at least 0.2 seconds apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trim {
    duration: f64,
    start: f64,
    end: f64,
}

impl Trim {
    pub fn new(duration: f64) -> Self {
        let duration = if duration.is_finite() {
            duration.max(0.)
        } else {
            0.
        };
        Self {
            duration,
            start: 0.,
            end: duration,
        }
    }

    pub fn duration(self) -> f64 {
        self.duration
    }

    pub fn start(self) -> f64 {
        self.start
    }

    pub fn end(self) -> f64 {
        self.end
    }

    pub fn is_whole(self) -> bool {
        self.start == 0. && self.end == self.duration
    }

    pub fn set_start(&mut self, time: f64) {
        if time.is_finite() {
            self.start = time.clamp(0., (self.end - self.duration.min(0.2)).max(0.));
        }
    }

    pub fn set_end(&mut self, time: f64) {
        if time.is_finite() {
            self.end = time.clamp(
                (self.start + self.duration.min(0.2)).min(self.duration),
                self.duration,
            );
        }
    }

    /// The midpoint of every thumbnail slot.
    pub fn frames(self, count: usize) -> impl Iterator<Item = f64> {
        (0..count).map(move |index| (index as f64 + 0.5) * self.duration / count as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_uses_the_pending_recording_start_time_and_accepts_old_names() {
        let expected = "Screen Recording 2026-01-02 at 03.04.05";
        let fallback = || "Screen Recording 2026-01-02 at 04.00.00".to_owned();
        let new = PathBuf::from(format!(
            "pending-100-7ff58317-8ff7-44e4-ae4d-5fc78056ba59@{expected}.mov"
        ));
        assert_eq!(recording_export_stem(&new, fallback), expected);
        let old = Path::new("pending-100-7ff58317-8ff7-44e4-ae4d-5fc78056ba59.mov");
        assert_eq!(recording_export_stem(old, fallback), fallback());
    }

    #[test]
    fn trims_keep_their_minimum_distance_or_the_whole_short_clip() {
        let mut trim = Trim::new(1.);
        assert_eq!(
            trim.frames(4).collect::<Vec<_>>(),
            [0.125, 0.375, 0.625, 0.875]
        );
        trim.set_start(2.);
        assert_eq!(trim.start(), 0.8);
        trim.set_end(0.);
        assert_eq!(trim.end(), 1.);
        trim.set_start(f64::NAN);
        assert_eq!(trim.start(), 0.8);
        let mut short = Trim::new(0.1);
        short.set_end(0.);
        short.set_start(0.1);
        assert!(short.is_whole());
    }

    #[test]
    fn encoded_dimensions_use_even_pixels_and_reject_oversized_displays() {
        assert_eq!(recording_size(1023., 811., 2.), Some((2046, 1622)));
        assert_eq!(recording_size(513., 1., 1.), Some((512, 32)));
        assert_eq!(recording_size(8193., 240., 2.), None);
        assert_eq!(recording_size(f64::NAN, 1., 1.), None);
    }
}
