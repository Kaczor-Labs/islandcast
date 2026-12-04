//! Media arguments, caption fallback, local speech orchestration, and output publication.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use tempfile::{NamedTempFile, TempDir, TempPath};
use thiserror::Error;
use url::Url;

use super::Cancellation;
use super::queue::{JobKind, Options, Outcome, Progress, Run};
use super::torrent::BondedPair;

const BASE: &[&str] = &["--ignore-config", "--no-playlist"];
const CHUNK_SECONDS: usize = 240;
const MEDIA_HOSTS: &[&str] = &[
    "vimeo.com",
    "twitch.tv",
    "tiktok.com",
    "dailymotion.com",
    "soundcloud.com",
    "podcasts.apple.com",
    "facebook.com",
    "rumble.com",
    "bitchute.com",
    "loom.com",
    "wistia.com",
    "instagram.com",
];

/// A command-line tool looked up on demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    YtDlp,
    Ffmpeg,
    Aria2,
    Firecrawl,
    Rsrc,
}

impl Tool {
    /// Returns the executable's name.
    pub fn executable(self) -> &'static str {
        match self {
            Self::YtDlp => "yt-dlp",
            Self::Ffmpeg => "ffmpeg",
            Self::Aria2 => "aria2c",
            Self::Firecrawl => "firecrawl-local",
            Self::Rsrc => "rsrc",
        }
    }

    /// Returns the installation guidance for a missing tool.
    pub fn install(self) -> &'static str {
        match self {
            Self::YtDlp => "brew install yt-dlp",
            Self::Ffmpeg => "brew install ffmpeg",
            Self::Aria2 => "brew install aria2",
            Self::Firecrawl => "cargo install firecrawl-local",
            Self::Rsrc => "uv tool install rsrc",
        }
    }
}

/// A tool invocation with a separate executable path and argument vector.
#[derive(Clone, Debug)]
pub struct Command {
    pub executable: PathBuf,
    pub args: Vec<OsString>,
}

impl Command {
    fn new(executable: PathBuf, arguments: &[&str]) -> Self {
        Self {
            executable,
            args: arguments.iter().map(OsString::from).collect(),
        }
    }

    fn extend(&mut self, arguments: &[&str]) {
        self.args.extend(arguments.iter().map(OsString::from));
    }
}

