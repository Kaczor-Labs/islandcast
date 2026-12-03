// Ported from Tinycast c2690533874e22df6bef89e8288b2e4e246bc258 (AGPL-3.0-or-later):
// Tinycast/Features/Dictation/Service/DictationAudioDucker.swift and
// Tinycast/Features/Dictation/Model/DictationVolumeSnapshot.swift.
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use islandcast_core::dictation::{VOLUME_FILE, VolumeSnapshot};
use islandcast_core::display_sound::{AudioOutput, Fraction, OutputId, VolumeControl};

use crate::display_sound::CoreAudio;

/// Retries recovery even if Dictation is switched off. An unavailable device keeps its snapshot.
pub fn recover_volume(folder: &Path) {
    let _ = recover(&mut CoreAudio, &folder.join(VOLUME_FILE));
}

/// The output's identity, which a snapshot keeps across launches.
trait Device: AudioOutput {
    fn uid(&self, output: OutputId) -> Option<String>;
    fn find(&self, uid: &str) -> Option<OutputId>;
}

impl Device for CoreAudio {
    fn uid(&self, output: OutputId) -> Option<String> {
        Self::output_uid(output)
    }

    fn find(&self, uid: &str) -> Option<OutputId> {
        Self::output_for_uid(uid)
    }
}

fn recover(audio: &mut impl Device, path: &Path) -> io::Result<()> {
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
    let output = audio
        .find(&saved.device_uid)
        .ok_or_else(|| io::Error::other("Dictation's output is unavailable"))?;
    let (control, current) = volume(audio, output)
        .ok_or_else(|| io::Error::other("Dictation's volume is unavailable"))?;
    if let Some(original) = saved
        .restore_volume(&saved.device_uid, current.get())
        .and_then(Fraction::new)
        && !audio.set_volume(output, control, original)
    {
        return Err(io::Error::other("Could not restore Dictation volume"));
    }
    std::fs::remove_file(path)
}

/// Restores the captured output volume when the recording ends.
#[derive(Debug)]
pub struct Ducking(PathBuf);

impl Drop for Ducking {
    fn drop(&mut self) {
        let _ = recover(&mut CoreAudio, &self.0);
    }
}

/// Persists a recovery snapshot and lowers the supported output volume.
pub fn duck(folder: &Path) -> Option<Ducking> {
    duck_on(&mut CoreAudio, folder)
}

fn duck_on(audio: &mut impl Device, folder: &Path) -> Option<Ducking> {
    let path = folder.join(VOLUME_FILE);
    recover(audio, &path).ok()?;
    let output = audio.default_output()?;
    let device_uid = audio.uid(output)?;
    let (control, original) = volume(audio, output)?;
    let ducked = Fraction::new(original.get() * 0.1)?;
    if original == ducked {
        return None;
    }
    let mut saved = VolumeSnapshot {
        device_uid,
        original: original.get(),
        ducked: ducked.get(),
    };
    save(folder, &path, &saved)?;
    // Settings or the output can change while the snapshot is written.
    if audio.default_output() != Some(output) || audio.volume(output, control) != Some(original) {
        let _ = std::fs::remove_file(path);
        return None;
    }
    if !audio.set_volume(output, control, ducked) {
        // As the source's restoreImmediately: undo a partial write, then drop the snapshot.
        let _ = recover(audio, &path);
        return None;
    }
    // Recovery matches the level the hardware settled on, as the source's `lastSet` does.
    if let Some(settled) = audio
        .volume(output, control)
        .filter(|&settled| settled != ducked)
    {
        saved.ducked = settled.get();
        if save(folder, &path, &saved).is_none() {
            // A refused restore keeps the first snapshot, so the next launch retries it.
            if audio.set_volume(output, control, original) {
                let _ = std::fs::remove_file(path);
            }
            return None;
        }
    }
    Some(Ducking(path))
}

fn save(folder: &Path, path: &Path, saved: &VolumeSnapshot) -> Option<()> {
    let mut temp = tempfile::NamedTempFile::new_in(folder).ok()?;
    serde_json::to_writer(&mut temp, saved).ok()?;
    temp.flush().ok()?;
    temp.as_file().sync_all().ok()?;
    temp.persist(path).ok()?;
    Some(())
}

fn volume(audio: &impl AudioOutput, output: OutputId) -> Option<(VolumeControl, Fraction)> {
    [VolumeControl::VirtualMain, VolumeControl::Main]
        .into_iter()
        .filter(|&control| audio.can_set_volume(output, control))
        .find_map(|control| Some((control, audio.volume(output, control)?)))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use islandcast_core::display_sound::Switch;

    use super::*;

    const OUTPUT: OutputId = OutputId(7);

    /// A main volume that settles on `steps` levels, as Bluetooth headsets and USB DACs do.
    struct Fake {
        volume: f32,
        steps: f32,
        accepts: bool,
    }

    impl AudioOutput for Fake {
        fn default_output(&self) -> Option<OutputId> {
            Some(OUTPUT)
        }
        fn output_uid(&self, output: OutputId) -> Option<String> {
            self.uid(output)
        }
        fn stereo_channels(&self, _: OutputId) -> Vec<u32> {
            Vec::new()
        }
        fn has_volume(&self, _: OutputId, control: VolumeControl) -> bool {
            control == VolumeControl::Main
        }
        fn can_set_volume(&self, _: OutputId, control: VolumeControl) -> bool {
            control == VolumeControl::Main
        }
        fn volume(&self, _: OutputId, _: VolumeControl) -> Option<Fraction> {
            Fraction::new(self.volume)
        }
        fn set_volume(&mut self, _: OutputId, _: VolumeControl, volume: Fraction) -> bool {
            if self.accepts {
                self.volume = (volume.get() * self.steps).round() / self.steps;
            }
            self.accepts
        }
        fn muted(&self, _: OutputId) -> Option<bool> {
            None
        }
        fn set_muted(&mut self, _: OutputId, _: Switch) -> bool {
            false
        }
        fn wait_for_readback(&self, _: Duration) {}
    }

    impl Device for Fake {
        fn uid(&self, _: OutputId) -> Option<String> {
            Some("headset".into())
        }
        fn find(&self, uid: &str) -> Option<OutputId> {
            (uid == "headset").then_some(OUTPUT)
        }
    }

    #[test]
    fn a_quantized_output_gets_its_original_volume_back() {
        let folder = tempfile::tempdir().unwrap();
        let mut audio = Fake {
            volume: 0.5,
            steps: 16.0,
            accepts: true,
        };
        let ducking = duck_on(&mut audio, folder.path()).expect("the output is ducked");
        assert_eq!(audio.volume, 0.0625, "16 steps settle 0.05 on one step");
        recover(&mut audio, &ducking.0).unwrap();
        std::mem::forget(ducking);
        assert_eq!(audio.volume, 0.5);
        assert!(!folder.path().join(VOLUME_FILE).exists());
    }

    #[test]
    fn a_refused_volume_write_leaves_no_snapshot() {
        let folder = tempfile::tempdir().unwrap();
        let mut audio = Fake {
            volume: 0.5,
            steps: 100.0,
            accepts: false,
        };
        assert!(duck_on(&mut audio, folder.path()).is_none());
        assert_eq!(audio.volume, 0.5);
        assert!(!folder.path().join(VOLUME_FILE).exists());
    }
}
