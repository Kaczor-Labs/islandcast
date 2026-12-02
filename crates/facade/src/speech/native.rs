use std::io;
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::process::Command;
use std::ptr;
use std::sync::{Arc, Mutex};

use core_rules::downloads_extras::Cancellation;
use core_rules::speech::Busy;
use core_rules::transcription_server::{Preferences, Response};
use islandcast_mac::downloads_extras::parakeet;
use islandcast_mac::transcription_server::{Pcm, Server, SpeechDispatch};

use super::dictation::Dictation;
use super::host::{DownloadError, Host};
use crate::{INTERNAL, INVALID_ARGUMENT, IcBuf, Status, boundary, frame, path_from_bytes};

pub(super) const SPEECH_BUSY: Status = -12;

pub(super) struct IcSpeech {
    pub(super) host: Arc<Host>,
    pub(super) dictation: Dictation,
    pub(super) data: PathBuf,
    listener: Mutex<Option<Server>>,
}

impl IcSpeech {
    fn open(data: PathBuf, model: PathBuf) -> Self {
        islandcast_mac::dictation::recover_volume(&data);
        #[cfg(not(test))]
        islandcast_mac::transcription_server::sweep_coordinated_uploads();
        let host = Arc::new(Host::new(model, worker_command));
        let speech = Self {
            host,
            dictation: Dictation::default(),
            listener: Mutex::default(),
            data,
        };
        let preferences = Preferences::load(&speech.data);
        if preferences.enabled && speech.listen(preferences.port).is_err() {
            eprintln!("Islandcast could not start the transcription server.");
        }
        speech
    }

    fn listen(&self, port: u16) -> Result<(), Status> {
        let mut listener = self.listener.lock().map_err(|_| INTERNAL)?;
        *listener = None;
        if port != 0 {
            *listener = Some(
                Server::start_coordinated(port, self.host.clone(), || {
                    eprintln!("Islandcast stopped sharing the model.");
                })
                .map_err(|_| INTERNAL)?,
            );
        }
        Ok(())
    }
}

impl Drop for IcSpeech {
    fn drop(&mut self) {
        self.dictation.cancel_active(&self.host);
    }
}

#[cfg(test)]
use super::tests::worker_command;

#[cfg(not(test))]
fn worker_command() -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--worker");
    Ok(command)
}

struct HttpError(Response);

impl From<Busy> for HttpError {
    fn from(_: Busy) -> Self {
        Self(Response::busy())
    }
}

impl From<io::Error> for HttpError {
    fn from(_: io::Error) -> Self {
        Self(Response::error(
            503,
            "Transcription stopped. Retry the request.",
        ))
    }
}

impl SpeechDispatch for Host {
    fn transcribe(&self, file: &Path, cancellation: &Cancellation) -> Result<String, Response> {
        let mut decoder = None;
        let result = self.http::<HttpError>(cancellation, |frame, job| {
            if decoder.is_none() {
                let input = Pcm::open(file).map_err(HttpError)?;
                parakeet::prepare(self.model(), job, |_| {}).map_err(|_| {
                    HttpError(Response::error(
                        503,
                        "Parakeet Ultra could not be prepared.",
                    ))
                })?;
                decoder = Some(input);
            }
            decoder
                .as_mut()
                .expect("opened audio")
                .read(frame)
                .map_err(HttpError)
        });
        result
            .map_err(|error| error.0)?
            .filter(|result| self.is_current(result))
            .map(|result| result.text)
            .ok_or_else(Response::busy)
    }

    fn cancel(&self, cancellation: &Cancellation) {
        self.cancel_http(cancellation);
    }
}

/// # Safety
/// Paths must be valid input ranges and the output must be writable and disjoint.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_speech_open(
    data: *const u8,
    data_len: u32,
    model: *const u8,
    model_len: u32,
    out: *mut *mut IcSpeech,
) -> Status {
    boundary(|| {
        if out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller guarantees live input and exclusive output storage.
        let (data, model) = unsafe {
            out.write(ptr::null_mut());
            (
                path_from_bytes(frame(data, data_len)?)?,
                path_from_bytes(frame(model, model_len)?)?,
            )
        };
        let speech = IcSpeech::open(data.to_owned(), model.to_owned());
        // SAFETY: The same output slot remains exclusively borrowed.
        unsafe { out.write(Box::into_raw(Box::new(speech))) };
        Ok(())
    })
}

/// # Safety
/// The handle must be live, exclusively owned and consumed exactly once.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_speech_close(speech: *mut IcSpeech) -> Status {
    boundary(|| {
        if speech.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller relinquishes the box allocated by ic_speech_open.
        drop(unsafe { Box::from_raw(speech) });
        Ok(())
    })
}

/// # Safety
/// The handle must remain live throughout this call.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_speech_listen(speech: *const IcSpeech, port: u16) -> Status {
    boundary(|| {
        if port != 0 && port < 1024 {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller keeps the shared handle live.
        let speech = unsafe { speech.as_ref() }.ok_or(INVALID_ARGUMENT)?;
        speech.listen(port)
    })
}

