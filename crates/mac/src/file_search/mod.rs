// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/{Helper/FileIndexHelper,Service/FileIndexer}.swift.

//! Native crawler, snapshot, FSEvents and Finder operations.

mod crawler;
mod drag;
mod ignores;
mod index;
mod preview;
mod watcher;
mod workspace;

pub use drag::Drag;
pub use index::{Change, Index};
pub use preview::{Inspection, Kind as PreviewKind, Preview, built_label, inspect, stamp};
pub use watcher::Watcher;
pub use workspace::{
    Details, SharePicker, choose_folders, copy_file, details, has_full_disk_access, home, icon,
    open, open_privacy_settings, reveal, startup_volume_name, trash,
};

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use islandcast_core::file_search::{Filter, Hit, Policy, Query};
use objc2_core_services::FSEventsGetCurrentEventId;

const HELPER: &str = "--build-file-index";
const INDEX: &str = "index.bin";

/// The native index implementation in an isolated process. Called before GPUI starts.
pub fn helper(arguments: impl Iterator<Item = OsString>) -> Option<io::Result<()>> {
    let mut arguments = arguments.skip(1);
    if arguments.next()? != HELPER {
        return None;
    }
    Some((|| {
        let output = PathBuf::from(
            arguments
                .next()
                .ok_or_else(|| io::Error::other("missing index output path"))?,
        );
        let request = arguments
            .next()
            .and_then(|value| value.into_string().ok())
            .ok_or_else(|| io::Error::other("missing index policy"))?;
        let policy: Policy = serde_json::from_str(&request).map_err(io::Error::other)?;
        build_snapshot(&output, &policy, || false, |count| println!("{count}"))
    })())
}

/// Builds a snapshot in a caller-owned staging file using this process's access.
pub fn build_snapshot(
    output: &Path,
    policy: &Policy,
    cancelled: impl Fn() -> bool + Sync,
    progress: impl Fn(usize) + Sync,
) -> io::Result<()> {
    if cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    if !has_full_disk_access(&policy.home) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Full Disk Access required",
        ));
    }
    let mut roots: Vec<_> = policy
        .roots
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .filter(|path| path.is_dir())
        .collect();
    roots.sort();
    roots.dedup();
    if roots.is_empty() {
        return Err(io::Error::other("no accessible search folders"));
    }
    // SAFETY: Reads the current system event identifier without parameters.
    let event = unsafe { FSEventsGetCurrentEventId() };
    let listed = crawler::crawl(policy, roots.clone(), &cancelled, progress);
    if cancelled() {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    islandcast_core::file_search::snapshot::write(output, policy, &roots, listed, event)
}

#[derive(Default)]
struct BuildState {
    cancelled: bool,
    child: Option<Child>,
}

/// Cancels a pending build or terminates its helper process, without polling.
#[derive(Default)]
pub struct Build(Mutex<BuildState>);

impl Build {
    pub fn cancel(&self) {
        let mut state = self.0.lock().expect("file index build lock");
        state.cancelled = true;
        if let Some(child) = state.child.as_mut() {
            let _ = child.kill();
        }
    }

    pub fn load_or_build(
        &self,
        directory: &Path,
        policy: Policy,
        rebuild: bool,
        progress: impl Fn(usize),
    ) -> io::Result<Index> {
        let path = directory.join(INDEX);
        if !rebuild && let Some(index) = Index::load(&path, policy.clone()) {
            return Ok(index);
        }
        fs::create_dir_all(directory)?;
        let partial = tempfile::NamedTempFile::new_in(directory)?;
        let policy_json = serde_json::to_string(&policy).map_err(io::Error::other)?;
        let stdout = {
            let mut state = self.0.lock().expect("file index build lock");
            if state.cancelled {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            let mut child = Command::new(std::env::current_exe()?)
                .arg(HELPER)
                .arg(partial.path())
                .arg(policy_json)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()?;
            let stdout = child
                .stdout
                .take()
                .expect("file index helper has a piped stdout");
            state.child = Some(child);
            stdout
        };
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(count) = line.parse() {
                progress(count);
            }
        }
        let mut child = self
            .0
            .lock()
            .expect("file index build lock")
            .child
            .take()
            .expect("the helper remains until reaped");
        if !child.wait()?.success() {
            return Err(io::Error::other("file index helper failed"));
        }
        let index = Index::load(partial.path(), policy)
            .ok_or_else(|| io::Error::other("invalid file index"))?;
        let state = self.0.lock().expect("file index build lock");
        if state.cancelled {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        // The lock also gates cancellation. The app may delete the index as soon as cancel returns.
        partial.persist(path)?;
        Ok(index)
    }
}

pub fn direct(text: &str, filter: Filter, home: &Path) -> Vec<Hit> {
    objc2::rc::autoreleasepool(|_| {
        Query::prepare(text)
            .and_then(|query| index::direct(&query, home, &mut workspace::TypeFilter::new(filter)))
            .into_iter()
            .collect()
    })
}