/// Process output used for diagnostics, output markers, and final status.
#[derive(Clone, Debug, Default)]
pub struct Output {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// A reason a media job stopped or failed.
#[derive(Debug, Error)]
pub enum Error {
    #[error("cancelled")]
    Cancelled,
    #[error("{0:?} not found. {1}")]
    Missing(Tool, &'static str),
    #[error("{0}")]
    Process(String),
    #[error("the media tool didn’t report an existing output inside Downloads")]
    Output,
    #[error("YouTube throttled the caption download. Try again later.")]
    Throttled,
    #[error("the downloaded audio could not be read")]
    Audio,
    #[error("Parakeet Ultra could not be prepared.")]
    Model,
    #[error("Dictation is in use.")]
    Busy,
    #[error("local speech recognition failed: {0}")]
    Speech(String),
    #[error("couldn’t access a download file: {0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Web(#[from] super::web::Error),
}

impl Error {
    /// Converts the error to the queue's terminal or held state.
    pub fn outcome(&self, kind: JobKind) -> Outcome {
        if matches!(self, Self::Cancelled) {
            return Outcome::Cancelled;
        }
        let distill_hold = matches!(self, Self::Model | Self::Busy | Self::Missing(..))
            || matches!(self, Self::Io(error) if matches!(error.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::StorageFull));
        let hold = (kind == JobKind::Transcript && matches!(self, Self::Model))
            || (kind == JobKind::Distill && distill_hold);
        let detail = match (self, kind) {
            (Self::Model, JobKind::Transcript) => {
                "Parakeet Ultra could not be prepared. Choose Download Transcript to retry."
                    .to_owned()
            }
            (Self::Model, JobKind::Distill) => {
                "Parakeet Ultra could not be prepared. Choose Run Distill to retry.".to_owned()
            }
            (Self::Busy, JobKind::Transcript) => {
                "Dictation is in use. Choose Download Transcript when it is free.".to_owned()
            }
            (Self::Busy, JobKind::Distill) => {
                "Dictation is in use. Run Distill again when it is free.".to_owned()
            }
            _ => self.to_string(),
        };
        if hold {
            Outcome::Hold(detail)
        } else {
            Outcome::Failed(detail)
        }
    }
}

/// System actions used by the download worker, with injectable time and speech.
pub trait System {
    /// Finds the first usable executable for a tool.
    fn find(&mut self, tool: Tool) -> Option<PathBuf>;
    /// Runs a command and sends stdout lines to an optional live progress callback.
    fn run(
        &mut self,
        command: &Command,
        cancellation: &Cancellation,
        line: &mut dyn FnMut(&str),
    ) -> Result<Output, Error>;
    /// Waits before a throttled caption retry.
    fn wait(&mut self, duration: Duration, cancellation: &Cancellation) -> Result<(), Error>;
    /// Returns the currently available Wi-Fi and USB iPhone pair.
    fn bonded_pair(&mut self) -> Option<BondedPair>;
    /// Checks the original pair is still up without picking a different one.
    fn pair_is_live(pair: &BondedPair) -> bool;
    /// Acquires the prepared local speech model for an entire set of chunks.
    fn begin_speech(&mut self, cancellation: &Cancellation) -> Result<(), Error>;
    /// Recognizes one chunk with the currently held model.
    fn recognize(&mut self, chunk: &Path, cancellation: &Cancellation) -> Result<String, Error>;
    /// Releases the local speech model after the last chunk or a failure.
    fn end_speech(&mut self);
    /// Reads a webpage, PDF or social thread as a normalized article.
    fn webpage(
        &mut self,
        link: &str,
        cancellation: &Cancellation,
    ) -> Result<super::web::Article, Error>;
    /// Returns the current local day in ISO date format.
    fn local_day(&self) -> String;
}

/// The filesystem destinations for a download worker.
#[derive(Clone, Debug)]
pub struct Directories {
    pub downloads: PathBuf,
    pub scratch: PathBuf,
}

/// The inputs a staged video, audio or webpage job needs from its queue owner.
#[derive(Clone, Copy, Debug)]
pub struct StagedRequest<'a> {
    pub kind: JobKind,
    pub source: &'a str,
    pub options: &'a Options,
}

impl StagedRequest<'_> {
    /// Writes a complete result into a private directory supplied by the host.
    ///
    /// # Errors
    /// Returns an error on cancellation, tool failure, or an unsupported job kind.
    pub fn stage(
        self,
        directory: &Path,
        system: &mut impl System,
        cancellation: &Cancellation,
        mut progress: impl FnMut(Progress),
    ) -> Result<PathBuf, Error> {
        check(cancellation)?;
        if super::queue::http_url(self.source).is_none() {
            return Err(super::web::Error::Address.into());
        }
        match self.kind {
            JobKind::Video | JobKind::Audio => {
                media(self, cancellation, system, directory, &mut progress)
            }
            JobKind::Webpage => webpage(self.source, directory, None, system, cancellation),
            _ => Err(Error::Output),
        }
    }
}

/// Executes one reserved job and translates its result to a queue outcome.
pub fn execute(
    run: &Run,
    dirs: &Directories,
    system: &mut impl System,
    mut progress: impl FnMut(Progress),
) -> Outcome {
    match download(run, dirs, system, &mut progress) {
        Ok(path) => Outcome::Saved(path),
        Err(error) => error.outcome(run.job.kind),
    }
}

