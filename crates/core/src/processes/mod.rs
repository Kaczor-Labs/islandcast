//! Kill a process: which processes the launcher lists, in what order, and which signal ends one.
//!
//! Islandcast's own; it has no Tinycast source. `core` decides, the app sends the signal through
//! `islandcast_mac::processes`.

use crate::chord::Modifiers;
use crate::fuzzy::{self, Query};
use crate::launcher::index::caseless_compare;

/// One running process the user may end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: i32,
    pub name: String,
    /// The bundle's path for an application, the executable's otherwise.
    pub path: Option<String>,
    pub bundle_id: Option<String>,
    /// A running application from the workspace, rather than a background process.
    pub is_app: bool,
    /// Resident memory in bytes.
    pub memory: Option<u64>,
    /// Read with the snapshot; `None` when the system would not say.
    pub identity: Option<Identity>,
}

/// What tells a process from a later one that reuses its pid: when it started, in seconds and
/// microseconds, and its short name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub started: (u64, u64),
    pub comm: [u8; 16],
}

/// The signal that ends the chosen process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// `SIGTERM`: asks the process to quit, so it can save and clean up.
    Terminate,
    /// `SIGKILL`: ends it at once, without asking.
    Kill,
}

impl Signal {
    /// Return terminates; Command–Return forces the kill.
    #[must_use]
    pub fn for_return(modifiers: Modifiers) -> Self {
        if modifiers.command {
            Self::Kill
        } else {
            Self::Terminate
        }
    }

    /// The POSIX number, the same on macOS and Linux.
    #[must_use]
    pub fn number(self) -> i32 {
        match self {
            Self::Terminate => 15,
            Self::Kill => 9,
        }
    }

    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Terminate => "Kill Process",
            Self::Kill => "Force Kill Process",
        }
    }
}

/// A process id that is safe to signal: never the kernel, `launchd` or Islandcast itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target(i32);

impl Target {
    /// Checks `pid` against the system's own processes and `own`, Islandcast's id.
    ///
    /// # Errors
    ///
    /// `KillError::System` for a pid of 1 or less: 0 and negative ids signal whole process
    /// groups, and 1 is `launchd`. `KillError::Itself` for Islandcast's own pid.
    pub fn new(pid: i32, own: u32) -> Result<Self, KillError> {
        if pid <= 1 {
            return Err(KillError::System(pid));
        }
        if u32::try_from(pid) == Ok(own) {
            return Err(KillError::Itself);
        }
        Ok(Self(pid))
    }

    #[must_use]
    pub fn pid(self) -> i32 {
        self.0
    }
}

/// Why a process was not signalled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KillError {
    #[error("process {0} belongs to the system")]
    System(i32),
    #[error("Islandcast does not end itself")]
    Itself,
}

/// The list to show: applications first, then background processes, each by name.
///
/// An application also found among `others` is listed once, as the application. Islandcast
/// (`own`) and the system's own ids are left out, since `Target` refuses them.
#[must_use]
pub fn list(apps: Vec<Process>, others: Vec<Process>, own: u32) -> Vec<Process> {
    let mut rows: Vec<Process> = apps
        .into_iter()
        .map(|row| Process {
            is_app: true,
            ..row
        })
        .collect();
    let listed: std::collections::HashSet<i32> = rows.iter().map(|row| row.pid).collect();
    rows.extend(
        others
            .into_iter()
            .filter(|row| !listed.contains(&row.pid))
            .map(|row| Process {
                is_app: false,
                ..row
            }),
    );
    rows.retain(|row| Target::new(row.pid, own).is_ok());
    rows.sort_by(|left, right| {
        right
            .is_app
            .cmp(&left.is_app)
            .then_with(|| caseless_compare(&left.name, &right.name))
            .then_with(|| left.pid.cmp(&right.pid))
    });
    rows.dedup_by_key(|row| row.pid);
    rows
}

/// The rows `query` finds, applications still first, then by how well the name matches.
///
/// The name is matched with the launcher's fuzzy rules; a query of digits also finds the pids
/// it starts. An empty query keeps every row in `list`'s order.
#[must_use]
pub fn filter<'rows>(rows: &'rows [Process], query: &str) -> Vec<&'rows Process> {
    let query = query.trim();
    if query.is_empty() {
        return rows.iter().collect();
    }
    let fuzzy_query = Query::new(query);
    let digits = query.chars().all(|c| c.is_ascii_digit());
    let mut hits: Vec<(i64, &Process)> = rows
        .iter()
        .filter_map(|row| {
            let by_pid = (digits && row.pid.to_string().starts_with(query)).then_some(i64::MAX);
            by_pid
                .or_else(|| fuzzy::score(&fuzzy_query, &row.name))
                .map(|score| (score, row))
        })
        .collect();
    hits.sort_by(|(left_score, left), (right_score, right)| {
        right
            .is_app
            .cmp(&left.is_app)
            .then_with(|| right_score.cmp(left_score))
    });
    hits.into_iter().map(|(_, row)| row).collect()
}

/// Resident memory as Activity Monitor writes it: `512 KB`, `48.3 MB`, `1.2 GB`.
#[must_use]
pub fn memory_label(bytes: u64) -> String {
    const UNIT: f64 = 1024.0;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a label needs one decimal at most"
    )]
    let mut value = bytes as f64 / UNIT;
    for unit in ["KB", "MB"] {
        if value < UNIT {
            return if unit == "KB" {
                format!("{value:.0} {unit}")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= UNIT;
    }
    format!("{value:.1} GB")
}

#[cfg(test)]
mod tests;
