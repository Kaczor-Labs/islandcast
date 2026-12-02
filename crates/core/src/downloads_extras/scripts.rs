//! Saved shell commands and transient run state.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(feature = "storage")]
use super::commands::matches;
use super::commands::{CommandPreferences, Settings};
use super::{Cancellation, Notice, shorten};
#[cfg(feature = "storage")]
use super::{Store, StoreError};

#[cfg(feature = "storage")]
const ROWS: &str = "scripts";
pub const OUTPUT_LIMIT: usize = 262_144;
static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[ -/]*[@-_])")
        .expect("terminal escape pattern is valid")
});

/// A script row's stable storage and command ID.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Id(u64);

impl Id {
    /// Stable launcher row identifier, independent of the command name.
    pub fn entry_id(self) -> String {
        format!("downloads-extras:script:{}", self.0)
    }
}

/// One positional field passed literally to the script.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Argument {
    pub name: String,
    pub optional: bool,
}

/// Max number of argument fields the reference launcher can show.
pub const ARGUMENT_LIMIT: usize = 3;

/// The editable fields in a script row.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Draft {
    pub name: String,
    pub script: String,
    pub folder: String,
    pub timeout_minutes: u16,
    pub command: CommandPreferences,
    pub enabled: bool,
    pub load_environment: bool,
    pub confirmation: bool,
    pub success_notice: bool,
    pub show_output: bool,
    pub arguments: Vec<Argument>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            name: String::new(),
            script: String::new(),
            folder: String::new(),
            timeout_minutes: 30,
            command: CommandPreferences::default(),
            enabled: true,
            load_environment: false,
            confirmation: false,
            success_notice: false,
            show_output: false,
            arguments: Vec::new(),
        }
    }
}

impl Draft {
    #[cfg(feature = "storage")]
    fn sanitize(&mut self) {
        self.timeout_minutes = self.timeout_minutes.clamp(1, 1440);
        self.arguments.retain_mut(|argument| {
            argument.name = argument.name.trim().to_owned();
            !argument.name.is_empty() && !argument.name.contains('\0')
        });
        self.arguments.truncate(ARGUMENT_LIMIT);
    }

    /// Validates editor input before saving without exposing script contents.
    pub fn validation_error(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            Some("Enter a name for the command.")
        } else if self.script.trim().is_empty() {
            Some("Enter a command to run.")
        } else if self.name.contains('\0')
            || self.script.contains('\0')
            || self.folder.contains('\0')
        {
            Some("Names and commands cannot contain null characters.")
        } else {
            None
        }
    }
}

/// A script row as seen in Settings.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Row {
    pub id: Id,
    pub draft: Draft,
}

impl Row {
    /// Returns the trimmed launcher title once the required fields are filled.
    pub fn title(&self) -> Option<&str> {
        let name = self.draft.name.trim();
        (!name.is_empty() && !self.draft.script.trim().is_empty()).then_some(name)
    }

    /// The launcher row: the terminal glyph, found by `script` and `shell` too
    /// (Tinycast/Features/…/ScriptCommands/Service/ScriptCommandsModule.swift:9 and :121).
    pub fn entry(&self) -> Option<crate::launcher::index::Entry> {
        use crate::launcher::index::{Entry, Kind};

        let mut entry = Entry::new(self.id.entry_id(), self.title()?, Kind::Command);
        entry.symbol = Some("terminal".into());
        entry.keywords = vec!["script".into(), "shell".into()];
        Some(entry)
    }
}

#[cfg(feature = "storage")]
#[derive(Default, Deserialize, Serialize)]
struct Data {
    next_id: u64,
    rows: Vec<Row>,
}

/// A script invocation failure the launcher can present directly.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum RunError {
    #[error("script commands are off")]
    Disabled,
    #[error("the script needs a name and a body")]
    Incomplete,
    #[error("{0} is already running")]
    AlreadyRunning(String),
    #[error("no folder at {0}")]
    Folder(String),
    #[error("Fill in the required command arguments.")]
    Arguments,
}