fn download(
    run: &Run,
    dirs: &Directories,
    system: &mut impl System,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, Error> {
    check(&run.cancellation)?;
    let source = &run.job.source;
    let distill = run.job.kind == JobKind::Distill;
    let destination = if distill {
        dirs.downloads.join("Distill/Raw")
    } else {
        dirs.downloads.clone()
    };
    let folder = run.job.options.markdown_folder.as_deref();
    fs::create_dir_all(&destination)?;
    match run.job.kind {
        JobKind::Video | JobKind::Audio | JobKind::Webpage => StagedRequest {
            kind: run.job.kind,
            source,
            options: &run.job.options,
        }
        .stage(&destination, system, &run.cancellation, progress),
        JobKind::Distill if !is_media(source) => {
            webpage(source, &destination, folder, system, &run.cancellation)
        }
        JobKind::Transcript | JobKind::Distill => {
            fs::create_dir_all(&dirs.scratch)?;
            let workspace = TempDir::new_in(&dirs.scratch)?;
            let work = SpeechWork {
                workspace: workspace.path(),
                destination: &destination,
                note: folder,
            };
            if (!distill || youtube(source))
                && let Some((stem, text)) = captions(run, &work, system)?
            {
                return transcript(
                    &work,
                    source,
                    &stem,
                    &stem,
                    &text,
                    system,
                    &run.cancellation,
                );
            }
            speech(run, &work, system, progress)
        }
    }
}

fn webpage(
    source: &str,
    destination: &Path,
    note: Option<&Path>,
    system: &mut impl System,
    cancellation: &Cancellation,
) -> Result<PathBuf, Error> {
    let article = system.webpage(source, cancellation)?;
    check(cancellation)?;
    let name = article.filename();
    let markdown = article.markdown(source, &system.local_day());
    let path = publish(destination, &name, ".md", markdown.as_bytes())?;
    if let Some(note) = note.filter(|note| *note != destination) {
        check(cancellation)?;
        publish(note, &name, ".md", markdown.as_bytes())?;
    }
    Ok(path)
}

fn required(system: &mut impl System, tool: Tool) -> Result<PathBuf, Error> {
    system
        .find(tool)
        .ok_or(Error::Missing(tool, tool.install()))
}

fn check(cancellation: &Cancellation) -> Result<(), Error> {
    if cancellation.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn success(output: Output) -> Result<Output, Error> {
    if output.success {
        return Ok(output);
    }
    let message = output
        .stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or_else(
            || format!("tool exited with status {}", output.code.unwrap_or(-1)),
            str::to_owned,
        );
    Err(Error::Process(message))
}

fn common(executable: PathBuf, destination: &Path) -> Command {
    let mut command = Command::new(executable, BASE);
    command.extend(&["--newline", "--no-colors", "--no-simulate", "--paths"]);
    command.args.push(destination.into());
    command.extend(&["-o", "%(title)s [%(id)s].%(ext)s"]);
    command
}

fn media<S: System>(
    request: StagedRequest<'_>,
    cancellation: &Cancellation,
    system: &mut S,
    destination: &Path,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, Error> {
    let executable = required(system, Tool::YtDlp)?;
    let ffmpeg = required(system, Tool::Ffmpeg)?;
    let aria = request
        .options
        .fast
        .then(|| system.find(Tool::Aria2))
        .flatten();
    let pair = (aria.is_some() && request.options.bonding)
        .then(|| system.bonded_pair())
        .flatten();
    let selection: &[&str] = if request.kind == JobKind::Video {
        &[
            "--format-sort",
            "vcodec:h264,res,acodec:aac",
            "--merge-output-format",
            "mp4",
            "--remux-video",
            "mp4",
        ]
    } else {
        &["-x", "--audio-format", "mp3", "--audio-quality", "0"]
    };
    let command = |stage: &Path, aria: Option<&Path>, restart| {
        let mut command = common(executable.clone(), stage);
        command.extend(&["--ffmpeg-location"]);
        command.args.push(ffmpeg.as_os_str().into());
        if restart {
            command.extend(&["--no-continue"]);
        }
        command.extend(&["--no-quiet", "--progress", "--progress-template",
            "download:MEDIA_PROGRESS %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s",
            "--print", "after_move:MEDIA_FILE %(filepath)j"]);
        command.extend(selection);
        if let Some(aria) = aria {
            command.extend(&["--downloader"]);
            command.args.push(aria.into());
            let mut options = String::from("aria2c:-x 16 -s 16 -k 1M --file-allocation=none");
            if let Some(pair) = &pair {
                options.push(' ');
                options.push_str(&pair.argument());
            }
            command.extend(&["--downloader-args", &options]);
        }
        command.extend(&["--", request.source]);
        command
    };

    let destination = destination.canonicalize()?;
    let stage = || {
        tempfile::Builder::new()
            .prefix(".islandcast-media-")
            .tempdir_in(&destination)
    };
    let mut attempt = stage()?;
    let mut output = system.run(
        &command(attempt.path(), aria.as_deref(), false),
        cancellation,
        &mut |line| {
            if let Some(mut value) = media_progress(line) {
                value.bonded = pair.as_ref().is_some_and(S::pair_is_live);
                progress(value);
            }
        },
    )?;
    if aria.is_some() && !output.success && youtube(request.source) && output.stderr.contains("403")
    {
        progress(Progress::default());
        attempt = stage()?;
        output = system.run(
            &command(attempt.path(), None, true),
            cancellation,
            &mut |line| {
                if let Some(value) = media_progress(line) {
                    progress(value);
                }
            },
        )?;
    }
    check(cancellation)?;
    let stdout = success(output)?.stdout;
    let file = stdout
        .lines()
        .rev()
        .filter_map(|line| line.strip_prefix("MEDIA_FILE "))
        .filter_map(|marker| serde_json::from_str::<PathBuf>(marker).ok())
        .find_map(|file| {
            file.canonicalize()
                .ok()
                .filter(|file| file.starts_with(attempt.path()) && file.is_file())
        })
        .ok_or(Error::Output)?;
    let name = file.file_name().ok_or(Error::Output)?.to_owned();
    let staged = TempPath::try_from_path(file)?;
    Ok(persist_download(staged, &destination, &name)?)
}

/// Parses one yt-dlp progress marker, preferring actual byte totals.
pub fn media_progress(line: &str) -> Option<Progress> {
    let mut fields = line.strip_prefix("MEDIA_PROGRESS ")?.split_whitespace();
    let bytes = fields.next()?.parse().ok();
    let total = fields.next().and_then(|value| value.parse().ok());
    let estimate = fields.next().and_then(|value| value.parse().ok());
    Some(bytes.map_or_else(Progress::default, |bytes| {
        Progress::from_bytes(bytes, total, estimate)
    }))
}

struct SpeechWork<'a> {
    workspace: &'a Path,
    destination: &'a Path,
    note: Option<&'a Path>,
}

fn captions(
    run: &Run,
    work: &SpeechWork<'_>,
    system: &mut impl System,
) -> Result<Option<(String, String)>, Error> {
    let executable = required(system, Tool::YtDlp)?;
    let source = &run.job.source;
    let mut metadata = Command::new(executable.clone(), BASE);
    metadata.extend(&["--skip-download", "--print", "%(language)s", "--", source]);
    let language = success(system.run(&metadata, &run.cancellation, &mut |_| {})?)?.stdout;
    let language = language.trim();
    let language = (!language.is_empty() && language != "NA").then_some(language);
    let mut passes = Vec::new();
    if let Some(language) = language {
        passes.push((false, Some(language)));
    }
    passes.extend([(false, None), (true, language)]);
    for (index, (automatic, language)) in passes.into_iter().enumerate() {
        let folder = work.workspace.join(format!("captions-{index}"));
        fs::create_dir(&folder)?;
        let mut command = common(executable.clone(), &folder);
        let tracks = caption_tracks(automatic, language);
        command.extend(&[
            "--skip-download",
            if automatic {
                "--write-auto-subs"
            } else {
                "--write-subs"
            },
            "--sub-langs",
            &tracks,
            "--sleep-subtitles",
            "3",
            "--sub-format",
            "vtt/srt",
            "--",
            source,
        ]);
        let mut result = system.run(&command, &run.cancellation, &mut |_| {})?;
        let mut files = list_files(&folder, |file| extension(file, &["vtt", "srt"]))?;
        if files.is_empty() && result.stderr.contains("HTTP Error 429") {
            system.wait(Duration::from_secs(5), &run.cancellation)?;
            result = system.run(&command, &run.cancellation, &mut |_| {})?;
            files = list_files(&folder, |file| extension(file, &["vtt", "srt"]))?;
            if files.is_empty() && result.stderr.contains("HTTP Error 429") {
                return Err(Error::Throttled);
            }
        }
        check(&run.cancellation)?;
        if files.is_empty() {
            success(result)?;
        }
        for file in files {
            let text = super::captions::plain_text(
                &fs::read_to_string(&file)?,
                automatic,
                run.job.options.timestamps,
            );
            if !text.is_empty() {
                let name = file.with_extension("");
                let stem = name
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Transcript");
                return Ok(Some((stem.to_owned(), text)));
            }
        }
    }
    Ok(None)
}

/// Produces yt-dlp's ordered language preference for one caption pass.
pub fn caption_tracks(automatic: bool, language: Option<&str>) -> String {
    let Some(full) = language else {
        return if automatic {
            ".*-orig"
        } else {
            "all,-live_chat"
        }
        .into();
    };
    let base = full.split('-').next().unwrap_or(full);
    match (automatic, full == base) {
        (true, true) => format!("{base}-orig,{base}"),
        (true, false) => format!("{base}-orig,{base},{full}"),
        (false, true) => base.to_owned(),
        (false, false) => format!("{full},{base}"),
    }
}

#[derive(Deserialize)]
struct Metadata {
    title: Option<String>,
    fulltitle: Option<String>,
    id: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
}

fn speech(
    run: &Run,
    work: &SpeechWork<'_>,
    system: &mut impl System,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, Error> {
    let executable = required(system, Tool::YtDlp)?;
    let ffmpeg = required(system, Tool::Ffmpeg)?;
    let source = &run.job.source;
    let mut metadata = Command::new(executable.clone(), BASE);
    metadata.extend(&[
        "--skip-download",
        "--print",
        "%(.{id,title,fulltitle,channel,uploader})j",
        "--",
        source,
    ]);
    let facts = success(system.run(&metadata, &run.cancellation, &mut |_| {})?)?;
    let facts: Metadata = serde_json::from_str(facts.stdout.lines().next().unwrap_or(""))
        .map_err(|error| Error::Process(error.to_string()))?;
    let title = facts
        .title
        .or(facts.fulltitle)
        .or(facts.id)
        .ok_or(Error::Audio)?;
    let channel = facts.channel.or(facts.uploader).unwrap_or_default();

    let mut audio = Command::new(executable, BASE);
    audio.extend(&[
        "--no-mtime",
        "--no-progress",
        "-f",
        "bestaudio[ext=m4a]/bestaudio/best",
        "-o",
    ]);
    audio.args.push(work.workspace.join("audio.%(ext)s").into());
    audio.extend(&["--", source]);
    success(system.run(&audio, &run.cancellation, &mut |_| {})?)?;
    let files = list_files(work.workspace, |file| {
        file.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("audio."))
            && !extension(file, &["part", "ytdl", "json"])
    })?;
    let [file] = files.as_slice() else {
        return Err(Error::Audio);
    };

    let folder = work.workspace.join("chunks");
    fs::create_dir(&folder)?;
    let mut chunk = Command::new(
        ffmpeg,
        &["-nostdin", "-hide_banner", "-loglevel", "error", "-i"],
    );
    chunk.args.push(file.into());
    chunk.extend(&[
        "-map",
        "0:a:0",
        "-ac",
        "1",
        "-ar",
        "16000",
        "-c:a",
        "pcm_s16le",
        "-f",
        "segment",
        "-segment_time",
        &CHUNK_SECONDS.to_string(),
        "-reset_timestamps",
        "1",
    ]);
    chunk.args.push(folder.join("%06d.wav").into());
    success(system.run(&chunk, &run.cancellation, &mut |_| {})?).map_err(|_| Error::Audio)?;
    let chunks = list_files(&folder, |file| extension(file, &["wav"]))?;
    if chunks.is_empty() {
        return Err(Error::Audio);
    }
    system.begin_speech(&run.cancellation)?;
    let text = (|| {
        let mut lines = Vec::new();
        for (index, path) in chunks.iter().enumerate() {
            check(&run.cancellation)?;
            progress(Progress {
                fraction: Some(index as f64 / chunks.len() as f64),
                detail: Some(format!("Transcribing {} of {}", index + 1, chunks.len())),
                bonded: false,
            });
            let text = system.recognize(path, &run.cancellation)?;
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            if run.job.options.timestamps {
                let seconds = index * CHUNK_SECONDS;
                lines.push(format!(
                    "[{:02}:{:02}:{:02}] {text}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                ));
            } else {
                lines.push(text.to_owned());
            }
        }
        Ok::<_, Error>(if lines.is_empty() {
            "No speech was found.".into()
        } else {
            lines.join("\n") + "\n"
        })
    })();
    system.end_speech();
    let stem = [transcript_part(&channel), transcript_part(&title)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" - ");
    let stem = if stem.is_empty() { "Untitled" } else { &stem };
    transcript(
        work,
        source,
        stem,
        &title,
        &text?,
        system,
        &run.cancellation,
    )
}

fn transcript(
    work: &SpeechWork<'_>,
    source: &str,
    stem: &str,
    title: &str,
    text: &str,
    system: &impl System,
    cancellation: &Cancellation,
) -> Result<PathBuf, Error> {
    check(cancellation)?;
    let path = publish(work.destination, stem, ".txt", text.as_bytes())?;
    if let Some(note) = work.note {
        check(cancellation)?;
        let markdown = format!(
            "---\ntitle: {}\nsource: {}\nsaved: {}\n---\n\n{}\n",
            super::web::quote(title),
            super::web::quote(source),
            system.local_day(),
            text.trim()
        );
        publish(note, stem, ".md", markdown.as_bytes())?;
    }
    Ok(path)
}

fn list_files(folder: &Path, accept: impl Fn(&Path) -> bool) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file() && accept(&path) {
            files.push(path);
        }
    }
    files.sort_unstable();
    Ok(files)
}

fn extension(path: &Path, suffixes: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            suffixes
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(suffix))
        })
}

