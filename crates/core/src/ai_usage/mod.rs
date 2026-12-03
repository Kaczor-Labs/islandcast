//! AI Usage: how much of each coding agent's subscription quota is left, read through the
//! agent's own CLI.
//!
//! The CLI invocations and their parsers are ported from rust-llm-quota; each file's header names
//! its source. Fetching blocks the calling thread until the CLI answers or the timeout passes.

mod antigravity;
mod claude;
mod codex;
mod grok;
mod process;
mod state;
mod store;

use std::ffi::OsString;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
pub use uuid::Uuid;

use crate::child_group::{Completion, Run};

pub use state::{Cache, Entry, MIN_REFRESH_SECS, PACE_TOLERANCE, Pace, countdown, ordered, pace};
pub use store::{Store, StoreError};

/// How long one CLI may take to answer.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Which CLI an account is read through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    Antigravity,
    Claude,
    Codex,
    Grok,
}

impl Provider {
    pub const ALL: [Self; 4] = [Self::Antigravity, Self::Claude, Self::Codex, Self::Grok];

    pub fn title(self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Grok => "Grok",
        }
    }

    /// The CLI's name in `PATH` when an account names no binary of its own.
    pub fn default_binary_name(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Grok => "grok",
        }
    }

    /// The variable that points the CLI at another profile folder, where the CLI has one.
    pub fn profile_env(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("CLAUDE_CONFIG_DIR"),
            Self::Codex => Some("CODEX_HOME"),
            Self::Antigravity | Self::Grok => None,
        }
    }
}

/// One account the island shows a card for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub id: Uuid,
    pub provider: Provider,
    pub label: String,
    /// A binary name looked up in the search folders, or a path; the provider's own name when
    /// unset.
    #[serde(default)]
    pub binary: Option<String>,
    /// The profile folder passed in [`Provider::profile_env`]; a leading `~/` is the home folder.
    #[serde(default)]
    pub profile: Option<String>,
    /// Pinned accounts come first on the page.
    #[serde(default)]
    pub pinned: bool,
}

impl Account {
    /// A new account with a fresh id. Blank text fields are stored as unset.
    pub fn new(provider: Provider, label: &str, binary: &str, profile: &str) -> Self {
        let text = |value: &str| Some(value.trim().to_owned()).filter(|value| !value.is_empty());
        Self {
            id: Uuid::new_v4(),
            provider,
            label: text(label).unwrap_or_else(|| provider.title().to_owned()),
            binary: text(binary),
            profile: text(profile).filter(|_| provider.profile_env().is_some()),
            pinned: false,
        }
    }
}

/// One quota window: a 5-hour, weekly or other limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub period_type: String,
    pub label: String,
    pub used_percent: f64,
    pub remaining_percent: f64,
    /// Unix seconds.
    #[serde(default)]
    pub starts_at: Option<i64>,
    /// Unix seconds.
    #[serde(default)]
    pub resets_at: Option<i64>,
    /// The window's length, where the CLI says or the window's kind fixes it.
    #[serde(default)]
    pub minutes: Option<i64>,
}

fn round_percent(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

impl Window {
    fn from_used(
        period_type: impl Into<String>,
        label: impl Into<String>,
        used_percent: f64,
        resets_at: Option<i64>,
    ) -> Self {
        let used = round_percent(used_percent.clamp(0.0, 100.0));
        Self {
            period_type: period_type.into(),
            label: label.into(),
            used_percent: used,
            remaining_percent: round_percent((100.0 - used).clamp(0.0, 100.0)),
            starts_at: None,
            resets_at,
            minutes: None,
        }
    }

    fn from_remaining(
        period_type: impl Into<String>,
        label: impl Into<String>,
        remaining_percent: f64,
        resets_at: Option<i64>,
    ) -> Self {
        let remaining = round_percent(remaining_percent.clamp(0.0, 100.0));
        Self::from_used(period_type, label, 100.0 - remaining, resets_at)
    }

    fn lasting(mut self, minutes: Option<i64>) -> Self {
        self.minutes = minutes;
        self
    }
}

/// What one CLI reported.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub binary_path: String,
    /// Unix seconds.
    pub observed_at: i64,
    #[serde(default)]
    pub plan: Option<String>,
    pub windows: Vec<Window>,
}

struct Fetched {
    plan: Option<String>,
    windows: Vec<Window>,
}

/// Why an account could not be read.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Error {
    /// No such binary in the search folders, or it is not executable.
    #[error("{0}")]
    Missing(String),
    #[error("{0}")]
    Timeout(String),
    /// The CLI failed or answered with something that is not a quota.
    #[error("{0}")]
    Target(String),
    #[error("{0}")]
    Other(String),
}