/// The login shell invocation, ready to hand to a desktop worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub shell: PathBuf,
    pub folder: PathBuf,
    pub body: String,
    pub timeout: Duration,
    pub load_environment: bool,
    pub arguments: Vec<String>,
}

/// Filesystem facts an invocation uses to distinguish paths from shell code.
pub trait Environment {
    /// Returns the user's home directory.
    fn home(&self) -> &Path;
    /// Returns the user's configured login shell, when known.
    fn shell(&self) -> Option<&Path>;
    /// Checks the folder exists.
    fn is_directory(&self, path: &Path) -> bool;
    /// Checks a path refers to an executable file.
    fn is_executable(&self, path: &Path) -> bool;
}

impl Invocation {
    /// The shell's flags before the body: always a login shell, and interactive too when the
    /// row loads the shell environment, so aliases from `.zshrc` resolve
    /// (Tinycast/Features/CustomCommands/Service/ShellCommandRunner.swift:352).
    pub fn shell_flags(&self) -> &'static str {
        if self.load_environment { "-ilc" } else { "-lc" }
    }

    /// Resolves the working folder and quotes a single executable file path.
    pub fn prepare(row: &Row, env: &impl Environment) -> Result<Self, RunError> {
        Self::with_arguments(row, &[], env)
    }

    /// Builds the invocation with positional arguments passed directly to the shell.
    pub fn with_arguments(
        row: &Row,
        arguments: &[String],
        env: &impl Environment,
    ) -> Result<Self, RunError> {
        row.title().ok_or(RunError::Incomplete)?;
        if arguments.len() != row.draft.arguments.len()
            || arguments
                .iter()
                .zip(&row.draft.arguments)
                .any(|(value, argument)| {
                    value.contains('\0') || (!argument.optional && value.is_empty())
                })
        {
            return Err(RunError::Arguments);
        }
        let typed_folder = row.draft.folder.trim();
        let folder = if typed_folder.is_empty() {
            env.home().to_owned()
        } else {
            expand(typed_folder, env.home())
        };
        if !env.is_directory(&folder) {
            return Err(RunError::Folder(typed_folder.into()));
        }
        let script = row.draft.script.trim();
        let path = expand(script, env.home());
        let candidate = path;
        let mut body = if !script.contains('\n') && env.is_executable(&candidate) {
            format!(
                "exec '{}'",
                candidate.to_string_lossy().replace('\'', "'\\''")
            )
        } else {
            script.to_owned()
        };
        if !arguments.is_empty() && !script.contains('\n') && env.is_executable(&candidate) {
            body.push_str(" \"$@\"");
        }
        let shell = env
            .shell()
            .filter(|path| path.is_absolute())
            .unwrap_or(Path::new("/bin/zsh"));
        let timeout = Duration::from_secs(u64::from(row.draft.timeout_minutes.clamp(1, 1440)) * 60);
        Ok(Self {
            shell: shell.to_owned(),
            folder,
            body,
            timeout,
            load_environment: row.draft.load_environment,
            arguments: arguments.to_vec(),
        })
    }
}

fn expand(value: &str, home: &Path) -> PathBuf {
    match value {
        "~" => home.to_owned(),
        value => value.strip_prefix("~/").map_or_else(
            || PathBuf::from(value),
            |rest| home.join(rest.trim_start_matches('/')),
        ),
    }
}

/// A platform worker's exit reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Timeout,
    Start(String),
    Cancelled,
}

/// A script run leased to a worker.
#[derive(Clone, Debug)]
pub struct Run {
    pub cancellation: Cancellation,
    pub invocation: Invocation,
    id: Id,
    attempt: u64,
    name: String,
}

/// Saved commands with independent per-row runs and in-memory output.
#[derive(Debug, Default)]
pub struct Scripts {
    active: BTreeMap<Id, (u64, Cancellation)>,
    outputs: BTreeMap<Id, Arc<str>>,
    attempt: u64,
}