/// Reports whether Distill should try transcription instead of the webpage path.
pub fn is_media(source: &str) -> bool {
    let Ok(url) = Url::parse(source) else {
        return false;
    };
    let path = Path::new(url.path());
    extension(
        path,
        &[
            "mp3", "m4a", "wav", "aac", "flac", "ogg", "opus", "mp4", "mov", "m4v", "webm", "mkv",
        ],
    ) || youtube(source)
        || url
            .host_str()
            .is_some_and(|host| MEDIA_HOSTS.iter().any(|domain| host_matches(host, domain)))
}

fn youtube(source: &str) -> bool {
    Url::parse(source)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host_matches(host, "youtube.com") || host_matches(host, "youtu.be"))
        })
        .unwrap_or(false)
}

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// One part of a transcript's file name, cleaned as
/// Tinycast/Features/…/Downloads/Model/DistillTranscript.swift:38 does: `: ` becomes
/// ` - `, other unsafe characters `-`, at most 100 bytes.
fn transcript_part(value: &str) -> String {
    let replaced: String = value
        .replace(": ", " - ")
        .chars()
        .map(|c| {
            if c.is_control() || "/:\\<>\"|?*".contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let spaced = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let spaced = spaced.trim_matches(['.', ' ']);
    let limit = spaced.floor_char_boundary(spaced.len().min(100));
    spaced[..limit].trim_matches(['.', ' ']).to_owned()
}

pub(super) fn sanitize(value: &str, limit: usize) -> String {
    let clean: String = value
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let result = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let limit = result.floor_char_boundary(limit.min(result.len()));
    result[..limit].trim_matches([' ', '.']).to_owned()
}

/// Publishes staged bytes without replacing an existing name.
pub fn publish(folder: &Path, stem: &str, suffix: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    publish_from(folder, stem, suffix, |staged| staged.write_all(bytes))
}

/// Publishes a producer's output after it finishes successfully and the bytes are synced.
///
/// The caller owns the staging file. A producer backed by a worker must wait for its exit and
/// return an error if it failed, even if it received bytes first.
///
/// # Errors
///
/// Returns an error if the extension is unsupported, the producer fails, or publication fails.
pub fn publish_from(
    folder: &Path,
    stem: &str,
    suffix: &str,
    produce: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<PathBuf> {
    if !matches!(suffix, ".txt" | ".md") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported download extension",
        ));
    }
    let stem = sanitize(stem, 200);
    let stem = if stem.is_empty() { "Untitled" } else { &stem };
    let mut staged = NamedTempFile::new_in(folder)?;
    produce(staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    persist_download(
        staged.into_temp_path(),
        folder,
        OsStr::new(&format!("{stem}{suffix}")),
    )
}

fn persist_download(mut staged: TempPath, folder: &Path, name: &OsStr) -> io::Result<PathBuf> {
    let filename = Path::new(name);
    for index in 1..=10_000 {
        let path = if index == 1 {
            folder.join(filename)
        } else {
            let mut numbered = filename.file_stem().unwrap_or(name).to_owned();
            numbered.push(format!(" ({index})"));
            let mut path = folder.join(numbered);
            if let Some(extension) = filename.extension() {
                path.as_mut_os_string().push(".");
                path.as_mut_os_string().push(extension);
            }
            path
        };
        match staged.persist_noclobber(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => staged = error.path,
            Err(error) => return Err(error.error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no unused download filename",
    ))
}

#[cfg(all(test, feature = "storage"))]
mod tests {
    use super::*;
    use crate::downloads_extras::Store;
    use crate::downloads_extras::commands::Settings;
    use crate::downloads_extras::queue::{Queue, QueueKind};

    #[test]
    fn transcript_names_keep_colons_as_dashes() {
        for (part, expected) in [
            ("Part One: Intro", "Part One - Intro"),
            ("a/b?c", "a-b-c"),
            ("  ..dots..  ", "dots"),
        ] {
            assert_eq!(transcript_part(part), expected);
        }
    }

    struct Fake {
        aria: bool,
        blocked: bool,
        ready: bool,
        fail_media: bool,
        calls: Vec<Vec<OsString>>,
        waits: Vec<Duration>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                aria: false,
                blocked: false,
                ready: true,
                fail_media: false,
                calls: Vec::new(),
                waits: Vec::new(),
            }
        }
    }

    impl System for Fake {
        fn find(&mut self, tool: Tool) -> Option<PathBuf> {
            (tool != Tool::Aria2 || self.aria).then(|| PathBuf::from(tool.executable()))
        }
        fn run(
            &mut self,
            command: &Command,
            _cancel: &Cancellation,
            line: &mut dyn FnMut(&str),
        ) -> Result<Output, Error> {
            self.calls.push(command.args.clone());
            let has = |flag| command.args.iter().any(|arg| arg == flag);
            if has("--downloader") && self.blocked {
                line("MEDIA_PROGRESS 25 NA 100");
                return Ok(Output {
                    stderr: "HTTP Error 403".into(),
                    ..Output::default()
                });
            }
            if has("--progress-template") {
                let index = command
                    .args
                    .iter()
                    .position(|arg| arg == "--paths")
                    .unwrap();
                let folder = PathBuf::from(&command.args[index + 1]);
                if self.fail_media {
                    fs::write(folder.join("movie.mp4.part"), b"partial")?;
                    return Ok(Output::default());
                }
                let out = folder.join("movie.mp4");
                fs::write(&out, b"fixture")?;
                let marker = format!("MEDIA_FILE {}", serde_json::to_string(&out).unwrap());
                line("MEDIA_PROGRESS 25 50 100");
                line(&marker);
                return Ok(Output {
                    success: true,
                    stdout: marker,
                    ..Output::default()
                });
            }
            if has("%(language)s") {
                return Ok(Output {
                    success: true,
                    stdout: "en-US\n".into(),
                    ..Output::default()
                });
            }
            if self.blocked && has("--write-subs") {
                return Ok(Output {
                    success: true,
                    stderr: "HTTP Error 429".into(),
                    ..Output::default()
                });
            }
            if has("en-orig,en,en-US") && self.ready {
                let index = command
                    .args
                    .iter()
                    .position(|arg| arg == "--paths")
                    .unwrap();
                let path = PathBuf::from(&command.args[index + 1]);
                fs::write(
                    path.join("a.en.vtt"),
                    b"WEBVTT\n\n00:01.000 --> 00:02.000\n&copy; words",
                )?;
                return Ok(Output {
                    success: false,
                    code: Some(1),
                    ..Output::default()
                });
            }
            if has("%(.{id,title,fulltitle,channel,uploader})j") {
                return Ok(Output {
                    success: true,
                    stdout: r#"{"title":"Test","channel":"Channel"}"#.into(),
                    ..Output::default()
                });
            }
            if has("bestaudio[ext=m4a]/bestaudio/best") || has("-segment_time") {
                let filename = command
                    .args
                    .iter()
                    .find(|arg| {
                        arg.to_string_lossy().contains("%(")
                            || arg.to_string_lossy().ends_with("%06d.wav")
                    })
                    .unwrap();
                let path = PathBuf::from(
                    filename
                        .to_string_lossy()
                        .replace("%(ext)s", "m4a")
                        .replace("%06d", "000000"),
                );
                fs::write(path, b"fixture")?;
            }
            Ok(Output {
                success: true,
                ..Output::default()
            })
        }
        fn wait(&mut self, duration: Duration, _cancel: &Cancellation) -> Result<(), Error> {
            self.waits.push(duration);
            Ok(())
        }
        fn bonded_pair(&mut self) -> Option<BondedPair> {
            Some(BondedPair {
                wifi: "en0".into(),
                iphone: "en1".into(),
            })
        }
        fn pair_is_live(_pair: &BondedPair) -> bool {
            true
        }
        fn begin_speech(&mut self, _cancellation: &Cancellation) -> Result<(), Error> {
            Err(Error::Model)
        }
        fn recognize(
            &mut self,
            _chunk: &Path,
            _cancellation: &Cancellation,
        ) -> Result<String, Error> {
            panic!("the unprepared model reserves no speech worker")
        }
        fn end_speech(&mut self) {
            panic!("no model was acquired");
        }
        fn webpage(
            &mut self,
            _link: &str,
            _cancellation: &Cancellation,
        ) -> Result<super::super::web::Article, Error> {
            panic!("media job should not open a URL renderer")
        }
        fn local_day(&self) -> String {
            "2026-01-03".into()
        }
    }

    fn planned(
        kind: JobKind,
        source: &str,
        settings: &Settings,
    ) -> (TempDir, Directories, Queue, Run) {
        let temp = TempDir::new().unwrap();
        let dirs = Directories {
            downloads: temp.path().join("Downloads"),
            scratch: temp.path().join("work"),
        };
        let queue_kind = if kind == JobKind::Distill {
            QueueKind::Distill
        } else {
            QueueKind::Downloads
        };
        let mut store = Store::memory();
        let mut queue = Queue::open(&mut store, queue_kind, 0).unwrap();
        queue.enqueue(&mut store, kind, source, 0).unwrap();
        queue.release_distill(&mut store).unwrap();
        let run = queue.start(&mut store, settings).unwrap().remove(0);
        (temp, dirs, queue, run)
    }

    #[test]
    fn fast_youtube_403_restarts_natively_and_drops_the_interface_mark() {
        let settings = Settings {
            downloads: true,
            fast_downloads: true,
            bonding: true,
            ..Settings::default()
        };
        let (_temp, dirs, _queue, run) = planned(
            JobKind::Video,
            "https://youtube.com/watch?v=fixture",
            &settings,
        );
        let mut fake = Fake {
            aria: true,
            blocked: true,
            ..Fake::new()
        };
        let mut progress = Vec::new();
        let outcome = execute(&run, &dirs, &mut fake, |value| progress.push(value));
        assert!(matches!(outcome, Outcome::Saved(path) if path.ends_with("movie.mp4")));
        assert_eq!(fake.calls.len(), 2);
        let has = |call: usize, flag| fake.calls[call].iter().any(|arg| arg == flag);
        assert!(has(0, "--downloader") && !has(1, "--downloader"));
        assert!(has(1, "--no-continue") && has(1, "--ignore-config"));
        assert!(!has(0, "--cookies-from-browser"));
        assert!(progress[0].bonded);
        assert_eq!(progress[2].fraction, Some(0.5));
        assert!(!progress[2].bonded);
    }

    #[test]
    fn media_discards_failed_output_and_keeps_existing_files() {
        let settings = Settings {
            downloads: true,
            ..Settings::default()
        };
        let (_temp, dirs, _queue, run) =
            planned(JobKind::Video, "https://example.com/movie.mp4", &settings);
        fs::create_dir(&dirs.downloads).unwrap();
        let existing = dirs.downloads.join("movie.mp4");
        fs::write(&existing, b"existing").unwrap();
        let mut fake = Fake {
            fail_media: true,
            ..Fake::new()
        };

        assert!(matches!(
            execute(&run, &dirs, &mut fake, |_| {}),
            Outcome::Failed(_)
        ));
        assert_eq!(fs::read_dir(&dirs.downloads).unwrap().count(), 1);

        fake.fail_media = false;
        let Outcome::Saved(path) = execute(&run, &dirs, &mut fake, |_| {}) else {
            panic!("the fixture download should succeed");
        };
        assert_eq!(
            path,
            dirs.downloads.join("movie (2).mp4").canonicalize().unwrap()
        );
        assert_eq!(fs::read(path).unwrap(), b"fixture");
        assert_eq!(fs::read(existing).unwrap(), b"existing");
        assert_eq!(fs::read_dir(&dirs.downloads).unwrap().count(), 2);
    }

    #[test]
    fn caption_order_throttling_and_model_holds_are_deterministic() {
        let settings = Settings {
            downloads: true,
            ..Settings::default()
        };
        let (_temp, dirs, _queue, run) = planned(
            JobKind::Transcript,
            "https://youtube.com/watch?v=fixture",
            &settings,
        );
        let mut fake = Fake::new();
        let outcome = execute(&run, &dirs, &mut fake, |_| {});
        let Outcome::Saved(path) = outcome else {
            panic!("expected usable captions: {outcome:?}");
        };
        assert_eq!(fs::read_to_string(path).unwrap(), "© words");
        assert_eq!(fake.calls.len(), 4);
        assert!(fake.calls[1].iter().any(|arg| arg == "en-US,en"));
        assert!(fake.calls[2].iter().any(|arg| arg == "all,-live_chat"));
        assert!(fake.calls[3].iter().any(|arg| arg == "en-orig,en,en-US"));
        assert!(fs::read_dir(&dirs.scratch).unwrap().next().is_none());

        let mut fake = Fake {
            blocked: true,
            ..Fake::new()
        };
        assert_eq!(
            execute(&run, &dirs, &mut fake, |_| {}),
            Outcome::Failed(Error::Throttled.to_string())
        );
        assert_eq!(fake.waits, [Duration::from_secs(5)]);

        let mut fake = Fake {
            ready: false,
            ..Fake::new()
        };
        assert_eq!(
            execute(&run, &dirs, &mut fake, |_| {}),
            Outcome::Hold(
                "Parakeet Ultra could not be prepared. Choose Download Transcript to retry.".into()
            )
        );
        assert!(fs::read_dir(&dirs.scratch).unwrap().next().is_none());
    }

    #[test]
    fn stages_output_and_never_replaces_existing_bytes() {
        let folder = TempDir::new().unwrap();
        let first = publish(folder.path(), "a/b", ".md", b"first").unwrap();
        let second = publish(folder.path(), "a/b", ".md", b"second").unwrap();
        assert_eq!(first.file_name().unwrap(), "a b.md");
        assert_eq!(second.file_name().unwrap(), "a b (2).md");
        assert_eq!(fs::read(first).unwrap(), b"first");
        assert_eq!(fs::read(second).unwrap(), b"second");
    }

    #[test]
    fn worker_exit_during_publish_preserves_existing_output() {
        let folder = TempDir::new().unwrap();
        let existing = folder.path().join("Report.md");
        fs::write(&existing, b"previous report").unwrap();
        let interrupted = publish_from(folder.path(), "Report", ".md", |staged| {
            staged.write_all(b"partial worker output")?;
            assert_eq!(fs::read(&existing).unwrap(), b"previous report");
            assert!(!folder.path().join("Report (2).md").exists());
            Err(io::ErrorKind::BrokenPipe.into())
        });
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(fs::read(&existing).unwrap(), b"previous report");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);

        let retry = publish(folder.path(), "Report", ".md", b"complete report").unwrap();
        assert_eq!(retry, folder.path().join("Report (2).md"));
        assert_eq!(fs::read(retry).unwrap(), b"complete report");
        assert_eq!(fs::read(existing).unwrap(), b"previous report");
    }
}