fn timestamp(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|time| time.timestamp())
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (metadata.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

// Ported from rust-llm-quota (https://github.com/conao3/rust-llm-quota), commit
// 4714a5767396ae3120c86722ca0943b1ddebdec7, resolve_explicit_in_paths in src/discovery.rs.
// Apache-2.0 (licenses/rust-llm-quota-Apache-2.0.txt).
/// Finds `binary`, a path or a name looked up in `dirs` in order.
///
/// # Errors
///
/// [`Error::Missing`] when it is blank, not found or not executable.
pub fn resolve(binary: &str, dirs: &[PathBuf]) -> Result<PathBuf, Error> {
    let trimmed = binary.trim();
    if trimmed.is_empty() {
        return Err(Error::Missing("the binary name is empty".into()));
    }
    if trimmed.contains(std::path::MAIN_SEPARATOR) || trimmed.contains('/') {
        let path = PathBuf::from(trimmed);
        return if is_executable_file(&path) {
            Ok(path)
        } else {
            Err(Error::Missing(format!(
                "binary is not an executable file: {trimmed}"
            )))
        };
    }
    dirs.iter()
        .map(|dir| dir.join(trimmed))
        .find(|path| is_executable_file(path))
        .ok_or_else(|| Error::Missing(format!("binary not found: {trimmed}")))
}

/// The folders binaries are looked up in: `PATH`, then where installers put CLIs. An app
/// started from the Dock gets a short `PATH` that holds none of them.
pub fn search_dirs(path: Option<OsString>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let installed = home
        .into_iter()
        .flat_map(|home| [".local/bin", ".bun/bin", ".npm-global/bin"].map(|dir| home.join(dir)))
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    for dir in installed {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

fn expand_home(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// Reads one account's quota through its CLI. Blocks for up to `timeout`.
///
/// # Errors
///
/// [`Error::Missing`] when the binary cannot be found, [`Error::Timeout`] when the CLI does not
/// answer in time, and [`Error::Target`] when it fails or its answer cannot be read.
pub fn fetch(
    account: &Account,
    dirs: &[PathBuf],
    home: Option<&Path>,
    timeout: Duration,
    now: i64,
) -> Result<Report, Error> {
    fetch_with_cancel(account, dirs, home, timeout, now, None)
}

/// Reads a quota with the same rules as [`fetch`]. Closing the peer socket cancels the CLI.
///
/// # Errors
///
/// Returns the errors from [`fetch`] or [`Error::Other`] after cancellation.
pub fn fetch_with_cancel(
    account: &Account,
    dirs: &[PathBuf],
    home: Option<&Path>,
    timeout: Duration,
    now: i64,
    cancel: Option<&UnixStream>,
) -> Result<Report, Error> {
    let run = Run {
        timeout,
        cancel,
        completion: Completion::Cli,
    };
    let provider = account.provider;
    let binary = resolve(
        account
            .binary
            .as_deref()
            .unwrap_or(provider.default_binary_name()),
        dirs,
    )?;
    let mut command = Command::new(&binary);
    // A CLI that is a script finds its interpreter beside it or in the search folders.
    let path = std::env::join_paths(
        binary
            .parent()
            .into_iter()
            .chain(dirs.iter().map(PathBuf::as_path)),
    )
    .map_err(|error| Error::Other(format!("invalid search folder: {error}")))?;
    command.env("PATH", path);
    if let (Some(variable), Some(profile)) = (provider.profile_env(), &account.profile) {
        command.env(variable, expand_home(profile, home));
    }
    let label = format!("{} ({})", account.label, provider.default_binary_name());
    let fetched = match provider {
        Provider::Antigravity => {
            antigravity::command(&mut command);
            antigravity::parse_usage_output(&process::run_command_stdout(command, run, &label)?)?
        }
        Provider::Claude => {
            claude::command(&mut command);
            let response = process::run_json_line_exchange(
                command,
                &claude::requests(),
                run,
                &label,
                claude::is_response,
            )?;
            claude::parse_control_response(&response)?
        }
        Provider::Codex => {
            codex::command(&mut command);
            let response = process::run_json_line_exchange(
                command,
                &codex::requests(),
                run,
                &label,
                codex::is_response,
            )?;
            codex::parse_rpc_response(&response)?
        }
        Provider::Grok => {
            grok::command(&mut command);
            let response = process::run_json_line_exchange(
                command,
                &grok::requests(),
                run,
                &label,
                codex::is_response,
            )?;
            grok::parse_billing_response(&response)?
        }
    };
    Ok(Report {
        binary_path: binary.display().to_string(),
        observed_at: now,
        plan: fetched.plan,
        windows: fetched.windows,
    })
}

#[cfg(test)]
mod tests;
