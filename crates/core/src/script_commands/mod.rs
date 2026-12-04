//! Raycast-compatible script commands: executable files in one folder whose comment header
//! names them in the launcher and says how their output is shown. Nothing here runs a script;
//! `mac` does, from the argument vector a [`Plan`] holds.

pub mod card;
pub mod catalog;
pub mod header;
pub mod output;
mod run;

#[cfg(test)]
mod tests;

use std::time::Duration;

pub use card::{Action, Card, Tone};
pub use catalog::{
    Catalog, ENTRY_PREFIX, Plan, PlanError, ScriptCommand, Skip, SkipReason,
    read_executable_header, scan,
};
pub use header::{ArgumentKind, ArgumentSpec, Header, HeaderError, Mode};
pub use output::{Exit, Finished, OutputCapture, Presentation, presentation};
pub use run::run;

/// The folder, relative to the home folder, read when nothing else is chosen.
pub const DEFAULT_DIRECTORY: &str = ".config/islandcast/commands";
/// A run is sent SIGTERM after this, and SIGKILL after [`GRACE`] more.
pub const TIMEOUT: Duration = Duration::from_secs(15);
pub const GRACE: Duration = Duration::from_secs(2);
/// Bytes kept from each of stdout and stderr.
pub const OUTPUT_LIMIT: usize = 256 * 1024;
pub const ARGUMENT_LIMIT: usize = 3;
