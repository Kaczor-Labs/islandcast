//! macOS workers for the downloads and launcher-extra backend.

pub mod backup;
pub mod calculator;
pub mod desktop;
pub mod downloads;
pub mod scripts;
pub mod torrents;

mod process;
mod proxy;
mod renderer;
mod rpc_http;
mod web;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use islandcast_core::downloads_extras::media::Tool;

/// Finds an optional executable without installing tools or using a relative PATH entry.
pub fn find_tool(tool: Tool) -> Option<PathBuf> {
    locate_executable(tool.executable())
}

pub(crate) fn locate_executable(name: &str) -> Option<PathBuf> {
    search_paths()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|file| executable(file))
}

fn search_paths() -> Vec<PathBuf> {
    let mut directories = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(home) = env::home_dir() {
        directories.extend([home.join(".local/bin"), home.join(".cargo/bin")]);
    }
    let path = env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
    directories.extend(env::split_paths(&path).filter(|path| path.is_absolute()));
    let mut visited = HashSet::new();
    directories.retain(|dir| visited.insert(dir.clone()));
    directories
}

fn tool_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    if let Ok(path) = env::join_paths(search_paths()) {
        command.env("PATH", path);
    }
    command.env("FIRECRAWL_CLOUD", "off");
    command
}

fn executable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

mod model_download;
pub mod parakeet;
