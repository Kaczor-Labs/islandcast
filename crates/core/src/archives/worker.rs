// Ported from Tinycast, Archives/Model/{ArchiveCommandLine,ArchivePassword}.swift and
// Archives/Service/{ArchiveExtractor,ArchiveCompressor}.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later. Compression also derives from
// Vorssaint Utils, Sources/Vorssaint/Services/Notch/NotchFileToolsSupport.swift,
// faada18, GPL-3.0-or-later. Copyright (C) 2026 Vorssaint.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::listing;
use super::placement::{self, MoveItem};
use super::process::{self, Cancellation, ResultText};
use super::{CompressionPlan, Engine, Error, Format, Job, Route, name, zip_names};

type Locate = fn(&str) -> Option<PathBuf>;
type ListingCommand = Option<(PathBuf, &'static str)>;

#[derive(Clone, Copy, Debug)]
pub struct Tools<'a> {
    locate: Locate,
    overrides: Option<&'a BTreeMap<String, PathBuf>>,
    copy: MoveItem,
    fallback_move: MoveItem,
    pub(super) run: fn(Command, &Cancellation) -> Result<ResultText, Error>,
}

impl<'a> Tools<'a> {
    pub fn new(locate: Locate, copy: MoveItem, fallback_move: MoveItem) -> Self {
        Self {
            locate,
            overrides: None,
            copy,
            fallback_move,
            run: process::run,
        }
    }

    /// Uses explicit tool paths supplied by the host in preference to normal discovery.
    pub fn with_overrides(mut self, paths: &'a BTreeMap<String, PathBuf>) -> Self {
        self.overrides = Some(paths);
        self
    }

    fn locate(self, name: &str) -> Option<PathBuf> {
        self.overrides
            .and_then(|paths| paths.get(name).cloned())
            .or_else(|| (self.locate)(name))
    }

