use std::mem;
use std::ptr;
use std::sync::{Arc, Mutex, MutexGuard};

use core_rules::dictation::{Audio, Destination, Phase, Session, Token, format_text};
use core_rules::speech::PasteTarget;
use islandcast_mac::dictation::{Ducking, copy_transcript, paste_transcript};
use islandcast_mac::text_items::TextTarget;

use super::host::{DownloadError, Host, ResultText};
use super::native::{IcSpeech, SPEECH_BUSY};
use crate::{FRAME_TOO_LARGE, INTERNAL, INVALID_ARGUMENT, Status, boundary};

#[derive(Default)]
pub(super) struct Dictation(Mutex<State>);

#[derive(Default)]
struct State {
    session: Session,
    run: Option<Run>,
}

struct Run {
    token: Token,
    audio: Audio,
    ducking: Option<Ducking>,
    result: Option<ResultText>,
}

pub(super) struct IcDictationTarget {
    host: Arc<Host>,
    token: Token,
    destination: Destination,
    target: Option<TextTarget>,
}

impl Dictation {
    fn lock(&self) -> Result<MutexGuard<'_, State>, Status> {
        self.0.lock().map_err(|_| INTERNAL)
    }

    fn begin(&self, host: &Host, duck: impl FnOnce() -> Option<Ducking>) -> Result<Token, Status> {
        let mut state = self.lock()?;
        let token = state.session.start().ok_or(SPEECH_BUSY)?;
        if host.reserve_dictation(token).is_err() {
            state.session.cancel();
            return Err(SPEECH_BUSY);
        }
        state.run = Some(Run {
            token,
            audio: Audio::default(),
            ducking: duck(),
            result: None,
        });
        Ok(token)
    }

    fn append(&self, token: u64, samples: &[f32]) -> Result<bool, Status> {
        let mut state = self.lock()?;
        if state.session.phase() != Some(Phase::Recording) {
            return Err(INVALID_ARGUMENT);
        }
        Ok(state.current(token)?.audio.push(samples))
    }

    fn finish(&self, host: &Host, token: u64) -> Result<(), Status> {
        let (token, samples) = {
            let mut state = self.lock()?;
            state.current(token)?;
            if !state.session.finish() {
                return Err(INVALID_ARGUMENT);
            }
            let run = state.current(token)?;
            drop(run.ducking.take());
            (run.token, mem::take(&mut run.audio).into_samples())
        };
        let result = host.dictation(token, &samples);
        let mut state = self.lock()?;
        if !state.session.current(token) {
            return Ok(());
        }
        match result {
            Ok(Some(result)) => {
                state.current(token.wire())?.result = Some(result);
                Ok(())
            }
            Ok(None) => {
                state.cancel(host);
                Ok(())
            }
            Err(error) => {
                state.cancel(host);
                match error {
                    DownloadError::Busy => Err(SPEECH_BUSY),
                    DownloadError::Worker(error) => {
                        eprintln!("Islandcast could not transcribe Dictation: {error}");
                        Err(INTERNAL)
                    }
                }
            }
        }
    }

    pub(super) fn cancel_active(&self, host: &Host) {
        if let Ok(mut state) = self.lock() {
            state.cancel(host);
        }
    }

    fn cancel(&self, host: &Host, token: u64) -> Result<(), Status> {
        let mut state = self.lock()?;
        if state.current(token).is_ok() {
            state.cancel(host);
        }
        Ok(())
    }

    fn deliver(&self, target: &IcDictationTarget) -> Result<u8, Status> {
        let mut state = self.lock()?;
        let Ok(run) = state.current(target.token.wire()) else {
            return Ok(0);
        };
        let Some(result) = run.result.take() else {
            return Err(SPEECH_BUSY);
        };
        let current = target
            .target
            .as_ref()
            .filter(|target| target.still_focused());
        let target_state = if current.is_some() {
            PasteTarget::Matches
        } else {
            PasteTarget::Changed
        };
        let destination =
            target
                .host
                .delivery(&result, &state.session, target.destination, target_state);
        let mut delivered = 0;
        if let Some(destination) = destination {
            let plain = format_text(&result.text, None);
            if !plain.is_empty() {
                if destination.pastes()
                    && let Some(target) = current
                    && paste_transcript(target, &plain).is_ok()
                {
                    delivered |= 1;
                }
                if destination.copies() && copy_transcript(&plain) {
                    delivered |= 2;
                }
            }
        }
        state.cancel(&target.host);
        Ok(delivered)
    }
}

impl State {
    fn current(&mut self, token: u64) -> Result<&mut Run, Status> {
        self.run
            .as_mut()
            .filter(|run| run.token.wire() == token && self.session.current(run.token))
            .ok_or(INVALID_ARGUMENT)
    }

