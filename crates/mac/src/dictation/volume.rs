// Behavior reference: Tinycast/Features/Dictation/Service/DictationAudioDucker.swift.
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use islandcast_core::dictation::{VOLUME_FILE, VolumeSnapshot};
use islandcast_core::display_sound::{AudioOutput, Fraction, OutputId, VolumeControl};

use crate::display_sound::CoreAudio;

/// Retries recovery even if Dictation is switched off. An unavailable device keeps its snapshot.
pub fn recover_volume(folder: &Path) {
    let _ = recover(&folder.join(VOLUME_FILE));
}

fn recover(path: &Path) -> io::Result<()> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let Some(saved) = serde_json::from_slice::<VolumeSnapshot>(&bytes)
        .ok()
        .filter(VolumeSnapshot::is_valid)
    else {
        return std::fs::remove_file(path);
    };
    let output = CoreAudio::output_for_uid(&saved.device_uid)
        .ok_or_else(|| io::Error::other("Dictation's output is unavailable"))?;
    let (control, current) =
        volume(output).ok_or_else(|| io::Error::other("Dictation's volume is unavailable"))?;
    if let Some(original) = saved
        .restore_volume(&saved.device_uid, current.get())
        .and_then(Fraction::new)
        && !CoreAudio.set_volume(output, control, original)
    {
        return Err(io::Error::other("Could not restore Dictation volume"));
    }
    std::fs::remove_file(path)
}

pub(super) struct Ducking(PathBuf);

impl Drop for Ducking {
    fn drop(&mut self) {
        let _ = recover(&self.0);
    }
}

pub(super) fn duck(folder: &Path) -> Option<Ducking> {
    let path = folder.join(VOLUME_FILE);
    recover(&path).ok()?;
    let output = CoreAudio.default_output()?;
    let device_uid = CoreAudio::output_uid(output)?;
    let (control, original) = volume(output)?;
    let ducked = Fraction::new(original.get() * 0.1)?;
    if original == ducked {
        return None;
    }
    let saved = VolumeSnapshot {
        device_uid,
        original: original.get(),
        ducked: ducked.get(),
    };
    let mut temp = tempfile::NamedTempFile::new_in(folder).ok()?;
    serde_json::to_writer(&mut temp, &saved).ok()?;
    temp.flush().ok()?;
    temp.as_file().sync_all().ok()?;
    temp.persist(&path).ok()?;
    // Settings or the output can change while the snapshot is written.
    if CoreAudio.default_output() != Some(output)
        || CoreAudio.volume(output, control) != Some(original)
    {
        let _ = std::fs::remove_file(path);
        return None;
    }
    CoreAudio.set_volume(output, control, ducked);
    Some(Ducking(path))
}

fn volume(output: OutputId) -> Option<(VolumeControl, Fraction)> {
    [VolumeControl::VirtualMain, VolumeControl::Main]
        .into_iter()
        .filter(|&control| CoreAudio.can_set_volume(output, control))
        .find_map(|control| Some((control, CoreAudio.volume(output, control)?)))
}
