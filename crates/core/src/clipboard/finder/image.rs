// Ported from Vorssaint Utils faada18d (GPL-3.0-or-later).
// Sources/Vorssaint/Services/Finder/{FinderPasteImageSupport,FinderCutPaste}.swift.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::super::{Flavor, Format, Frame};

/// Maximum input or output size for a Finder image paste.
pub const MAX_FINDER_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// Why Finder image paste could not create a file.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum ImageSaveError {
    #[error("open a folder to paste the image")]
    NoFolder,
    #[error("allow automation access for Finder")]
    Automation,
    #[error("Finder did not answer")]
    FinderSilent,
    #[error("the copied image could not be read")]
    Unreadable,
    #[error("the copied image is too large")]
    TooLarge,
    #[error("the image could not be saved here")]
    Save,
    #[error("the image paste was cancelled")]
    Cancelled,
}

/// The native paste event and original clipboard version accepted for a save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageSaveToken {
    generation: u64,
    pub pid: i32,
    pub version: i64,
    pub index: usize,
    pub flavor: Flavor,
}

/// Serializes Finder image paste and swallows repeats of an intercepted key.
#[derive(Debug, Default)]
pub struct ImageSaves {
    generation: u64,
    in_flight: bool,
    hold: Option<u16>,
}

/// Decision for one Finder Paste key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageKeyRoute {
    Pass,
    Swallow,
    Save(ImageSaveToken),
}

impl ImageSaves {
    /// Checks the key first and asks for clipboard types only for a fresh Finder paste.
    pub fn down(
        &mut self,
        key: super::FinderKeyEvent,
        pid: Option<i32>,
        frame: impl FnOnce() -> Option<Frame>,
    ) -> ImageKeyRoute {
        if key.generated {
            return ImageKeyRoute::Pass;
        }
        if key.repeat {
            return if self.hold == Some(key.code) {
                ImageKeyRoute::Swallow
            } else {
                ImageKeyRoute::Pass
            };
        }
        if key.key != super::FinderKey::CommandV {
            return ImageKeyRoute::Pass;
        }
        self.hold = None;
        let Some(pid) = pid.filter(|_| !self.in_flight) else {
            return ImageKeyRoute::Pass;
        };
        let Some(frame) = frame() else {
            return ImageKeyRoute::Pass;
        };
        if let Some((index, flavor)) = image_flavor(&frame) {
            self.generation = self.generation.wrapping_add(1);
            self.in_flight = true;
            self.hold = Some(key.code);
            ImageKeyRoute::Save(ImageSaveToken {
                generation: self.generation,
                pid,
                version: frame.version,
                index,
                flavor: flavor.clone(),
            })
        } else {
            ImageKeyRoute::Pass
        }
    }

    /// Swallows a key-up when the corresponding paste was intercepted.
    pub fn up(&mut self, code: u16) -> ImageKeyRoute {
        if self.hold == Some(code) {
            self.hold = None;
            ImageKeyRoute::Swallow
        } else {
            ImageKeyRoute::Pass
        }
    }

    /// Rejects stale work before later Finder and filesystem operations.
    pub fn accepts(&self, token: &ImageSaveToken) -> bool {
        self.in_flight && self.generation == token.generation
    }

    /// Lets the next fresh paste run after the current save or replay.
    pub fn finish(&mut self, token: &ImageSaveToken) {
        if self.accepts(token) {
            self.in_flight = false;
        }
    }

    /// Cancels work when the switch turns off.
    pub fn cancel(&mut self) {
        self.in_flight = false;
    }
}

fn image_flavor(frame: &Frame) -> Option<(usize, &Flavor)> {
    if frame.has(Format::FileUrl) {
        return None;
    }
    frame.flavors(Format::Png).next().or_else(|| {
        frame.items.iter().enumerate().find_map(|(index, item)| {
            item.flavors
                .iter()
                .find(|flavor| matches!(flavor.format, Format::Png | Format::Tiff | Format::Image))
                .map(|flavor| (index, flavor))
        })
    })
}

/// Saves a validated PNG with a keypress-local YYYYMMDD_HHMMSS timestamp, trying names 1 through 10.
pub fn save_png(
    folder: &Path,
    time: &str,
    png: &[u8],
    current: impl Fn() -> bool,
) -> Result<PathBuf, ImageSaveError> {
    if !folder.is_absolute()
        || !folder.is_dir()
        || folder
            .components()
            .any(|part| matches!(part.as_os_str().to_str(), Some(".Trash" | ".Trashes")))
    {
        return Err(ImageSaveError::NoFolder);
    }
    if png.len() > MAX_FINDER_IMAGE_BYTES {
        return Err(ImageSaveError::TooLarge);
    }
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(ImageSaveError::Unreadable);
    }
    let Some((date, clock)) = time.split_once('_') else {
        return Err(ImageSaveError::Save);
    };
    if date.len() != 8
        || clock.len() != 6
        || !date
            .bytes()
            .chain(clock.bytes())
            .all(|value| value.is_ascii_digit())
    {
        return Err(ImageSaveError::Save);
    }
    for attempt in 1..=10 {
        if !current() {
            return Err(ImageSaveError::Cancelled);
        }
        let name = if attempt == 1 {
            format!("Pasted_Image_{time}.png")
        } else {
            format!("Pasted_Image_{time} {attempt}.png")
        };
        let path = folder.join(name);
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(ImageSaveError::Save),
        };
        if file.write_all(png).is_err() {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(ImageSaveError::Save);
        }
        return Ok(path);
    }
    Err(ImageSaveError::Save)
}
