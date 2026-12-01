// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetsStore.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::path::{Path, PathBuf};
use std::time::Duration;

use notify_debouncer_mini::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{DebounceEventResult, Debouncer, new_debouncer};

/// A nonrecursive watch that reloads snippets after the folder settles.
pub struct SnippetWatch {
    _watch: Debouncer<RecommendedWatcher>,
}

impl std::fmt::Debug for SnippetWatch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SnippetWatch")
            .finish_non_exhaustive()
    }
}

/// A watcher error can trigger a full reload or a caller-controlled restart.
#[derive(Debug)]
pub struct WatchError {
    /// Watched directory.
    pub folder: PathBuf,
    /// Diagnostic from the filesystem watcher.
    pub message: String,
}

impl std::fmt::Display for WatchError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "could not watch {}: {}",
            self.folder.display(),
            self.message
        )
    }
}

impl std::error::Error for WatchError {}

impl SnippetWatch {
    /// Watch one directory on a background worker; drop the watch to stop it.
    pub fn start(
        folder: &Path,
        mut on_change: impl FnMut(Result<(), WatchError>) + Send + 'static,
    ) -> Result<Self, WatchError> {
        const QUIET: Duration = Duration::from_millis(150);
        let watched = folder.to_owned();
        let mut watch = new_debouncer(QUIET, move |event: DebounceEventResult| {
            on_change(event.map(|_| ()).map_err(|error| WatchError {
                folder: watched.clone(),
                message: error.to_string(),
            }));
        })
        .map_err(|error| WatchError {
            folder: folder.to_owned(),
            message: error.to_string(),
        })?;
        watch
            .watcher()
            .watch(folder, RecursiveMode::NonRecursive)
            .map_err(|error| WatchError {
                folder: folder.to_owned(),
                message: error.to_string(),
            })?;
        Ok(Self { _watch: watch })
    }
}
