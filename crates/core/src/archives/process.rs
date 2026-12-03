// Ported from Tinycast, Archives/Service/ArchiveProcess.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use rustix::process::{Pid, Signal, kill_process, kill_process_group};

use super::{Engine, Error, listing};

#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<Mutex<CancelState>>);

#[derive(Debug, Default)]
struct CancelState {
    cancelled: bool,
    child: Option<Pid>,
    inherited_group: bool,
}

impl Cancellation {
    /// Leaves children in the supervising worker's process group.
    pub fn in_worker() -> Self {
        Self(Arc::new(Mutex::new(CancelState {
            inherited_group: true,
            ..CancelState::default()
        })))
    }

    pub(super) fn fresh(&self) -> Self {
        if self
            .0
            .lock()
            .expect("archive cancellation lock poisoned")
            .inherited_group
        {
            Self::in_worker()
        } else {
            Self::default()
        }
    }

    pub fn cancel(&self) {
        let mut state = self.0.lock().expect("archive cancellation lock poisoned");
        if std::mem::replace(&mut state.cancelled, true) {
            return;
        }
        state.signal(Signal::INT);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0
            .lock()
            .expect("archive cancellation lock poisoned")
            .cancelled
    }

    pub(super) fn check(&self) -> Result<(), Error> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Refuses to publish once a stop came in. Publishing runs without the lock, so a stop
    /// request during publication returns at once and publication finishes.
    pub(super) fn before_publish<T>(
        &self,
        publish: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.check()?;
        publish()
    }

    fn spawn(&self, command: &mut Command) -> Result<(Child, ProcessGroup<'_>), Error> {
        let mut state = self.0.lock().expect("archive cancellation lock poisoned");
        if state.cancelled {
            return Err(Error::Cancelled);
        }
        if !state.inherited_group {
            command.process_group(0);
        }
        let child = command.spawn()?;
        state.child = Some(Pid::from_child(&child));
        Ok((child, ProcessGroup { cancel: self }))
    }
}

impl CancelState {
    fn signal(&self, signal: Signal) {
        if let Some(pid) = self.child {
            let _ = if self.inherited_group {
                kill_process(pid, signal)
            } else {
                kill_process_group(pid, signal)
            };
        }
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
            .child = None;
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

pub(super) fn run(command: Command, cancel: &Cancellation) -> Result<ResultText, Error> {
    run_with_listing(command, cancel, None).map(|(result, _)| result)
}

pub(super) fn list(
    command: Command,
    cancel: &Cancellation,
    engine: Engine,
    size: u64,
) -> Result<(ResultText, Result<(), Error>), Error> {
    run_with_listing(command, cancel, Some((engine, size)))
}

fn run_with_listing(
    mut command: Command,
    cancel: &Cancellation,
    listing: Option<(Engine, u64)>,
) -> Result<(ResultText, Result<(), Error>), Error> {
    cancel.check()?;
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
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )?;
    let mut stdout = Diagnostic::new(child.stdout.take().expect("piped stdout"));
    let mut stderr = Diagnostic::new(child.stderr.take().expect("piped stderr"));
    std::thread::scope(|scope| {
        let errors = scope.spawn(move || {
            io::copy(&mut stderr, &mut io::sink())?;
            Ok::<_, io::Error>(stderr.text())
        });
        let mut input = (&mut stdout).take(listing.map_or(u64::MAX, |_| MAX_LISTING + 1));
        let validated = listing.map_or(Ok(()), |(engine, size)| {
            listing::validate_reader(engine, io::BufReader::new(&mut input), size)
        });
        let drained = io::copy(&mut input, &mut io::sink());
        let too_long = input.limit() == 0;
        if too_long || drained.is_err() {
            cancel
                .0
                .lock()
                .expect("archive cancellation lock poisoned")
                .signal(Signal::KILL);
        }
        // Leave the PID reserved until it is no longer a cancellation target.
        let exited = loop {
            match rustix::process::waitid(
                rustix::process::WaitId::Pid(Pid::from_child(&child)),
                rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOWAIT,
            ) {
                Err(rustix::io::Errno::INTR) => continue,
                result => break result,
            }
        };
        drop(registered);
        if exited.is_err() {
            let _ = child.kill();
        }
        let status = child.wait();
        exited.map_err(io::Error::from)?;
        cancel.check()?;
        if too_long {
            return Err(Error::Listing);
        }
        drained?;
        let errors = errors.join().expect("diagnostic reader panicked")?;
        Ok((
            ResultText {
                status: status?.code().unwrap_or(-1),
                output: stdout.text(),
                errors,
            },
            validated,
        ))
    })
}

const MAX_DIAGNOSTIC: usize = 64 << 10;

struct Diagnostic<R> {
    reader: R,
    tail: VecDeque<u8>,
}

impl<R> Diagnostic<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            tail: VecDeque::new(),
        }
    }

    fn text(&mut self) -> String {
        String::from_utf8_lossy(self.tail.make_contiguous()).into_owned()
    }
}

impl<R: Read> Read for Diagnostic<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.reader.read(buffer)?;
        let bytes = &buffer[count.saturating_sub(MAX_DIAGNOSTIC)..count];
        let overflow = (self.tail.len() + bytes.len()).saturating_sub(MAX_DIAGNOSTIC);
        self.tail.drain(..overflow);
        self.tail.extend(bytes);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    use super::*;

    #[test]
    fn publication_does_not_hold_the_cancellation_lock() {
        let cancel = Cancellation::default();
        cancel
            .before_publish(|| {
                assert!(cancel.0.try_lock().is_ok());
                Ok(())
            })
            .unwrap();
    }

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
            let waiting = scope.spawn(|| child.wait());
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
