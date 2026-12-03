use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use core_rules::archives::{Cancellation, CompressionPlan, ExtractionEnd, Format, Job};
use serde::Deserialize;
use serde_json::json;

use super::jobs::{absolute, json};
use super::serve::Control;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Extract {
        archive: PathBuf,
        #[serde(default)]
        job: Option<Job>,
        #[serde(default)]
        resume: Option<Job>,
        #[serde(default)]
        tools: BTreeMap<String, PathBuf>,
    },
    Compress {
        format: ArchiveFormat,
        selection: Vec<PathBuf>,
        #[serde(default)]
        tools: BTreeMap<String, PathBuf>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ArchiveFormat {
    Zip,
    #[serde(rename = "7z")]
    SevenZip,
    #[serde(rename = "tar.zst")]
    TarZstd,
}

pub(super) fn run(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let cancel = Cancellation::in_worker();
    let signal = cancel.clone();
    control.on_stop(move || signal.cancel());
    let response = match json(bytes)? {
        Request::Extract {
            archive,
            job,
            resume,
            tools,
        } => {
            absolute(&archive)?;
            validate_tools(&tools)?;
            let job = job.unwrap_or_else(|| Job::new(archive.clone(), false));
            if job.archive != archive || resume.as_ref().is_some_and(|job| job.archive != archive) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "archive paths differ",
                ));
            }
            let ExtractionEnd {
                result,
                salvaged,
                stopped_size,
                in_place,
            } = islandcast_mac::archives::worker_tools(&tools).extract(
                &job,
                resume.as_ref(),
                &cancel,
                |question| {
                    let answer = control.ask(serde_json::to_vec(&question).ok()?).ok()?;
                    serde_json::from_slice::<Option<String>>(&answer)
                        .ok()
                        .flatten()
                },
            );
            match result {
                Ok(path) => json!({ "output": path, "in_place": in_place }),
                Err(error) if salvaged.is_some() || stopped_size.is_some() => {
                    let recovery = json!({
                        "failure": error.to_string(), "salvaged": salvaged,
                        "stopped_size": stopped_size, "in_place": in_place
                    });
                    if cancel.is_cancelled() {
                        control.cancelled_reply(serde_json::to_vec(&recovery)?);
                    }
                    return Err(io::Error::other(recovery.to_string()));
                }
                Err(error) => return Err(io::Error::other(error)),
            }
        }
        Request::Compress {
            format,
            selection,
            tools,
        } => {
            validate_tools(&tools)?;
            let format = match format {
                ArchiveFormat::Zip => Format::Zip,
                ArchiveFormat::SevenZip => Format::SevenZip,
                ArchiveFormat::TarZstd => Format::TarZstd,
            };
            let plan = CompressionPlan::new(format, selection).map_err(io::Error::other)?;
            let path = islandcast_mac::archives::worker_tools(&tools)
                .compress(&plan, &cancel)
                .map_err(io::Error::other)?;
            json!({ "output": path })
        }
    };
    serde_json::to_vec(&response).map_err(io::Error::other)
}

fn validate_tools(tools: &BTreeMap<String, PathBuf>) -> io::Result<()> {
    tools.values().try_for_each(|path| absolute(path))
}