impl Scripts {
    #[cfg(feature = "storage")]
    /// Lists Settings rows in creation order, including incomplete rows.
    pub fn list(store: &Store) -> Result<Vec<Row>, StoreError> {
        Ok(store.read::<Data>(ROWS)?.unwrap_or_default().rows)
    }

    #[cfg(feature = "storage")]
    /// Lists runnable visible rows matching the launcher query.
    pub fn search(store: &Store, settings: &Settings, query: &str) -> Result<Vec<Row>, StoreError> {
        if !settings.scripts {
            return Ok(Vec::new());
        }
        let query = query.trim().to_lowercase();
        let mut rows = Self::list(store)?;
        rows.retain(|row| {
            row.draft.enabled
                && row.draft.command.shown
                && row.title().is_some_and(|title| {
                    matches(
                        &query,
                        title,
                        &row.draft.command.alias,
                        &["script", "shell"],
                    )
                })
        });
        Ok(rows)
    }

    #[cfg(feature = "storage")]
    /// Appends a blank editable row with a new stable ID.
    pub fn create(store: &mut Store) -> Result<Row, StoreError> {
        Self::create_with_draft(store, Draft::default())
    }

    #[cfg(feature = "storage")]
    /// Adds the completed editor draft in one durable transaction.
    pub fn create_with_draft(store: &mut Store, mut draft: Draft) -> Result<Row, StoreError> {
        draft.sanitize();
        store.update::<Data, _>(ROWS, |data| {
            data.next_id = data.next_id.checked_add(1).ok_or(StoreError::IdExhausted)?;
            let row = Row {
                id: Id(data.next_id),
                draft,
            };
            data.rows.push(row.clone());
            Ok(row)
        })
    }

    #[cfg(feature = "storage")]
    /// Saves an edit immediately, preserving the row identity.
    pub fn edit(store: &mut Store, id: Id, mut draft: Draft) -> Result<bool, StoreError> {
        draft.sanitize();
        store.update::<Data, _>(ROWS, |data| {
            let Some(row) = data.rows.iter_mut().find(|row| row.id == id) else {
                return Ok(false);
            };
            row.draft = draft;
            Ok(true)
        })
    }

    #[cfg(feature = "storage")]
    /// Removes the confirmed row, its bindings, and any running work or captured output.
    pub fn delete(&mut self, store: &mut Store, id: Id) -> Result<(), StoreError> {
        store.update::<Data, _>(ROWS, |data| {
            data.rows.retain(|row| row.id != id);
            Ok(())
        })?;
        if let Some((_, cancellation)) = self.active.remove(&id) {
            cancellation.cancel();
        }
        self.outputs.remove(&id);
        Ok(())
    }

    #[cfg(feature = "storage")]
    /// Resolves a script shortcut independently of launcher visibility.
    pub fn shortcut(
        store: &Store,
        settings: &Settings,
        shortcut: &str,
    ) -> Result<Option<Id>, StoreError> {
        if !settings.scripts {
            return Ok(None);
        }
        Ok(Self::list(store)?
            .iter()
            .find(|row| {
                row.draft.enabled
                    && row.title().is_some()
                    && row.draft.command.shortcut.as_deref() == Some(shortcut)
            })
            .map(|row| row.id))
    }

    /// Reserves a runnable row for execution and returns its worker invocation.
    pub fn run(
        &mut self,
        row: &Row,
        settings: &Settings,
        env: &impl Environment,
    ) -> Result<Run, RunError> {
        self.run_with_arguments(row, settings, &[], env)
    }

    /// Reserves a worker and builds the shell invocation from its validated fields.
    pub fn run_with_arguments(
        &mut self,
        row: &Row,
        settings: &Settings,
        arguments: &[String],
        env: &impl Environment,
    ) -> Result<Run, RunError> {
        if !settings.scripts || !row.draft.enabled {
            return Err(RunError::Disabled);
        }
        let name = row.title().ok_or(RunError::Incomplete)?;
        if self.is_running(row.id) {
            return Err(RunError::AlreadyRunning(name.to_owned()));
        }
        let invocation = Invocation::with_arguments(row, arguments, env)?;
        self.outputs.remove(&row.id);
        let cancellation = Cancellation::default();
        self.attempt = self.attempt.wrapping_add(1);
        self.active
            .insert(row.id, (self.attempt, cancellation.clone()));
        Ok(Run {
            cancellation,
            id: row.id,
            attempt: self.attempt,
            name: name.to_owned(),
            invocation,
        })
    }

