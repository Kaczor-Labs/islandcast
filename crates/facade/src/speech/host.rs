use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use core_rules::dictation::{Destination, Session, Token};
use core_rules::downloads_extras::Cancellation;
use core_rules::speech::{Busy, Completion, Coordinator, Generation, JobId, Lease, PasteTarget};

use super::process::{ChildWorker, Job, Terminal};

pub(super) struct Host {
    model: PathBuf,
    command: fn() -> io::Result<Command>,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    core: Coordinator,
    active: Option<(Lease, Arc<Job>)>,
    http: Vec<(JobId, Cancellation)>,
}

pub(super) struct ResultText {
    pub(super) grant: Completion,
    pub(super) text: String,
}

impl Host {
    pub(super) fn new(model: PathBuf, command: fn() -> io::Result<Command>) -> Self {
        Self {
            model,
            command,
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    pub(super) fn reserve_dictation(&self, token: Token) -> Result<(), Busy> {
        let mut state = self.lock();
        if let Some(lease) = state.core.reserve_dictation(token)? {
            state.signal(lease);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn reserve_after_ack(&self, token: Token, finish: impl FnOnce()) {
        let mut state = self.lock();
        let (_, active) = state.active.as_ref().unwrap();
        finish();
        active.wait_for_reap();
        if let Some(lease) = state.core.reserve_dictation(token).unwrap() {
            state.signal(lease);
        }
    }

    pub(super) fn cancel_dictation(&self, token: Token) {
        let mut state = self.lock();
        if let Some(lease) = state.core.cancel_dictation(token) {
            state.signal(lease);
        }
        self.changed.notify_all();
    }

    pub(super) fn dictation(
        &self,
        token: Token,
        samples: &[f32],
    ) -> Result<Option<ResultText>, DownloadError> {
        let mut state = self.lock();
        while state.active.is_some() && state.core.dictation_waiting(token) {
            state = self.wait(state);
        }
        if !state.core.ready_for_dictation(token) {
            return Ok(None);
        }
        self.start(
            state,
            |core, pid| core.grant_dictation(token, pid),
            pcm(samples),
        )
    }

    pub(super) fn delivery(
        &self,
        result: &ResultText,
        session: &Session,
        destination: Destination,
        target: PasteTarget,
    ) -> Option<Destination> {
        self.lock()
            .core
            .dictation_delivery(&result.grant, session, destination, target)
    }

    pub(super) fn http<E: From<io::Error> + From<Busy>>(
        &self,
        cancel: &Cancellation,
        fill: impl FnMut(&mut [f32], &Cancellation) -> Result<usize, E>,
    ) -> Result<Option<ResultText>, E> {
        let mut state = self.lock();
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let id = state.core.queue_http()?;
        state.http.push((id, cancel.clone()));
        #[cfg(test)]
        self.changed.notify_all();
        while !state.core.ready_for_http(id) {
            if cancel.is_cancelled() {
                state.core.withdraw_http(id);
                state.http.retain(|(queued, _)| *queued != id);
                self.changed.notify_all();
                return Ok(None);
            }
            state = self.wait(state);
        }
        let result = if cancel.is_cancelled() {
            drop(state);
            Ok(None)
        } else {
            self.start(state, |core, pid| core.grant_http(pid).ok_or(Busy), fill)
        };
        let mut state = self.lock();
        state.core.withdraw_http(id);
        state.http.retain(|(queued, _)| *queued != id);
        self.changed.notify_all();
        result
    }

    #[cfg(test)]
    pub(super) fn wait_for_http(&self, count: usize) {
        let (state, _) = self
            .changed
            .wait_timeout_while(self.lock(), std::time::Duration::from_secs(8), |state| {
                state.http.len() < count
            })
            .unwrap();
        assert_eq!(state.http.len(), count);
    }

    pub(super) fn cancel_http(&self, cancel: &Cancellation) {
        let mut state = self.lock();
        let id = state
            .http
            .iter()
            .find_map(|(id, pending)| pending.same(cancel).then_some(*id));
        if let Some(id) = id {
            state.core.withdraw_http(id);
            if let Some((lease, _)) = state.active.as_ref()
                && lease.id() == id
            {
                let lease = *lease;
                if let Some(lease) = state.core.cancel(lease) {
                    state.signal(lease);
                }
            }
        }
        self.changed.notify_all();
    }

    #[cfg(target_os = "macos")]
    pub(super) fn model(&self) -> &std::path::Path {
        &self.model
    }

    #[cfg(target_os = "macos")]
    pub(super) fn is_current(&self, result: &ResultText) -> bool {
        result.grant.is_current(&self.lock().core)
    }

    pub(super) fn prepare_download(&self) -> Result<Generation, Busy> {
        self.lock().core.prepare_download()
    }

    pub(super) fn download_with(
        &self,
        generation: Generation,
        fill: impl FnMut(&mut [f32], &Cancellation) -> Result<usize, DownloadError>,
    ) -> Result<Option<ResultText>, DownloadError> {
        let state = self.lock();
        if state.core.prepare_download()? != generation {
            return Err(Busy.into());
        }
        self.start(
            state,
            |core, pid| core.grant_download(generation, pid),
            fill,
        )
    }

    #[cfg(test)]
    pub(super) fn download(
        &self,
        generation: Generation,
        samples: &[f32],
    ) -> Result<Option<ResultText>, DownloadError> {
        self.download_with(generation, pcm(samples))
    }

    fn start<E: From<io::Error> + From<Busy>>(
        &self,
        mut state: MutexGuard<'_, State>,
        grant: impl FnOnce(&mut Coordinator, std::num::NonZeroU32) -> Result<Lease, Busy>,
        fill: impl FnMut(&mut [f32], &Cancellation) -> Result<usize, E>,
    ) -> Result<Option<ResultText>, E> {
        let (mut child, socket) = ChildWorker::spawn(&mut (self.command)()?)?;
        let lease = grant(&mut state.core, child.pid())?;
        let job = match child.start(socket, lease, &self.model) {
            Ok(job) => job,
            Err(error) => {
                if child.reap(true).is_ok() {
                    state.core.worker_stopped(lease);
                }
                self.changed.notify_all();
                return Err(error.into());
            }
        };
        state.active = Some((lease, job.clone()));
        drop(state);
        let terminal = job.exchange(fill);
        let reaped = child.reap(terminal.is_err());
        let mut state = self.lock();
        if terminal.is_err() && reaped.is_err() {
            return terminal.map(|_| None);
        }
        state.active = None;
        let result = match terminal {
            Ok(Terminal::Done(text)) => Ok(state
                .core
                .completed(lease)
                .map(|grant| ResultText { grant, text })),
            Ok(Terminal::Error(message)) => {
                state.core.worker_stopped(lease);
                if job.cancelled() || message == "cancelled" {
                    Ok(None)
                } else {
                    Err(io::Error::other(message).into())
                }
            }
            Err(error) => {
                state.core.worker_stopped(lease);
                if job.cancelled() {
                    Ok(None)
                } else {
                    Err(error)
                }
            }
        };
        self.changed.notify_all();
        result
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("speech coordinator lock")
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).expect("speech coordinator lock")
    }
}

impl State {
    fn signal(&self, lease: Lease) {
        if let Some((active, job)) = &self.active
            && *active == lease
        {
            job.cancel();
        }
    }
}

fn pcm<E>(mut remaining: &[f32]) -> impl FnMut(&mut [f32], &Cancellation) -> Result<usize, E> {
    move |output, _| {
        let (read, rest) = remaining.split_at(remaining.len().min(output.len()));
        output[..read.len()].copy_from_slice(read);
        remaining = rest;
        Ok(read.len())
    }
}

#[derive(Debug)]
pub(super) enum DownloadError {
    Busy,
    Worker(io::Error),
}

impl From<Busy> for DownloadError {
    fn from(_: Busy) -> Self {
        Self::Busy
    }
}

impl From<io::Error> for DownloadError {
    fn from(error: io::Error) -> Self {
        Self::Worker(error)
    }
}
