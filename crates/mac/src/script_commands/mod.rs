//! Script commands on macOS: where the folder is, how it is chosen and opened, and the runner.
//! The folder is read only when the launcher opens or Reload is pressed; nothing watches it.

mod host;
mod run;

use std::path::{Path, PathBuf};

use block2::RcBlock;
use islandcast_core::script_commands::DEFAULT_DIRECTORY;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSModalResponseOK, NSOpenPanel, NSWorkspace};
use objc2_foundation::{NSString, NSURL, ns_string};

pub use host::{Host, Job, directory, save_directory};
pub use run::run;

/// `~/.config/islandcast/commands`.
pub fn default_directory() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(DEFAULT_DIRECTORY))
}

/// Shows the folder in Finder, creating it first so there is somewhere to put scripts.
pub fn open_directory(directory: &Path) {
    if std::fs::create_dir_all(directory).is_err() {
        return;
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(&directory.to_string_lossy()));
    NSWorkspace::sharedWorkspace().openURL(&url);
}

/// Asks for one folder to read script commands from; `None` when the panel was cancelled.
pub fn choose_directory(callback: impl FnOnce(Option<PathBuf>) + 'static) {
    let Some(main) = MainThreadMarker::new() else {
        callback(None);
        return;
    };
    let panel = NSOpenPanel::openPanel(main);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    panel.setCanCreateDirectories(true);
    panel.setAllowsMultipleSelection(false);
    panel.setPrompt(Some(ns_string!("Choose")));
    panel.setMessage(Some(ns_string!(
        "Choose the folder Islandcast reads script commands from."
    )));
    let callback = std::cell::Cell::new(Some(callback));
    let opened = panel.clone();
    let block = RcBlock::new(move |response| {
        let Some(callback) = callback.take() else {
            return;
        };
        let chosen = (response == NSModalResponseOK)
            .then(|| opened.URL()?.path())
            .flatten()
            .map(|path| PathBuf::from(path.to_string()));
        callback(chosen);
    });
    panel.beginWithCompletionHandler(&block);
}
