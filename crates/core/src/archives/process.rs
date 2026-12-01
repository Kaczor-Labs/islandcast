// Ported from Tinycast, Archives/Service/ArchiveProcess.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

const MAX_LISTING: u64 = 64 << 20;

pub(super) fn run(
    mut command: Command,
    cancel: &Cancellation,
    listing: bool,
) -> Result<ResultText, Error> {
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
    let status = wait_for_exit(&mut child, listing.then_some(&output))?;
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

fn wait_for_exit(child: &mut Child, listing: Option<&File>) -> Result<ExitStatus, Error> {
    let Some(output) = listing else {
        // On SIGINT, HatchZip may still be saving an in-place extraction checkpoint.
        return child.wait().map_err(Into::into);
    };
    let group = Pid::from_raw(child.id() as i32);
    let error = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(error) => break error.into(),
        }
        if output
            .metadata()
            .is_ok_and(|metadata| metadata.len() > MAX_LISTING)
        {
            break Error::Listing;
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    if let Some(group) = group {
        let _ = kill_process_group(group, Signal::KILL);
    }
    let _ = child.wait();
    Err(error)
}

fn tail(file: &mut File, max: u64) -> io::Result<String> {
    let length = file.metadata()?.len().min(max);
    file.seek(SeekFrom::End(-(length as i64)))?;
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    use super::*;

    #[test]
    fn cancelling_interrupts_the_child_and_lets_it_finish_saving() {
        let (reader, writer) = UnixStream::pair().unwrap();
        // The child announces when its trap is installed. Cap the OS wait in case it fails.
        reader
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut output = BufReader::new(reader);
        let mut line = String::new();
        let cancel = Cancellation::default();
        let (mut child, _registered) = cancel
            .spawn(
                Command::new("/bin/sh")
                    .args([
                        "-c",
                        r#"trap 'printf "saved\n"; exit 0' INT
printf "ready\n"
read -r line"#,
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::from(OwnedFd::from(writer))),
            )
            .unwrap();

        output.read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n");
        line.clear();
        let stdin = child.stdin.take().unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| wait_for_exit(&mut child, None));
            cancel.cancel();
            let saved = output.read_line(&mut line);
            drop(stdin);
            assert!(waiting.join().unwrap().unwrap().success());
            saved.unwrap();
        });
        assert_eq!(line, "saved\n");
        assert!(matches!(cancel.check(), Err(Error::Cancelled)));
    }
}
