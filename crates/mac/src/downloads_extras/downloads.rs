//! Cancellable media tool and local speech workers for the macOS backend.

use std::path::{Path, PathBuf};
use std::time::Duration;

use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::media::{self, Error, Output, System, Tool};
use islandcast_core::downloads_extras::torrent::BondedPair;
use islandcast_core::downloads_extras::web::Article;

use super::{find_tool, process, torrents, web};

/// A shared local engine used by Dictation, Distill and transcript fallback.
pub trait Speech {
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
        find_tool(tool)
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
        BondedPair::select(&torrents::interfaces())
    }
    fn pair_is_live(pair: &BondedPair) -> bool {
        pair.is_live(&torrents::interfaces())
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
        web::article(link, cancellation).map_err(web::Error::article)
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

/// A local Parakeet TDT executable and its prepared model files.
#[derive(Clone, Debug)]
pub struct ParakeetFiles {
    pub executable: PathBuf,
    pub tokens: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
}

static SPEECH_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A worker for a prepared offline Parakeet transducer model.
#[derive(Debug)]
pub struct Parakeet {
    files: ParakeetFiles,
    acquired: bool,
}

impl Parakeet {
    /// Creates a worker with explicit paths so speech runs use the configured local model.
    pub fn new(files: ParakeetFiles) -> Self {
        Self {
            files,
            acquired: false,
        }
    }
}

impl Speech for Parakeet {
    fn acquire(&mut self, cancellation: &Cancellation) -> Result<(), Error> {
        use std::sync::atomic::Ordering;
        if cancellation.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if !self.files.executable.is_absolute()
            || !super::executable(&self.files.executable)
            || [
                &self.files.tokens,
                &self.files.encoder,
                &self.files.decoder,
                &self.files.joiner,
            ]
            .iter()
            .any(|file| !file.is_absolute() || !file.is_file())
        {
            return Err(Error::Model);
        }
        SPEECH_BUSY
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| Error::Busy)?;
        self.acquired = true;
        Ok(())
    }

    fn recognize(&mut self, chunk: &Path, cancellation: &Cancellation) -> Result<String, Error> {
        if !self.acquired {
            return Err(Error::Model);
        }
        let mut command = super::tool_command(&self.files.executable);
        command.arg("--model-type=nemo_transducer");
        for (flag, path) in [
            ("--tokens=", &self.files.tokens),
            ("--encoder=", &self.files.encoder),
            ("--decoder=", &self.files.decoder),
            ("--joiner=", &self.files.joiner),
        ] {
            let mut argument = std::ffi::OsString::from(flag);
            argument.push(path);
            command.arg(argument);
        }
        command.arg(chunk);
        let result = process::run(
            &mut command,
            Duration::MAX,
            cancellation,
            process::Capture::Tail(1024 * 1024),
            |_| {},
        );
        if !result.status.map_err(process_error)?.success() {
            return Err(Error::Speech(
                String::from_utf8_lossy(&result.stderr)
                    .lines()
                    .rfind(|line| !line.trim().is_empty())
                    .unwrap_or("the recognition tool failed")
                    .to_owned(),
            ));
        }
        for output in [&result.stdout, &result.stderr] {
            for line in String::from_utf8_lossy(output).lines().rev() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim())
                    && let Some(text) = value["text"].as_str()
                {
                    return Ok(text.to_owned());
                }
            }
        }
        Err(Error::Speech(
            "the recognition tool returned no result".into(),
        ))
    }

    fn release(&mut self) {
        if std::mem::take(&mut self.acquired) {
            SPEECH_BUSY.store(false, std::sync::atomic::Ordering::Release);
        }
    }
}

impl Drop for Parakeet {
    fn drop(&mut self) {
        self.release();
    }
}