/// # Safety
/// The handle must remain live throughout this call.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_speech_rotate_token(speech: *const IcSpeech) -> Status {
    boundary(|| {
        // SAFETY: The caller keeps the shared handle live.
        let speech = unsafe { speech.as_ref() }.ok_or(INVALID_ARGUMENT)?;
        speech
            .listener
            .lock()
            .map_err(|_| INTERNAL)?
            .as_ref()
            .ok_or(INVALID_ARGUMENT)?
            .regenerate_token()
            .map_err(|_| INTERNAL)
    })
}

/// # Safety
/// The handle and path must remain live. The output must be writable and hold no live buffer.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_speech_download(
    speech: *const IcSpeech,
    path: *const u8,
    len: u32,
    out: *mut IcBuf,
) -> Status {
    boundary(|| {
        if out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller keeps the shared handle and path live, with exclusive output.
        let (speech, path) = unsafe {
            out.write(IcBuf::default());
            (
                speech.as_ref().ok_or(INVALID_ARGUMENT)?,
                path_from_bytes(frame(path, len)?)?,
            )
        };
        let prepared = speech.host.prepare_download().map_err(|_| SPEECH_BUSY)?;
        let mut decoder = Pcm::open(path).map_err(|_| INVALID_ARGUMENT)?;
        parakeet::prepare(speech.host.model(), &Cancellation::default(), |_| {})
            .map_err(|_| INTERNAL)?;
        let result = speech.host.download_with(prepared, |frame, _| {
            decoder
                .read(frame)
                .map_err(|_| io::Error::other("could not decode download").into())
        });
        let result = match result {
            Ok(Some(result)) if speech.host.is_current(&result) => result,
            Ok(_) | Err(DownloadError::Busy) => return Err(SPEECH_BUSY),
            Err(DownloadError::Worker(error)) => {
                eprintln!("Islandcast could not transcribe the download: {error}");
                return Err(INTERNAL);
            }
        };
        let bytes = IcBuf::from_bytes(result.text.into_bytes())?;
        // SAFETY: The output slot is exclusively borrowed for the call.
        unsafe { out.write(bytes) };
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt;
    use std::ptr;

    use crate::speech::dictation::{
        ic_dictation_begin, ic_dictation_cancel, ic_dictation_deliver, ic_dictation_finish,
        ic_dictation_pcm,
    };
    use crate::{FRAME_TOO_LARGE, OK, ic_buf_free};

    use super::*;

    #[test]
    fn speech_abi_caps_dictation_and_rejects_superseded_sessions() {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().as_os_str().as_bytes();
        let mut speech = ptr::null_mut();
        let mut target = ptr::null_mut();
        let mut token = 0;
        let mut cap = 0;
        let mut copy = IcBuf::default();
        let mut delivered = 255;
        let model = folder.path().join("unused-model");
        let model = model.as_os_str().as_bytes();
        let pcm = vec![0.25; crate::speech::infer::PCM_PER_FRAME];
        let count = pcm.len() as u32;

        // SAFETY: Every input range is readable and the disjoint output slots are writable.
        // Each live handle is used for its own session. Deliver and Close consume their handles.
        unsafe {
            assert_eq!(
                ic_speech_open(
                    data.as_ptr(),
                    data.len() as u32,
                    model.as_ptr(),
                    model.len() as u32,
                    &mut speech
                ),
                OK
            );
            assert_eq!(ic_speech_listen(speech, 0), OK);
            assert_eq!(ic_speech_listen(speech, 42), INVALID_ARGUMENT);
            assert_eq!(ic_speech_rotate_token(speech), INVALID_ARGUMENT);
            assert_eq!(ic_dictation_begin(speech, 2, &mut token, &mut target), OK);
            assert_ne!(token, 0);
            assert_eq!(
                ic_speech_download(speech, data.as_ptr(), data.len() as u32, &mut copy),
                SPEECH_BUSY
            );
            assert_eq!(
                ic_dictation_pcm(speech, token, ptr::null(), count + 1, &mut cap),
                FRAME_TOO_LARGE
            );
            let frames = core_rules::dictation::MAX_SAMPLES.div_ceil(pcm.len());
            for frame in 1..=frames {
                assert_eq!(
                    ic_dictation_pcm(speech, token, pcm.as_ptr(), count, &mut cap),
                    OK
                );
                assert_eq!(cap, u8::from(frame == frames));
            }
            assert_eq!(
                ic_dictation_pcm(speech, token, pcm.as_ptr(), count, &mut cap),
                OK
            );
            assert_eq!(cap, 0);
            assert_eq!(ic_dictation_cancel(speech, token), OK);
            let stale = token;
            assert_eq!(ic_dictation_deliver(speech, target, &mut delivered), OK);
            assert_eq!(delivered, 0);
            assert_eq!(ic_dictation_begin(speech, 2, &mut token, &mut target), OK);
            assert_ne!(stale, token);
            assert_eq!(ic_dictation_cancel(speech, stale), OK);
            assert_eq!(
                ic_dictation_pcm(speech, stale, pcm.as_ptr(), 1, &mut cap),
                INVALID_ARGUMENT
            );
            assert_eq!(
                ic_dictation_pcm(speech, token, pcm.as_ptr(), 1, &mut cap),
                OK
            );
            assert_eq!(ic_dictation_finish(speech, token), OK);
            assert_eq!(ic_dictation_deliver(speech, target, &mut delivered), OK);
            assert_eq!(delivered, 0);
            assert_eq!(ic_buf_free(copy), OK);
            assert_eq!(ic_speech_close(speech), OK);
        }
    }
}