    /// Cancels this row's current execution.
    pub fn cancel(&self, id: Id) {
        if let Some((_, cancellation)) = self.active.get(&id) {
            cancellation.cancel();
        }
    }

    /// Cancels every running row when Settings switches the feature off.
    pub fn stop(&mut self) {
        for (_, cancellation) in std::mem::take(&mut self.active).into_values() {
            cancellation.cancel();
        }
    }

    /// Reports whether a row currently owns a worker.
    pub fn is_running(&self, id: Id) -> bool {
        self.active.contains_key(&id)
    }

    /// Shares the last captured output, including an empty result.
    pub fn output(&self, id: Id) -> Option<Arc<str>> {
        self.outputs.get(&id).cloned()
    }

    /// Checks that a progress event still belongs to the running attempt.
    pub fn is_current(&self, run: &Run) -> bool {
        self.active
            .get(&run.id)
            .is_some_and(|(attempt, _)| *attempt == run.attempt)
    }

    /// Stores output from the current attempt and returns its completion notice.
    pub fn complete(&mut self, run: &Run, exit: Exit, bytes: &[u8]) -> Option<Notice> {
        if !self.is_current(run) {
            return None;
        }
        self.active.remove(&run.id);
        if exit == Exit::Cancelled {
            return None;
        }
        let output = format_output(bytes);
        let name = &run.name;
        let failure = exit != Exit::Code(0);
        let text = match exit {
            Exit::Code(0) => format!("{name} finished"),
            Exit::Code(code) => {
                let mut text = format!("{name} failed (exit {code})");
                if let Some(line) = output
                    .rsplit(['\n', '\r'])
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                {
                    text.push_str(": ");
                    text.push_str(&shorten(line, 200));
                }
                text
            }
            Exit::Timeout => format!(
                "{name} stopped after {} min",
                run.invocation.timeout.as_secs() / 60
            ),
            Exit::Start(error) => format!("{name} could not start: {error}"),
            Exit::Cancelled => return None,
        };
        self.outputs.insert(run.id, output.into());
        Some(Notice { text, failure })
    }
}

/// Formats the bounded terminal tail used by the output panel.
pub fn format_output(bytes: &[u8]) -> String {
    let tail = &bytes[bytes.len().saturating_sub(OUTPUT_LIMIT)..];
    let tail = String::from_utf8_lossy(tail).replace("\r\n", "\n");
    ESCAPES.replace_all(&tail, "").into_owned()
}

impl Drop for Scripts {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(all(test, feature = "storage"))]
mod tests {
    use super::*;

    struct Env;
    impl Environment for Env {
        fn home(&self) -> &Path {
            Path::new("/test-home")
        }
        fn shell(&self) -> Option<&Path> {
            Some(Path::new("relative-shell"))
        }
        fn is_directory(&self, path: &Path) -> bool {
            path == self.home() || path == self.home().join("Work")
        }
        fn is_executable(&self, path: &Path) -> bool {
            path == self.home().join("A B/it's.sh")
        }
    }

    #[test]
    fn a_tilde_path_with_extra_slashes_stays_under_home() {
        assert_eq!(
            expand("~//etc/passwd", Env.home()),
            Path::new("/test-home/etc/passwd")
        );
    }

