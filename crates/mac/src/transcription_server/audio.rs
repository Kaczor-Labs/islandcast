// Ported from the Tinycast fork, Tinycast/Features/DictationSharing/Service/DictationServer.swift
// and Model/DictationServerUpload.swift, commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b,
// AGPL-3.0-or-later.

use std::ffi::c_void;
use std::io::Write;
use std::path::Path;
use std::ptr::NonNull;

use islandcast_core::downloads_extras::{Cancellation, media::Error};
use islandcast_core::transcription_server::{Response, Upload, check_duration};
use objc2::rc::Retained;
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, kAudioFormatFlagsNativeFloatPacked,
    kAudioFormatLinearPCM,
};
use objc2_foundation::NSURL;

use crate::downloads_extras::{downloads::Speech, parakeet::ManagedParakeet};

const PREFIX: &str = "islandcast-transcription-upload-";
const COORDINATED_PREFIX: &str = "islandcast-speech-upload-";
const SAMPLE_RATE: usize = 16_000;
const MAX_SAMPLES: usize = SAMPLE_RATE * 60 * 60;
const GROUP: usize = SAMPLE_RATE * 60 * 5;

const FILE_FORMAT: u32 = u32::from_be_bytes(*b"ffmt");
const FILE_LENGTH: u32 = u32::from_be_bytes(*b"#frm");
const CLIENT_FORMAT: u32 = u32::from_be_bytes(*b"cfmt");

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn ExtAudioFileOpenURL(url: *const NSURL, file: *mut *mut c_void) -> i32;
    fn ExtAudioFileDispose(file: *mut c_void) -> i32;
    fn ExtAudioFileGetProperty(
        file: *mut c_void,
        property: u32,
        size: *mut u32,
        value: *mut c_void,
    ) -> i32;
    fn ExtAudioFileSetProperty(
        file: *mut c_void,
        property: u32,
        size: u32,
        value: *const c_void,
    ) -> i32;
    fn ExtAudioFileRead(file: *mut c_void, frames: *mut u32, buffers: *mut AudioBufferList) -> i32;
}

#[derive(Debug)]
struct Decoder(NonNull<c_void>);

impl Decoder {
    fn open(path: &Path) -> Result<Self, Response> {
        let url = NSURL::from_file_path(path).ok_or_else(unreadable)?;
        let mut file = std::ptr::null_mut();
        // SAFETY: the live file URL bridges to CFURLRef and file is a valid out pointer.
        let result = unsafe { ExtAudioFileOpenURL(Retained::as_ptr(&url), &mut file) };
        if result != 0 {
            return Err(unreadable());
        }
        let decoder = Self(NonNull::new(file).ok_or_else(unreadable)?);
        let mut format = AudioStreamBasicDescription {
            mSampleRate: 0.0,
            mFormatID: 0,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: 0,
            mBytesPerFrame: 0,
            mChannelsPerFrame: 0,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        let mut frames = 0i64;
        // SAFETY: both properties are queried with their native writable value types.
        unsafe {
            decoder.get(FILE_FORMAT, &mut format)?;
            decoder.get(FILE_LENGTH, &mut frames)?;
        }
        check_duration(frames, format.mSampleRate)?;
        let float_mono = AudioStreamBasicDescription {
            mSampleRate: SAMPLE_RATE as f64,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagsNativeFloatPacked,
            mBytesPerPacket: 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        // SAFETY: the client-format property reads one ASBD from a valid pointer.
        let result = unsafe {
            ExtAudioFileSetProperty(
                decoder.0.as_ptr(),
                CLIENT_FORMAT,
                size_of_val(&float_mono) as u32,
                std::ptr::from_ref(&float_mono).cast(),
            )
        };
        if result == 0 {
            Ok(decoder)
        } else {
            Err(unreadable())
        }
    }

    unsafe fn get<T>(&self, property: u32, value: &mut T) -> Result<(), Response> {
        let mut size = size_of::<T>() as u32;
        // SAFETY: the caller supplies the correct writable type for this property.
        let result = unsafe {
            ExtAudioFileGetProperty(
                self.0.as_ptr(),
                property,
                &mut size,
                std::ptr::from_mut(value).cast(),
            )
        };
        if result == 0 && size as usize == size_of::<T>() {
            Ok(())
        } else {
            Err(unreadable())
        }
    }

    fn read(&mut self, samples: &mut [f32]) -> Result<usize, Response> {
        let mut frames = samples.len() as u32;
        let mut buffers = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: size_of_val(samples) as u32,
                mData: samples.as_mut_ptr().cast(),
            }],
        };
        // SAFETY: the one mono Float32 buffer has space for the requested number of frames.
        let result = unsafe { ExtAudioFileRead(self.0.as_ptr(), &mut frames, &mut buffers) };
        if result == 0 && frames as usize <= samples.len() {
            Ok(frames as usize)
        } else {
            Err(unreadable())
        }
    }
}

