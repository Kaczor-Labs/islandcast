//! Cancellable media tool and local speech workers for the macOS backend.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::media::{self, Error, Output, System, Tool};
use islandcast_core::downloads_extras::queue::Progress;
use islandcast_core::downloads_extras::torrent::BondedPair;
use islandcast_core::downloads_extras::web::Article;

use super::{find_tool, process, torrents, web};

/// A shared local engine used by Dictation, Distill and transcript fallback.
pub trait Speech {
    /// Resolves an executable for this download environment.
    fn find(&self, tool: Tool) -> Option<PathBuf> {
        find_tool(tool)
    }

    /// Reserves the engine and makes the chosen local model ready.
    fn acquire(&mut self, cancellation: &Cancellation) -> Result<(), Error>;
    /// Recognizes one mono 16 kHz WAV chunk locally.
    fn recognize(&mut self, chunk: &Path, cancellation: &Cancellation) -> Result<String, Error>;
    /// Returns the engine to Dictation and other callers.
    fn release(&mut self);
}

/// The macOS download worker paired with the app's local speech provider.
#[derive(Debug)]
pub struct Downloads<S> {
    pub speech: S,
}

impl<S: Speech> System for Downloads<S> {
    fn find(&mut self, tool: Tool) -> Option<PathBuf> {
        self.speech.find(tool)
    }

    fn run(
        &mut self,
        command: &media::Command,
        cancellation: &Cancellation,
        line: &mut dyn FnMut(&str),
    ) -> Result<Output, Error> {
        let result = process::run(
            super::tool_command(&command.executable).args(&command.args),
            Duration::MAX,
            cancellation,
            process::Capture::Tail(2 * 1024 * 1024),
            line,
        );
        let status = result.status.map_err(process_error)?;
        Ok(Output {
            success: status.success(),
            code: status.code(),
            stdout: String::from_utf8_lossy(&result.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&result.stderr).into_owned(),
        })
    }

    fn wait(&mut self, duration: Duration, cancellation: &Cancellation) -> Result<(), Error> {
        process::wait(duration, cancellation).map_err(process_error)
    }

    fn bonded_pair(&mut self) -> Option<BondedPair> {
        torrents::with_interfaces(BondedPair::select)
    }
    fn pair_is_live(pair: &BondedPair) -> bool {
        torrents::with_interfaces(|interfaces| pair.is_live(interfaces))
    }
    fn begin_speech(&mut self, cancellation: &Cancellation) -> Result<(), Error> {
        self.speech.acquire(cancellation)
    }
    fn recognize(&mut self, chunk: &Path, cancellation: &Cancellation) -> Result<String, Error> {
        self.speech.recognize(chunk, cancellation)
    }
    fn end_speech(&mut self) {
        self.speech.release();
    }
    fn webpage(&mut self, link: &str, cancellation: &Cancellation) -> Result<Article, Error> {
        web::article(link, cancellation, |tool| self.speech.find(tool)).map_err(web::Error::article)
    }
    fn local_day(&self) -> String {
        local_day().unwrap_or_default()
    }
}

fn process_error(error: process::Error) -> Error {
    match error {
        process::Error::Cancelled => Error::Cancelled,
        process::Error::Io(error) => Error::Io(error),
        error => Error::Process(error.to_string()),
    }
}

fn local_day() -> Option<String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let timestamp = libc::time_t::try_from(now.as_secs()).ok()?;
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r receives a valid timestamp and writes the caller-provided struct on success.
    if unsafe { libc::localtime_r(&timestamp, local.as_mut_ptr()) }.is_null() {
        return None;
    }
    // SAFETY: successful localtime_r has initialized all fields in the tm struct.
    let local = unsafe { local.assume_init() };
    Some(format!(
        "{:04}-{:02}-{:02}",
        local.tm_year + 1900,
        local.tm_mon + 1,
        local.tm_mday
    ))
}

/// Executes a video, audio, or offscreen webpage job in a host-owned staging directory.
pub fn stage_in_worker(
    request: media::StagedRequest<'_>,
    directory: &Path,
    tools: &BTreeMap<String, PathBuf>,
    cancellation: &Cancellation,
    progress: impl FnMut(Progress),
) -> Result<PathBuf, Error> {
    request.stage(
        directory,
        &mut Downloads {
            speech: WorkerTools(tools),
        },
        cancellation,
        progress,
    )
}

struct WorkerTools<'a>(&'a BTreeMap<String, PathBuf>);

impl Speech for WorkerTools<'_> {
    fn find(&self, tool: Tool) -> Option<PathBuf> {
        self.0
            .get(tool.executable())
            .cloned()
            .or_else(|| find_tool(tool))
    }

    fn acquire(&mut self, _: &Cancellation) -> Result<(), Error> {
        Err(Error::Model)
    }

    fn recognize(&mut self, _: &Path, _: &Cancellation) -> Result<String, Error> {
        Err(Error::Model)
    }

    fn release(&mut self) {}
}