    #[test]
    fn positional_values_are_kept_literal_and_required_fields_block_launch() {
        let row = Row {
            id: Id(1),
            draft: Draft {
                name: "Print an Example".into(),
                script: "printf '%s' \"$1\"".into(),
                arguments: vec![
                    Argument {
                        name: "Text".into(),
                        optional: false,
                    },
                    Argument {
                        name: "Suffix".into(),
                        optional: true,
                    },
                ],
                ..Draft::default()
            },
        };
        let empty = vec![String::new(), String::new()];
        assert_eq!(
            Invocation::with_arguments(&row, &empty, &Env),
            Err(RunError::Arguments)
        );
        let arguments = vec!["hello; example".into(), String::new()];
        let run = Invocation::with_arguments(&row, &arguments, &Env).expect("two arguments");
        assert_eq!(run.arguments, arguments);
        assert_eq!(run.body, row.draft.script);
    }

    #[test]
    fn script_invocation_quotes_paths_and_clamps_timeouts() {
        let mut row = Row {
            id: Id(1),
            draft: Draft {
                name: " Run ".into(),
                script: "~/A B/it's.sh".into(),
                folder: "~/Work".into(),
                timeout_minutes: 0,
                ..Draft::default()
            },
        };
        let invocation = Invocation::prepare(&row, &Env).unwrap();
        assert_eq!(row.title(), Some("Run"));
        assert_eq!(invocation.shell, Path::new("/bin/zsh"));
        assert_eq!(invocation.body, "exec '/test-home/A B/it'\\''s.sh'");
        assert_eq!(invocation.timeout, Duration::from_secs(60));
        assert_eq!(invocation.shell_flags(), "-lc");
        let entry = row.entry().expect("a named script has a launcher row");
        assert_eq!(entry.name, "Run");
        assert_eq!(entry.symbol.as_deref(), Some("terminal"));
        assert_eq!(entry.keywords, ["script", "shell"]);
        row.draft.load_environment = true;
        let invocation = Invocation::prepare(&row, &Env).unwrap();
        assert_eq!(invocation.shell_flags(), "-ilc");
        row.draft.folder = "~/Missing".into();
        assert_eq!(
            Invocation::prepare(&row, &Env),
            Err(RunError::Folder("~/Missing".into()))
        );
        row.draft.folder = "~//Work".into();
        row.draft.script = "~//A B/it's.sh".into();
        let invocation = Invocation::prepare(&row, &Env).unwrap();
        assert_eq!(invocation.folder, Path::new("/test-home/Work"));
        assert_eq!(invocation.body, "exec '/test-home/A B/it'\\''s.sh'");
    }

    #[test]
    fn settings_edits_persist_and_deleted_runs_cannot_restore_output() {
        let mut store = Store::memory();
        let settings = Settings {
            scripts: true,
            ..Settings::default()
        };
        let mut runtime = Scripts::default();
        let row = Scripts::create(&mut store).unwrap();
        assert!(Scripts::search(&store, &settings, "").unwrap().is_empty());
        let draft = Draft {
            name: "  List files ".into(),
            script: "printf x".into(),
            ..Draft::default()
        };
        assert!(Scripts::edit(&mut store, row.id, draft).unwrap());
        let row = Scripts::search(&store, &settings, "shell list")
            .unwrap()
            .remove(0);
        let run = runtime.run(&row, &settings, &Env).unwrap();
        assert!(matches!(
            runtime.run(&row, &settings, &Env),
            Err(RunError::AlreadyRunning(_))
        ));
        let report = runtime
            .complete(
                &run,
                Exit::Code(2),
                b"first\x1b[0m\r\n\x1b[31mlast\x1b[0m\r\n",
            )
            .unwrap();
        assert_eq!(report.text, "List files failed (exit 2): last");
        assert_eq!(runtime.output(row.id).as_deref(), Some("first\nlast\n"));
        let first = runtime.output(row.id).unwrap();
        let second = runtime.output(row.id).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let run = runtime.run(&row, &settings, &Env).unwrap();
        runtime.delete(&mut store, row.id).unwrap();
        assert!(run.cancellation.is_cancelled());
        assert!(runtime.complete(&run, Exit::Code(0), b"late").is_none());
        assert_eq!(runtime.output(row.id), None);
        assert!(Scripts::list(&store).unwrap().is_empty());
    }
}
