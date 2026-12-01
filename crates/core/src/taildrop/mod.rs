// Ported from Tinycast fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b (AGPL-3.0-or-later).
// Taildrop/Model/{TaildropFailure,TaildropPlan,TaildropSend,TaildropTarget}.swift
// and Taildrop/Service/TaildropModule.swift.

//! Taildrop's device listing, Finder send plan and launcher commands.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::chord::Chord;
use crate::launcher::index::{Entry, Kind};

const DEVICE_PREFIX: &str = "command:nc-taildrop-to";
pub const STATUS_ID: &str = "command:nc-taildrop";
pub const TITLE: &str = "Taildrop";
pub const SUBTITLE: &str = "Send the Finder selection to another of your devices with Tailscale.";
pub const SYMBOL: &str = "paperplane";
pub const ZIP_TOOL: &str = "/usr/bin/ditto";
pub const CLI_PATHS: [&str; 3] = [
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    "/opt/homebrew/bin/tailscale",
    "/usr/local/bin/tailscale",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub enabled: bool,
    pub commands: BTreeMap<String, CommandPreferences>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandPreferences {
    pub alias: String,
    pub shortcut: Option<Chord>,
    pub show_in_launcher: bool,
}

impl Default for CommandPreferences {
    fn default() -> Self {
        Self {
            alias: String::new(),
            shortcut: None,
            show_in_launcher: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    address: String,
    id: String,
    name: String,
    online: bool,
}

impl Device {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn title(&self) -> String {
        format!("Taildrop to {}", self.name)
    }
}

pub fn owns_command(id: &str) -> bool {
    id == STATUS_ID
        || id == DEVICE_PREFIX
        || id
            .strip_prefix(DEVICE_PREFIX)
            .is_some_and(|suffix| suffix.starts_with('-'))
}

pub fn entries(listing: Option<&Result<Vec<Device>, Failure>>) -> Vec<Entry> {
    match listing {
        Some(Ok(devices)) => devices
            .iter()
            .map(|device| entry(device.id(), device.title()))
            .collect(),
        Some(Err(Failure::NotInstalled | Failure::Cancelled)) | None => Vec::new(),
        Some(Err(_)) => vec![entry(STATUS_ID, TITLE.to_owned())],
    }
}

fn entry(id: &str, title: String) -> Entry {
    let mut entry = Entry::new(id, title, Kind::Command);
    entry.symbol = Some(SYMBOL.to_owned());
    entry.keywords = ["tailscale", "send", "finder", "file", "folder"]
        .map(str::to_owned)
        .into();
    entry
}

/// The first device for each name-derived ID wins. Addresses are kept as printed by the CLI.
pub fn parse_devices(output: &str) -> Vec<Device> {
    let mut ids = HashSet::new();
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t').map(str::trim);
            let address = fields.next()?;
            let name = fields.next().filter(|name| !name.is_empty())?;
            address.parse::<IpAddr>().ok()?;
            let mut id = DEVICE_PREFIX.to_owned();
            for word in name
                .to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
            {
                if !word.is_empty() {
                    id.push('-');
                    id.push_str(word);
                }
            }
            ids.insert(id.clone()).then(|| Device {
                address: address.to_owned(),
                id,
                name: name.to_owned(),
                online: fields.next().is_none_or(str::is_empty),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("Tailscale is not installed.")]
    NotInstalled,
    #[error("Blocked: Tailscale failed its signature check.")]
    Untrusted,
    #[error("Tailscale is not running.")]
    NotRunning,
    #[error("Tailscale is signed out.")]
    SignedOut,
    #[error("No device can receive files.")]
    NoDevices,
    #[error("That device no longer receives files.")]
    DeviceGone,
    #[error("{0} is offline.")]
    DeviceOffline(String),
    #[error("Select files in Finder first.")]
    NothingSelected,
    #[error("Allow Automation access to read the Finder selection.")]
    FinderAutomation,
    #[error("Could not zip {0}.")]
    ZipFailed(String),
    #[error("Taildrop failed: {0}")]
    Refused(String),
    #[error("Taildrop failed.")]
    Tool,
    #[error("Cancelled")]
    Cancelled,
}

fn listing_failure(status: &str, errors: &str) -> Failure {
    #[derive(Deserialize)]
    struct Status {
        #[serde(rename = "BackendState")]
        backend_state: String,
    }

    let state = serde_json::from_str::<Status>(status);
    match state.as_ref().map(|status| status.backend_state.as_str()) {
        Ok("NeedsLogin" | "NeedsMachineAuth") => Failure::SignedOut,
        Ok("Running") => refusal(errors),
        _ => Failure::NotRunning,
    }
}

fn refusal(errors: &str) -> Failure {
    errors
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or(Failure::Tool, |line| {
            Failure::Refused(line.graphemes(true).take(120).collect())
        })
}

#[derive(Debug, Default)]
pub struct Output {
    pub success: bool,
    pub text: String,
    pub errors: String,
}

/// The worker provides outside facts. The CLI and its argument order are decided here.
pub trait System {
    fn cli(&self) -> Option<&'static str>;
    fn trusted(&self, cli: &str) -> bool;
    fn run(&self, tool: &str, args: &[OsString]) -> Result<Output, Failure>;
    fn finder_selection(&self) -> Result<Vec<String>, Failure>;
    fn is_folder(&self, path: &Path) -> Option<bool>;
    fn scratch(&self) -> Result<tempfile::TempDir, Failure>;
    fn check_cancelled(&self) -> Result<(), Failure>;
}

fn trusted_cli(system: &impl System) -> Result<&'static str, Failure> {
    system.check_cancelled()?;
    let cli = system.cli().ok_or(Failure::NotInstalled)?;
    if !system.trusted(cli) {
        return Err(Failure::Untrusted);
    }
    Ok(cli)
}

/// Lists devices eligible for Taildrop, retaining offline devices for the launcher.
pub fn devices(system: &impl System) -> Result<Vec<Device>, Failure> {
    let cli = trusted_cli(system)?;
    let listing = system.run(cli, &["file", "cp", "--targets"].map(OsString::from))?;
    if !listing.success {
        let status = system.run(cli, &["status", "--json"].map(OsString::from))?;
        return Err(listing_failure(&status.text, &listing.errors));
    }
    let devices = parse_devices(&listing.text);
    if devices.is_empty() {
        Err(Failure::NoDevices)
    } else {
        Ok(devices)
    }
}

fn local_path(raw: &str) -> Option<PathBuf> {
    if raw.starts_with('/') {
        return Some(Path::new(raw).components().collect());
    }
    let path = url::Url::parse(raw).ok()?.to_file_path().ok()?;
    // File URLs use a trailing slash for directories. Components drop it without a lossy conversion.
    Some(path.components().collect())
}

struct Upload {
    source: PathBuf,
    archive: Option<PathBuf>,
}

fn uploads(items: impl Iterator<Item = (PathBuf, bool)>, scratch: &Path) -> Vec<Upload> {
    let mut taken = HashSet::new();
    items
        .map(|(source, folder)| {
            let archive = folder.then(|| {
                let name = source.file_name().unwrap_or_else(|| "Root".as_ref());
                let mut number = 1;
                loop {
                    let mut archive = name.to_os_string();
                    if number > 1 {
                        archive.push(format!(" {number}"));
                    }
                    archive.push(".zip");
                    if taken.insert(archive.clone()) {
                        return scratch.join(archive);
                    }
                    number += 1;
                }
            });
            Upload { source, archive }
        })
        .collect()
}

impl Upload {
    fn zip_args(&self, archive: &Path) -> [OsString; 5] {
        [
            "-c".into(),
            "-k".into(),
            "--keepParent".into(),
            self.source.as_os_str().into(),
            archive.as_os_str().into(),
        ]
    }

    fn send_args(&self, target: &Device) -> [OsString; 4] {
        let file = self.archive.as_ref().unwrap_or(&self.source);
        [
            "file".into(),
            "cp".into(),
            file.as_os_str().into(),
            format!("{}:", target.address).into(),
        ]
    }
}

/// Refreshes the target before reading Finder, then sends the selected items in order.
///
/// Two devices can share a name-derived ID, so the refreshed device must also keep the chosen
/// device's address; otherwise the selection would go to whichever of them is listed first.
pub fn send(
    chosen: &Device,
    system: &impl System,
    mut progress: impl FnMut(usize, usize),
) -> Result<usize, Failure> {
    let target = devices(system)?
        .into_iter()
        .find(|device| device.id == chosen.id)
        .filter(|device| device.address == chosen.address)
        .ok_or(Failure::DeviceGone)?;
    if !target.online {
        return Err(Failure::DeviceOffline(target.name));
    }
    let cli = trusted_cli(system)?;
    let selection = system.finder_selection()?;
    let mut items = selection
        .iter()
        .filter_map(|raw| {
            let path = local_path(raw)?;
            let folder = system.is_folder(&path)?;
            Some((path, folder))
        })
        .peekable();
    if items.peek().is_none() {
        return Err(Failure::NothingSelected);
    }
    let scratch = system.scratch()?;
    let uploads = uploads(items, scratch.path());
    for (done, upload) in uploads.iter().enumerate() {
        system.check_cancelled()?;
        progress(done, uploads.len());
        if let Some(archive) = &upload.archive
            && !system.run(ZIP_TOOL, &upload.zip_args(archive))?.success
        {
            return Err(Failure::ZipFailed(
                upload
                    .source
                    .file_name()
                    .unwrap_or(upload.source.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
            ));
        }
        let output = system.run(cli, &upload.send_args(&target))?;
        if !output.success {
            return Err(refusal(&output.errors));
        }
    }
    system.check_cancelled()?;
    Ok(uploads.len())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub text: String,
    pub fraction: Option<f32>,
}

impl Progress {
    pub fn sending(name: &str, done: usize, total: usize) -> Self {
        if total > 1 {
            Self {
                text: format!("Sending {total} items to {name}"),
                fraction: Some(done as f32 / total as f32),
            }
        } else {
            Self {
                text: format!("Sending to {name}"),
                fraction: None,
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Sending(Progress),
    Success(&'static str),
    Cancelled,
    Error(String),
}

impl Message {
    pub fn dwell(&self) -> Option<std::time::Duration> {
        use std::time::Duration;

        let duration = match self {
            Self::Sending(_) => return None,
            Self::Success(_) | Self::Cancelled => Duration::from_millis(2400),
            Self::Error(text) => match text.graphemes(true).count() {
                91.. => Duration::from_secs(6),
                _ => Duration::from_secs(4),
            },
        };
        Some(duration)
    }
}

#[cfg(test)]
mod tests;