    fn cancel(&mut self, host: &Host) {
        self.session.cancel();
        if let Some(run) = self.run.take() {
            host.cancel_dictation(run.token);
        }
    }
}

/// # Safety
/// Call on the main thread. The handle must stay live and the outputs must be writable and disjoint.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_dictation_begin(
    speech: *const IcSpeech,
    destination: u8,
    token: *mut u64,
    out: *mut *mut IcDictationTarget,
) -> Status {
    boundary(|| {
        if token.is_null() || out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller guarantees both output slots and the shared handle.
        let speech = unsafe {
            token.write(0);
            out.write(ptr::null_mut());
            speech.as_ref().ok_or(INVALID_ARGUMENT)?
        };
        let destination = match destination {
            1 => Destination::Paste,
            2 => Destination::Copy,
            3 => Destination::PasteAndCopy,
            _ => return Err(INVALID_ARGUMENT),
        };
        let target = destination
            .pastes()
            .then(TextTarget::frontmost)
            .and_then(Result::ok);
        let session = speech.dictation.begin(&speech.host, || {
            #[cfg(not(test))]
            {
                std::fs::create_dir_all(&speech.data).ok()?;
                islandcast_mac::dictation::duck(&speech.data)
            }
            #[cfg(test)]
            None
        })?;
        let target = IcDictationTarget {
            host: speech.host.clone(),
            token: session,
            destination,
            target,
        };
        // SAFETY: Both output slots remain exclusively borrowed.
        unsafe {
            token.write(session.wire());
            out.write(Box::into_raw(Box::new(target)));
        }
        Ok(())
    })
}

/// # Safety
/// The shared handle and aligned sample range must stay live. The cap output must be writable and disjoint.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_dictation_pcm(
    speech: *const IcSpeech,
    token: u64,
    samples: *const f32,
    count: u32,
    capped: *mut u8,
) -> Status {
    boundary(|| {
        if capped.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller guarantees the live handle and exclusive output slot.
        let speech = unsafe {
            capped.write(0);
            speech.as_ref().ok_or(INVALID_ARGUMENT)?
        };
        if count as usize > super::infer::PCM_PER_FRAME {
            return Err(FRAME_TOO_LARGE);
        }
        let samples = if count == 0 {
            &[]
        } else {
            if samples.is_null() || !samples.is_aligned() {
                return Err(INVALID_ARGUMENT);
            }
            // SAFETY: The caller keeps this aligned, initialized range readable.
            unsafe { std::slice::from_raw_parts(samples, count as usize) }
        };
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(INVALID_ARGUMENT);
        }
        let at_limit = speech.dictation.append(token, samples)?;
        // SAFETY: The output slot is still exclusively borrowed.
        unsafe { capped.write(u8::from(at_limit)) };
        Ok(())
    })
}

/// # Safety
/// The shared handle must stay live throughout this call, including while it waits for the worker.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_dictation_finish(speech: *const IcSpeech, token: u64) -> Status {
    boundary(|| {
        // SAFETY: The caller guarantees a live shared handle.
        let speech = unsafe { speech.as_ref() }.ok_or(INVALID_ARGUMENT)?;
        speech.dictation.finish(&speech.host, token)
    })
}

/// # Safety
/// The shared handle must stay live throughout this call.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_dictation_cancel(speech: *const IcSpeech, token: u64) -> Status {
    boundary(|| {
        // SAFETY: The caller guarantees a live shared handle.
        let speech = unsafe { speech.as_ref() }.ok_or(INVALID_ARGUMENT)?;
        speech.dictation.cancel(&speech.host, token)
    })
}

/// # Safety
/// Call on the main thread. Handles must be live. The output must be writable and disjoint.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ic_dictation_deliver(
    speech: *const IcSpeech,
    target: *mut IcDictationTarget,
    out: *mut u8,
) -> Status {
    boundary(|| {
        if target.is_null() || out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller guarantees a live shared handle and an exclusive output.
        let speech = unsafe {
            out.write(0);
            speech.as_ref().ok_or(INVALID_ARGUMENT)?
        };
        // SAFETY: The caller keeps exclusive ownership on error and relinquishes it on success.
        let pending = unsafe { &*target };
        if !Arc::ptr_eq(&speech.host, &pending.host) {
            return Err(INVALID_ARGUMENT);
        }
        let delivered = speech.dictation.deliver(pending)?;
        // SAFETY: The caller relinquishes the target once and the slot stays writable.
        unsafe {
            drop(Box::from_raw(target));
            out.write(delivered);
        }
        Ok(())
    })
}
