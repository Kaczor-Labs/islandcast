use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use core_rules::file_search::Policy;
use islandcast_mac::file_search::{self, Index};
use serde::Deserialize;

use super::jobs::{absolute, json};
use super::serve::Control;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Snapshot { stage: PathBuf, policy: Policy },
}

pub(super) fn run(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let Request::Snapshot { stage, policy } = request(bytes)?;
    file_search::build_snapshot(
        &stage,
        &policy,
        || control.cancelled(),
        |count| {
            control.progress(count.to_string().into_bytes());
        },
    )?;
    Ok(Vec::new())
}

pub(super) fn crawl(bytes: &[u8], cancelled: impl Fn() -> bool + Sync) -> io::Result<()> {
    let Request::Snapshot { stage, policy } = request(bytes)?;
    file_search::build_snapshot(&stage, &policy, cancelled, |_| {})
}

pub(super) fn commit(bytes: &[u8], destination: &Path) -> io::Result<()> {
    let Request::Snapshot { stage, policy } = request(bytes)?;
    absolute(destination)?;
    let parent = destination.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if stage.parent() != Some(parent) || stage == destination {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    Index::load(&stage, policy)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid staged file index"))?;
    let directory = fs::File::open(parent)?;
    fs::File::open(&stage)?.sync_all()?;
    fs::rename(stage, destination)?;
    directory.sync_all()
}

fn request(bytes: &[u8]) -> io::Result<Request> {
    let request @ Request::Snapshot { .. } = json(bytes)?;
    let Request::Snapshot { stage, policy } = &request;
    absolute(stage)?;
    absolute(&policy.home)?;
    policy.roots.iter().try_for_each(|root| absolute(root))?;
    if let Ok(metadata) = stage.symlink_metadata()
        && !metadata.is_file()
    {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    Ok(request)
}
