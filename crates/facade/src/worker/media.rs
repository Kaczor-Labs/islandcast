use std::ffi::{CString, c_char};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use core_rules::capture::{Image, Trim, pending_recording_owner};
use core_rules::worker::StagedFile;
use serde::Deserialize;

use super::serve::Control;

pub(crate) const PREFIX: &[u8] = b"media:1\n";

pub(crate) type MovieCodec =
    extern "C" fn(source: *const c_char, output: *const c_char, start: f64, end: f64) -> i32;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Still {
        source: PathBuf,
        destination: PathBuf,
        staging: Option<PathBuf>,
        width: u32,
        height: u32,
        scale: f64,
    },
    Movie {
        source: PathBuf,
        destination: PathBuf,
        staging: Option<PathBuf>,
        range: Option<Range>,
        recover: bool,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Range {
    duration: f64,
    start: f64,
    end: f64,
}

pub(super) fn run(
    bytes: &[u8],
    control: &Control,
    codec: Option<MovieCodec>,
) -> io::Result<Vec<u8>> {
    match serde_json::from_slice(bytes)
        .map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?
    {
        Request::Still {
            source,
            destination,
            staging,
            width,
            height,
            scale,
        } => {
            check_path(&destination)?;
            let image = read_image(&source, width, height, scale)?;
            let mut stage = stage(&destination, staging.as_deref())?;
            image
                .write_png(Cancellable {
                    write: &mut stage,
                    control,
                })
                .map_err(io::Error::other)?;
            publish(stage, control)
        }
        Request::Movie {
            source,
            destination,
            staging,
            range,
            recover,
        } => {
            check_path(&destination)?;
            let file = open_source(&source)?;
            if recover {
                let owner = pending_recording_owner(&source)
                    .and_then(rustix::process::Pid::from_raw)
                    .ok_or_else(|| invalid("invalid pending movie name"))?;
                if rustix::process::test_kill_process(owner) != Err(rustix::io::Errno::SRCH) {
                    return Err(io::Error::other("pending movie is in use"));
                }
                file.try_lock().map_err(io::Error::from)?;
            }
            let container = destination.extension().and_then(|ext| ext.to_str());
            let Some(container @ ("mov" | "mp4")) = container else {
                return Err(invalid("expected mov or mp4"));
            };
            let range = range.map(checked_trim).transpose()?;
            let result = if !recover
                && range.is_none_or(Trim::is_whole)
                && source.extension() == destination.extension()
            {
                let mut stage = stage(&destination, staging.as_deref())?;
                io::copy(
                    &mut &file,
                    &mut Cancellable {
                        write: &mut stage,
                        control,
                    },
                )?;
                publish(stage, control)?
            } else {
                let codec = codec.ok_or_else(|| io::Error::other("movie codec unavailable"))?;
                let directory = attempt_directory(&destination, staging.as_deref())?;
                let folder = tempfile::Builder::new()
                    .prefix("islandcast-movie-")
                    .tempdir_in(directory)?;
                let encoded = folder.path().join("Export").with_extension(container);
                encode_movie(codec, &source, &encoded, range)?;
                let output = OpenOptions::new().read(true).write(true).open(&encoded)?;
                let owned_path = tempfile::TempPath::try_from_path(encoded)?;
                let stage = StagedFile::adopt(
                    &destination,
                    tempfile::NamedTempFile::from_parts(output, owned_path),
                )?;
                publish(stage, control)?
            };
            if recover {
                let _ = std::fs::remove_file(source);
            }
            Ok(result)
        }
    }
}

fn stage(destination: &Path, directory: Option<&Path>) -> io::Result<StagedFile> {
    StagedFile::new_in(destination, attempt_directory(destination, directory)?)
}

fn attempt_directory<'a>(
    destination: &'a Path,
    directory: Option<&'a Path>,
) -> io::Result<&'a Path> {
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("missing output directory"))?;
    let Some(directory) = directory else {
        return Ok(parent);
    };
    if directory.parent() != Some(parent)
        || !directory
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(".islandcast-media."))
        || !directory.symlink_metadata()?.file_type().is_dir()
    {
        return Err(invalid("invalid media staging directory"));
    }
    Ok(directory)
}

fn encode_movie(
    codec: MovieCodec,
    source: &Path,
    output: &Path,
    range: Option<Trim>,
) -> io::Result<()> {
    let source = CString::new(source.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let output = CString::new(output.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let (start, end) = range
        .filter(|trim| !trim.is_whole())
        .map_or((0.0, 0.0), |trim| (trim.start(), trim.end()));
    if codec(source.as_ptr(), output.as_ptr(), start, end) == 0 {
        Ok(())
    } else {
        Err(io::Error::other("could not export movie"))
    }
}

fn checked_trim(range: Range) -> io::Result<Trim> {
    if !range.duration.is_finite()
        || !range.start.is_finite()
        || !range.end.is_finite()
        || range.duration <= 0.0
        || range.start < 0.0
        || range.end > range.duration
        || range.start >= range.end
    {
        return Err(invalid("invalid movie range"));
    }
    let mut trim = Trim::new(range.duration);
    trim.set_start(range.start);
    trim.set_end(range.end);
    Ok(trim)
}

fn publish(stage: StagedFile, control: &Control) -> io::Result<Vec<u8>> {
    if control.ask(b"publish".to_vec())? != b"publish" {
        return Err(invalid("expected publish confirmation"));
    }
    control.begin_publish()?;
    let path = stage.publish_unique()?;
    Ok(path.into_os_string().into_encoded_bytes())
}

pub(crate) fn read_image(path: &Path, width: u32, height: u32, scale: f64) -> io::Result<Image> {
    const MAX_RGBA_BYTES: u64 = 512 * 1024 * 1024;
    let size = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|&bytes| bytes > 0 && bytes <= MAX_RGBA_BYTES)
        .ok_or_else(|| invalid("invalid image dimensions"))?;
    let file = open_source(path)?;
    if file.metadata()?.len() != size {
        return Err(invalid("incorrect RGBA file length"));
    }
    let mut rgba = Vec::with_capacity(size as usize);
    file.take(size + 1).read_to_end(&mut rgba)?;
    Image::new(width, height, scale, rgba).map_err(io::Error::other)
}

fn check_path(path: &Path) -> io::Result<()> {
    if path.is_absolute()
        && path.file_name().and_then(|name| name.to_str()).is_some()
        && path.as_os_str().len() <= 4096
    {
        Ok(())
    } else {
        Err(invalid("expected an absolute media file path"))
    }
}

fn open_source(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    check_path(path)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(
            rustix::fs::OFlags::NOFOLLOW.bits() as i32 | rustix::fs::OFlags::NONBLOCK.bits() as i32,
        )
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("expected a regular media file"));
    }
    Ok(file)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, message)
}

struct Cancellable<'a> {
    write: &'a mut StagedFile,
    control: &'a Control,
}

impl Write for Cancellable<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.control.cancelled() {
            return Err(io::Error::other("media job cancelled"));
        }
        self.write.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.write.flush()
    }
}