/// A system decoder for streaming a validated upload as mono 16 kHz Float32.
#[derive(Debug)]
pub struct Pcm {
    decoder: Decoder,
    total: usize,
}

impl Pcm {
    /// Checks the duration and configures the system conversion.
    pub fn open(path: &Path) -> Result<Self, Response> {
        Decoder::open(path).map(|decoder| Self { decoder, total: 0 })
    }

    /// Fills one bounded frame and returns the sample count, or zero at EOF.
    pub fn read(&mut self, samples: &mut [f32]) -> Result<usize, Response> {
        if samples.is_empty() || size_of_val(samples) > islandcast_core::worker::MAX_PAYLOAD {
            return Err(unreadable());
        }
        let count = self.decoder.read(samples)?;
        self.total += count;
        if self.total > MAX_SAMPLES {
            return Err(Response::error(413, "The audio is longer than 60 minutes."));
        }
        if self.total == 0 {
            return Err(unreadable());
        }
        Ok(count)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: this decoder uniquely owns the open Extended Audio File.
        unsafe { ExtAudioFileDispose(self.0.as_ptr()) };
    }
}

pub(super) fn prepare(
    upload: &Upload,
    coordinated: bool,
) -> Result<tempfile::NamedTempFile, Response> {
    let owned_prefix;
    let prefix = if coordinated {
        owned_prefix = format!("{COORDINATED_PREFIX}{}-", std::process::id());
        &owned_prefix
    } else {
        PREFIX
    };
    let suffix = upload
        .extension()
        .map_or_else(String::new, |extension| format!(".{extension}"));
    let staging_error = |_| Response::error(500, "Could not stage the audio.");
    let mut file = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(&suffix)
        .tempfile()
        .map_err(staging_error)?;
    file.write_all(upload.audio()).map_err(staging_error)?;
    Decoder::open(file.path())?;
    Ok(file)
}

/// Sweeps only this app's staged requests. Call while holding the app's data lock.
pub fn sweep() {
    sweep_in(&std::env::temp_dir(), |name| name.starts_with(PREFIX));
}

/// Removes staged native uploads after their owning process exits.
pub fn sweep_coordinated() {
    sweep_in(&std::env::temp_dir(), abandoned);
}

