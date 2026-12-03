use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use core_rules::downloads_extras::Cancellation;
use core_rules::downloads_extras::media::StagedRequest;
use core_rules::downloads_extras::queue::{JobKind, Options};
use core_rules::downloads_extras::torrent::{self, Input, Transfer};
use islandcast_mac::downloads_extras::{downloads, torrents};
use serde::Deserialize;
use serde_json::json;

use super::jobs::{absolute, json};
use super::serve::Control;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Web {
    Webpage {
        url: String,
        stage: PathBuf,
        #[serde(default)]
        tools: BTreeMap<String, PathBuf>,
    },
    Torrent {
        input: String,
        stage: Option<PathBuf>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Download {
    op: String,
    kind: Media,
    url: String,
    stage: PathBuf,
    #[serde(default)]
    options: Options,
    #[serde(default)]
    tools: BTreeMap<String, PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Media {
    Video,
    Audio,
}

pub(super) fn web(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    match json(bytes)? {
        Web::Webpage { url, stage, tools } => stage_download(
            StagedRequest {
                kind: JobKind::Webpage,
                source: &url,
                options: &Options::default(),
            },
            &stage,
            &tools,
            control,
        ),
        Web::Torrent { input, stage } => {
            let cancel = cancellation(control);
            let input =
                Input::parse(&input).ok_or_else(|| io::Error::other(torrent::Error::NoInput))?;
            let (metadata, transfer) =
                torrent::prepare(&input, |input| torrents::read_metadata(input, &cancel))
                    .map_err(io::Error::other)?;
            let response = match transfer {
                Transfer::Magnet(magnet) => json!({
                    "magnet": magnet, "name": metadata.name, "hash": metadata.hash
                }),
                Transfer::Metadata(bytes) => {
                    let stage =
                        stage.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
                    stage_directory(&stage)?;
                    let mut file = fs::File::create_new(stage.join("metadata.torrent"))?;
                    file.write_all(&bytes)?;
                    file.sync_all()?;
                    json!({
                        "output": "metadata.torrent", "name": metadata.name, "hash": metadata.hash
                    })
                }
            };
            serde_json::to_vec(&response).map_err(io::Error::other)
        }
    }
}

pub(super) fn download(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let Download {
        op,
        kind,
        url,
        stage,
        options,
        tools,
    } = json(bytes)?;
    if op != "download" {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let kind = match kind {
        Media::Video => JobKind::Video,
        Media::Audio => JobKind::Audio,
    };
    stage_download(
        StagedRequest {
            kind,
            source: &url,
            options: &options,
        },
        &stage,
        &tools,
        control,
    )
}

fn stage_download(
    request: StagedRequest<'_>,
    stage: &Path,
    tools: &BTreeMap<String, PathBuf>,
    control: &Control,
) -> io::Result<Vec<u8>> {
    stage_directory(stage)?;
    tools.values().try_for_each(|path| absolute(path))?;
    let cancel = cancellation(control);
    let output = downloads::stage_in_worker(request, stage, tools, &cancel, |progress| {
        if let Ok(bytes) = serde_json::to_vec(&progress) {
            control.progress(bytes);
        }
    })
    .map_err(io::Error::other)?;
    let output = output
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    serde_json::to_vec(&json!({ "output": output })).map_err(io::Error::other)
}

fn stage_directory(stage: &Path) -> io::Result<()> {
    absolute(stage)?;
    if !stage.symlink_metadata()?.is_dir() || fs::read_dir(stage)?.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected fresh staging directory",
        ));
    }
    Ok(())
}

fn cancellation(control: &Control) -> Cancellation {
    let cancel = Cancellation::in_worker();
    let signal = cancel.clone();
    control.on_stop(move || signal.cancel());
    cancel
}
