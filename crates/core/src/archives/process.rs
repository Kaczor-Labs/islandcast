// Ported from Tinycast, Archives/Service/ArchiveProcess.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

use super::Error;

#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<Mutex<CancelState>>);

#[derive(Debug, Default)]
struct CancelState {
    cancelled: bool,
    group: Option<Pid>,
}

impl Cancellation {
    pub fn cancel(&self) {
        let mut state = self.0.lock().expect("archive cancellation lock poisoned");
        if std::mem::replace(&mut state.cancelled, true) {
            return;
        }
        if let Some(group) = state.group {
            let _ = kill_process_group(group, Signal::INT);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0
            .lock()
            .expect("archive cancellation lock poisoned")
            .cancelled
    }

    pub(super) fn check(&self) -> Result<(), Error> {
        self.before_publish(|| Ok(()))
    }

    /// Publication and cancellation have a single order, even when they race.
    pub(super) fn before_publish<T>(
        &self,
        publish: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        let stopped = self.0.lock().expect("archive cancellation lock poisoned");
        if stopped.cancelled {
            Err(Error::Cancelled)
        } else {
            publish()
        }
    }

    fn spawn(&self, command: &mut Command) -> Result<(Child, ProcessGroup<'_>), Error> {
        let mut state = self.0.lock().expect("archive cancellation lock poisoned");
        if state.cancelled {
            return Err(Error::Cancelled);
        }
        let child = command.process_group(0).spawn()?;
        let group = Pid::from_raw(child.id() as i32);
        state.group = group;
        Ok((child, ProcessGroup { cancel: self }))
    }
}

struct ProcessGroup<'a> {
    cancel: &'a Cancellation,
}

impl Drop for ProcessGroup<'_> {
    fn drop(&mut self) {
        self.cancel
            .0
            .lock()
            .expect("archive cancellation lock poisoned")
            .group = None;
    }
}

pub(super) struct ResultText {
    pub status: i32,
    pub output: String,
    pub errors: String,
}

impl ResultText {
    pub fn detail(&self, fallback: &str) -> String {
        [&self.errors, &self.output]
            .iter()
            .find_map(|stream| {
                let line = stream
                    .lines()
                    .rev()
                    .map(str::trim)
                    .find(|line| !line.is_empty())?;
                Some(line.strip_prefix("error: ").unwrap_or(line).to_owned())
            })
            .unwrap_or_else(|| fallback.to_owned())
    }
}

pub(super) fn run(
    mut command: Command,
    cancel: &Cancellation,
    listing: bool,
) -> Result<ResultText, Error> {
    const MAX_LISTING: u64 = 64 << 20;
    const MAX_DIAGNOSTIC: u64 = 64 << 10;
    cancel.check()?;
    let mut output = tempfile::tempfile()?;
    let mut errors = tempfile::tempfile()?;
    let directory = std::path::Path::new(command.get_program()).parent();
    let inherited = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
    if let Ok(path) = std::env::join_paths(
        directory
            .into_iter()
            .chain([
                std::path::Path::new("/opt/homebrew/bin"),
                std::path::Path::new("/usr/local/bin"),
            ])
            .map(std::path::Path::to_owned)
            .chain(std::env::split_paths(&inherited)),
    ) {
        command.env("PATH", path);
    }
    command.env("NO_COLOR", "1");
    if command.get_program() == "/bin/sh"
        || command
            .get_envs()
            .all(|(name, _)| name != "HATCHZIP_PASSWORD")
    {
        command.env_remove("HATCHZIP_PASSWORD");
    }
    let (mut child, registered) = cancel.spawn(
        command
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(errors.try_clone()?),
    )?;
    let group = Pid::from_raw(child.id() as i32);
    let signal = |signal| {
        if let Some(group) = group {
            let _ = kill_process_group(group, signal);
        }
    };
    let mut interrupted = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                signal(Signal::KILL);
                let _ = child.wait();
                return Err(error.into());
            }
        }
        if listing
            && output
                .metadata()
                .is_ok_and(|metadata| metadata.len() > MAX_LISTING)
        {
            signal(Signal::KILL);
            let _ = child.wait();
            return Err(Error::Listing);
        }
        if cancel.is_cancelled() {
            if let Some(started) = interrupted {
                if Instant::now().duration_since(started) > Duration::from_secs(5) {
                    signal(Signal::KILL);
                }
            } else {
                interrupted = Some(Instant::now());
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    drop(registered);
    cancel.check()?;
    let output = if listing {
        if output.metadata()?.len() > MAX_LISTING {
            return Err(Error::Listing);
        }
        output.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        output.take(MAX_LISTING).read_to_end(&mut bytes)?;
        String::from_utf8(bytes).map_err(|_| Error::Listing)?
    } else {
        tail(&mut output, MAX_DIAGNOSTIC)?
    };
    Ok(ResultText {
        status: status.code().unwrap_or(-1),
        output,
        errors: tail(&mut errors, MAX_DIAGNOSTIC)?,
    })
}

fn tail(file: &mut File, max: u64) -> io::Result<String> {
    let length = file.metadata()?.len().min(max);
    file.seek(SeekFrom::End(-(length as i64)))?;
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