    pub fn compress(self, plan: &CompressionPlan, cancel: &Cancellation) -> Result<PathBuf, Error> {
        let tool = match plan.format {
            Format::Zip => self.find("ditto", "")?,
            Format::SevenZip => self
                .locate("7zz")
                .or_else(|| self.locate("7z"))
                .ok_or(Error::MissingTool("7zz", "brew install sevenzip"))?,
            Format::TarZstd => self.find("bsdtar", "brew install libarchive")?,
        };
        let work = tempfile::Builder::new()
            .prefix(".islandcast-compress-")
            .tempdir_in(&plan.folder)
            .map_err(|error| match error.kind() {
                io::ErrorKind::PermissionDenied => Error::NotWritable(name(&plan.folder)),
                _ => error.into(),
            })?;
        let staged = work
            .path()
            .join(format!("Output.{}", plan.format.extension()));
        let mut command = Command::new(tool);
        match plan.format {
            Format::Zip => {
                command.args(["-c", "-k", "--sequesterRsrc"]);
                if plan.zip_copies {
                    let copies = work.path().join("Items");
                    fs::create_dir(&copies)?;
                    for input in &plan.inputs {
                        cancel.check()?;
                        (self.copy)(
                            input,
                            &copies.join(input.file_name().ok_or(Error::EmptySelection)?),
                        )?;
                    }
                    command.arg(copies);
                } else {
                    if plan.keep_parent {
                        command.arg("--keepParent");
                    }
                    command.arg(&plan.inputs[0]);
                }
                command.arg(&staged);
            }
            Format::SevenZip => {
                command
                    .args(["a", "-t7z", "-mx=9", "-snl", "-spd", "-bd", "-y", "--"])
                    .arg(&staged)
                    .args(&plan.inputs);
            }
            Format::TarZstd => {
                let zstd = self.find("zstd", "brew install zstd")?;
                let program = zstd
                    .to_string_lossy()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"");
                command
                    .args(["--use-compress-program", &format!("\"{program}\""), "-cf"])
                    .arg(&staged)
                    .arg("-C")
                    .arg(&plan.folder);
                for input in &plan.inputs {
                    command
                        .arg(Path::new(".").join(input.file_name().ok_or(Error::EmptySelection)?));
                }
            }
        }
        let result = (self.run)(command, cancel)?;
        cancel.check()?;
        if result.status != 0 {
            return Err(Error::Tool(result.detail("Compression failed.")));
        }
        cancel.before_publish(|| {
            plan.publish(&staged, placement::exclusive)
                .or_else(|error| {
                    if unsupported(&error) {
                        plan.publish(&staged, self.fallback_move)
                    } else {
                        Err(error)
                    }
                })
                .map_err(Into::into)
        })
    }

    pub fn extract(
        self,
        job: &Job,
        resume: Option<&Job>,
        cancel: &Cancellation,
        ask: impl FnMut(Question) -> Option<String>,
    ) -> ExtractionEnd {
        let staging = resume.unwrap_or(job).staging();
        let owns_staging = staging
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir());
        let mut extraction = Extraction {
            cancel,
            ask,
            staging,
            in_place: job.in_place && resume.is_none(),
            resuming: resume.is_some(),
            owns_staging,
            engine: None,
        };
        let result = self.extract_inner(job, &mut extraction);
        let mut end = ExtractionEnd {
            result,
            salvaged: None,
            stopped_size: None,
            in_place: extraction.in_place,
        };
        if end.result.is_ok() {
            let _ = fs::remove_dir_all(&extraction.staging);
            return end;
        }
        if !extraction.owns_staging || matches!(end.result, Err(Error::Elsewhere | Error::Moved)) {
            if extraction.owns_staging && !extraction.resuming {
                let _ = fs::remove_dir(&extraction.staging);
            }
            return end;
        }
        if extraction.resuming {
            return end;
        }
        if let Some(route) = Route::for_path(&job.archive)
            && extraction.engine == Some(Engine::HatchZip)
        {
            let restored = self.locate("hatchzip").is_some_and(|tool| {
                self.hatchzip(
                    &tool,
                    "restore",
                    &job.archive,
                    &extraction.staging,
                    &[],
                    None,
                    &cancel.fresh(),
                )
                .is_ok_and(|result| result.status == 0)
            });
            if !extraction.in_place && !restored && job.side_file().is_file() {
                end.stopped_size = fs::metadata(&job.archive).ok().map(|file| file.len());
                if end.stopped_size.is_some() {
                    return end;
                }
            }
            if extraction.in_place {
                match self.place(&extraction.staging, &job.archive, &route.stem) {
                    Ok(path) => end.salvaged = path,
                    // The data may now exist only in staging. Keep it for manual recovery.
                    Err(error) => {
                        end.result = Err(Error::Tool(format!(
                            "Could not place the extracted files in Finder. They are in {}. {error}",
                            extraction.staging.display()
                        )));
                        return end;
                    }
                }
            }
        }
        let _ = fs::remove_dir_all(&extraction.staging);
        end
    }

    fn extract_inner(
        self,
        job: &Job,
        work: &mut Extraction<'_, impl FnMut(Question) -> Option<String>>,
    ) -> Result<Option<PathBuf>, Error> {
        let archive = &job.archive;
        let mut route = Route::for_path(archive).ok_or_else(|| Error::NotArchive(job.name()))?;
        work.engine = Some(route.engine);
        let archive_info = fs::metadata(archive)?;
        if !archive_info.is_file() {
            return Err(Error::NotArchive(job.name()));
        }
        let zipped = job.name().to_ascii_lowercase().ends_with(".zip");
        if zipped && self.locate("unar").is_some() && zip_names::has_legacy_names(archive) {
            route.engine = Engine::Unar;
        }
        work.engine = Some(route.engine);
        work.in_place &= route.engine == Engine::HatchZip;
        let size = archive_info.len();
        let (extractor, lister) = self.engine_tools(route.engine)?;
        let mut password = None;
        let mut attempts = 0;
        if let Some((tool, arg)) = lister {
            loop {
                let mut command = Command::new(tool.clone());
                command.arg(arg).arg(archive);
                if route.engine == Engine::HatchZip {
                    set_password(&mut command, password.as_deref());
                }
                let (result, validated) = process::list(command, work.cancel, route.engine, size)?;
                if route.engine == Engine::HatchZip && result.status == 5 {
                    password = work.password(&mut attempts)?;
                    continue;
                }
                check_result(route.engine, &result)?;
                validated?;
                break;
            }
        }

        // The tools reopen the archive by path, so it must still be the file whose listing passed.
        unchanged(archive, &archive_info)?;
        // Only a journal-owned directory is eligible for resuming HatchZip. Other engines
        // restart in clean staging, and cannot consume the original archive.
        work.cancel.check()?;
        if work
            .staging
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir())
            && route.engine != Engine::HatchZip
        {
            fs::remove_dir_all(&work.staging)?;
        }
        if !work.staging.exists() {
            DirBuilder::new().mode(0o700).create(&work.staging)?;
        } else if !work.staging.symlink_metadata()?.is_dir() {
            return Err(Error::Moved);
        }
        work.owns_staging = true;

        // A password the listing proved is not asked for again when extraction refuses it.
        let mut asking_at_extract = false;
        loop {
            work.cancel.check()?;
            // A question can wait on the user, so check before every run of the tool.
            unchanged(archive, &archive_info)?;
            let keep_only = work.resuming || (password.is_some() && !zipped);
            if work.in_place && keep_only {
                work.in_place = false;
                (work.ask)(Question::InPlaceChanged(false));
                work.cancel.check()?;
            }
            let result = match route.engine {
                Engine::HatchZip => {
                    let mode = if work.in_place {
                        "-y"
                    } else {
                        "--keep-archive"
                    };
                    self.hatchzip(
                        &extractor,
                        "extract",
                        archive,
                        &work.staging,
                        &["-q", mode],
                        password.as_deref(),
                        work.cancel,
                    )?
                }
                Engine::Bsdtar => {
                    let mut command = Command::new(&extractor);
                    command.arg("-xf").arg(archive).arg("-C").arg(&work.staging);
                    (self.run)(command, work.cancel)?
                }
                Engine::Unar => {
                    let mut command = Command::new(&extractor);
                    command
                        .arg("-o")
                        .arg(&work.staging)
                        .args(["-D", "-q"])
                        .arg(archive);
                    (self.run)(command, work.cancel)?
                }
                _ => {
                    if matches!(route.stem.as_str(), "." | "..") {
                        return Err(Error::NotArchive(job.name()));
                    }
                    let mut command = Command::new("/bin/sh");
                    command
                        .args(["-c", r#"ulimit -f "$3" && exec "$0" -dc "$1" > "$2""#])
                        .arg(&extractor)
                        .arg(archive)
                        .arg(work.staging.join(&route.stem))
                        .arg(listing::output_blocks(size).to_string());
                    (self.run)(command, work.cancel)?
                }
            };
            work.cancel.check()?;
            match (route.engine, result.status) {
                (Engine::HatchZip, 5) if password.is_none() || asking_at_extract => {
                    asking_at_extract = true;
                    password = work.password(&mut attempts)?;
                }
                (Engine::HatchZip, 3) if !work.in_place && !keep_only => {
                    let plan = self.hatchzip(
                        &extractor,
                        "check",
                        archive,
                        &work.staging,
                        &[],
                        password.as_deref(),
                        work.cancel,
                    )?;
                    let accepted = (work.ask)(Question::InPlace(plan.output)).is_some();
                    work.cancel.check()?;
                    if !accepted {
                        return check_result(route.engine, &result).map(|_| None);
                    }
                    let saved = (work.ask)(Question::InPlaceChanged(true)).is_some();
                    work.cancel.check()?;
                    if !saved {
                        return Err(Error::Tool("Could not save the extraction queue.".into()));
                    }
                    work.in_place = true;
                }
                _ => {
                    check_result(route.engine, &result)?;
                    break;
                }
            }
        }
        // In place, the tool consumes the archive, so only the check before extracting applies.
        if !work.in_place {
            unchanged(archive, &archive_info)?;
        }

        work.cancel.before_publish(|| {
            self.place(&work.staging, archive, &route.stem)
                .map_err(Into::into)
        })
    }

    fn place(self, staging: &Path, archive: &Path, stem: &str) -> io::Result<Option<PathBuf>> {
        let folder = archive.parent().ok_or(io::ErrorKind::InvalidInput)?;
        placement::place(staging, folder, stem, placement::exclusive).or_else(|error| {
            if unsupported(&error) {
                placement::place(staging, folder, stem, self.fallback_move)
            } else {
                Err(error)
            }
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The tool's three operations share this argument layout"
    )]
    fn hatchzip(
        self,
        tool: &Path,
        operation: &str,
        archive: &Path,
        staging: &Path,
        flags: &[&str],
        password: Option<&str>,
        cancel: &Cancellation,
    ) -> Result<ResultText, Error> {
        let mut command = Command::new(tool);
        command
            .arg(operation)
            .arg(archive)
            .arg("-o")
            .arg(staging)
            .args(flags);
        set_password(&mut command, password);
        (self.run)(command, cancel)
    }

    fn find(self, tool: &'static str, install: &'static str) -> Result<PathBuf, Error> {
        self.locate(tool).ok_or(Error::MissingTool(tool, install))
    }

    fn engine_tools(self, engine: Engine) -> Result<(PathBuf, ListingCommand), Error> {
        let (tool, install, argument) = match engine {
            Engine::HatchZip => (
                "hatchzip",
                "brew install xevrion/tap/hatchzip",
                Some("list"),
            ),
            Engine::Bsdtar => ("bsdtar", "brew install libarchive", Some("-tvf")),
            Engine::Unar => ("unar", "brew install unar", Some("-j")),
            Engine::Gzip => ("gzip", "brew install gzip", None),
            Engine::Bzip2 => ("bzip2", "brew install bzip2", None),
            Engine::Xz => ("xz", "brew install xz", None),
            Engine::Zstd => ("zstd", "brew install zstd", None),
        };
        let extractor = self.find(tool, install)?;
        let lister = if engine == Engine::Unar {
            self.find("lsar", install)?
        } else {
            extractor.clone()
        };
        Ok((extractor, argument.map(|argument| (lister, argument))))
    }
}

fn set_password(command: &mut Command, password: Option<&str>) {
    if let Some(password) = password {
        command.env("HATCHZIP_PASSWORD", password);
    } else {
        command.env_remove("HATCHZIP_PASSWORD");
    }
}

fn check_result(engine: Engine, result: &ResultText) -> Result<(), Error> {
    let error = match (engine, result.status) {
        (_, 0) => return Ok(()),
        (Engine::HatchZip, 130) => Error::Cancelled,
        (Engine::HatchZip, 3) => Error::Tool(result.detail("Not enough free space.")),
        (Engine::HatchZip, 4) => Error::Tool(result.detail("The archive is damaged.")),
        (Engine::HatchZip, 5) => Error::Password,
        (Engine::HatchZip, 1) if result.errors.contains(".hatchzip does not belong to ") => {
            Error::Moved
        }
        (Engine::HatchZip, 1) if result.errors.contains("already partially extracted to ") => {
            Error::Elsewhere
        }
        _ => Error::Tool(result.detail("Extraction failed.")),
    };
    Err(error)
}

/// Refuses an archive replaced or rewritten since `checked` was read, as sync can do.
fn unchanged(archive: &Path, checked: &fs::Metadata) -> Result<(), Error> {
    let identity = |file: &fs::Metadata| {
        (
            file.dev(),
            file.ino(),
            file.len(),
            file.mtime(),
            file.mtime_nsec(),
        )
    };
    match fs::metadata(archive) {
        Ok(now) if identity(&now) == identity(checked) => Ok(()),
        _ => Err(Error::Unsafe(
            "the archive changed while it was being extracted.".into(),
        )),
    }
}

fn unsupported(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
    )
}

#[derive(Debug, serde::Serialize)]
#[serde(tag = "question", content = "detail", rename_all = "snake_case")]
pub enum Question {
    Password { wrong: bool },
    InPlace(String),
    InPlaceChanged(bool),
}

struct Extraction<'a, Ask> {
    cancel: &'a Cancellation,
    ask: Ask,
    staging: PathBuf,
    in_place: bool,
    resuming: bool,
    owns_staging: bool,
    engine: Option<Engine>,
}

impl<Ask: FnMut(Question) -> Option<String>> Extraction<'_, Ask> {
    fn password(&mut self, attempts: &mut usize) -> Result<Option<String>, Error> {
        if *attempts == 3 {
            return Err(Error::Password);
        }
        let wrong = *attempts != 0;
        *attempts += 1;
        let answer = (self.ask)(Question::Password { wrong }).ok_or(Error::Cancelled)?;
        self.cancel.check()?;
        Ok(Some(answer))
    }
}

#[derive(Debug)]
pub struct ExtractionEnd {
    pub result: Result<Option<PathBuf>, Error>,
    pub salvaged: Option<PathBuf>,
    pub stopped_size: Option<u64>,
    pub in_place: bool,
}