fn abandoned(name: &str) -> bool {
    let Some((pid, _)) = name
        .strip_prefix(COORDINATED_PREFIX)
        .and_then(|name| name.split_once('-'))
    else {
        return false;
    };
    let Ok(pid) = pid.parse::<i32>() else {
        return false;
    };
    if pid <= 1 {
        return false;
    }
    // SAFETY: Signal zero only checks whether this positive process ID exists.
    let result = unsafe { libc::kill(pid, 0) };
    result < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

fn sweep_in(folder: &Path, stale: impl Fn(&str) -> bool) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(&stale)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub(super) fn transcribe(
    file: &Path,
    model: &mut ManagedParakeet,
    cancellation: &Cancellation,
) -> Result<String, Response> {
    let mut decoder = Decoder::open(file)?;
    model.acquire(cancellation).map_err(model_error)?;
    let result = recognize(&mut decoder, model, cancellation);
    model.release();
    result
}

fn recognize(
    decoder: &mut Decoder,
    model: &ManagedParakeet,
    cancellation: &Cancellation,
) -> Result<String, Response> {
    let mut all = Vec::new();
    let mut samples = vec![0.0; GROUP];
    let mut total = 0;
    loop {
        let mut filled = 0;
        while filled < samples.len() {
            model.check(cancellation).map_err(model_error)?;
            let end = (filled + SAMPLE_RATE).min(samples.len());
            let read = decoder.read(&mut samples[filled..end])?;
            if read == 0 {
                break;
            }
            filled += read;
            total += read;
            if total > MAX_SAMPLES {
                return Err(Response::error(413, "The audio is longer than 60 minutes."));
            }
        }
        if filled > 0 {
            let text = model
                .recognize_samples(&samples[..filled], cancellation)
                .map_err(model_error)?;
            if !text.is_empty() {
                all.push(text);
            }
        }
        if filled < samples.len() {
            break;
        }
    }
    model.check(cancellation).map_err(model_error)?;
    if total == 0 {
        Err(unreadable())
    } else {
        Ok(all.join(" "))
    }
}

fn unreadable() -> Response {
    Response::error(400, "Islandcast could not decode this audio file.")
}

fn model_error(error: Error) -> Response {
    match error {
        Error::Busy => Response::busy(),
        Error::Audio => unreadable(),
        Error::Model => Response::error(
            503,
            "Parakeet Ultra could not be prepared. Retry the request.",
        ),
        Error::Cancelled => Response::error(503, "Islandcast stopped sharing the model."),
        _ => Response::error(500, "Transcription failed."),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(crate) fn stereo_wav() -> Vec<u8> {
        const INPUT_RATE: u32 = 48_000;
        const FRAMES: u32 = INPUT_RATE / 10;
        const AUDIO_BYTES: u32 = FRAMES * 4;
        let mut wave = Vec::new();
        wave.extend_from_slice(b"RIFF");
        wave.extend_from_slice(&(AUDIO_BYTES + 36).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt ");
        wave.extend_from_slice(&16u32.to_le_bytes());
        wave.extend_from_slice(&1u16.to_le_bytes());
        wave.extend_from_slice(&2u16.to_le_bytes());
        wave.extend_from_slice(&INPUT_RATE.to_le_bytes());
        wave.extend_from_slice(&(INPUT_RATE * 4).to_le_bytes());
        wave.extend_from_slice(&4u16.to_le_bytes());
        wave.extend_from_slice(&16u16.to_le_bytes());
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&AUDIO_BYTES.to_le_bytes());
        for _ in 0..FRAMES * 2 {
            wave.extend_from_slice(&8_192i16.to_le_bytes());
        }
        wave
    }

    #[test]
    fn converts_stereo_wav_to_mono_model_samples() {
        let mut file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
        file.write_all(&stereo_wav()).unwrap();

        let mut decoder = Decoder::open(file.path()).unwrap();
        let mut samples = [0.0; SAMPLE_RATE / 10 + 64];
        let count = decoder.read(&mut samples).unwrap();
        assert_eq!(count, SAMPLE_RATE / 10);
        assert!(samples[count / 2].is_finite());
        assert!(samples[count / 2] > 0.1);
        assert_eq!(decoder.read(&mut samples).unwrap(), 0);
    }

    #[test]
    fn native_upload_sweep_preserves_live_and_unrelated_owners() {
        let own = format!("{COORDINATED_PREFIX}{}-test", std::process::id());
        assert!(!abandoned(&own));
        assert!(!abandoned("unrelated-2147483647-test"));
        assert!(!abandoned(&format!("{COORDINATED_PREFIX}0-test")));
        assert!(abandoned(&format!("{COORDINATED_PREFIX}{}-test", i32::MAX)));
    }

    #[test]
    fn sweep_removes_only_staged_upload_files() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        let staged = path(&format!("{PREFIX}a.wav"));
        let other = path("other.wav");
        let linked = path(&format!("{PREFIX}link"));
        let nested = path(&format!("{PREFIX}folder"));
        std::fs::write(&staged, b"x").unwrap();
        std::fs::write(&other, b"x").unwrap();
        std::os::unix::fs::symlink(&other, &linked).unwrap();
        std::fs::create_dir(&nested).unwrap();

        sweep_in(folder.path(), |name| name.starts_with(PREFIX));

        assert!(!staged.exists());
        assert!(other.exists());
        assert!(linked.symlink_metadata().is_ok());
        assert!(nested.is_dir());
    }
}
