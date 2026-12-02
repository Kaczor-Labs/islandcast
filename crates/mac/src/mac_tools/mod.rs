//! Mac Tools on macOS: `defaults`, `chflags` and `killall` for the Finder switches, and an
//! administrator prompt for Touch ID for sudo. Nothing here runs until the user asks.

mod process;

use std::fs;
use std::io;
use std::os::macos::fs::MetadataExt;
use std::path::PathBuf;
use std::time::Duration;

use islandcast_core::mac_tools::{
    BackendError, GLOBAL, PreferenceBackend, SUDO_LOCAL, SudoTouchIdBackend, Value, export_value,
    install_command,
};
use objc2_core_foundation::{
    CFPreferencesAppValueIsForced, CFString, kCFPreferencesAnyApplication,
};

use process::{LIMIT, run};

const DEFAULTS: &str = "/usr/bin/defaults";
/// `UF_HIDDEN` from `<sys/stat.h>`.
const HIDDEN_FLAG: u32 = 0x8000;
/// The administrator prompt waits for a person.
const PROMPT_LIMIT: Duration = Duration::from_secs(300);

/// The real Finder switches.
#[derive(Clone, Copy, Debug, Default)]
pub struct Defaults;

fn library() -> Result<PathBuf, BackendError> {
    std::env::home_dir()
        .map(|home| home.join("Library"))
        .ok_or_else(|| BackendError::Failed("The home folder is unknown.".to_owned()))
}

fn checked(program: &str, args: &[&str]) -> Result<process::Output, BackendError> {
    let output = run(program, args, LIMIT)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(output.failure(program))
    }
}

impl PreferenceBackend for Defaults {
    fn read(&self, domain: &str, key: &str) -> Result<Option<Value>, BackendError> {
        self.export_verify(domain, key)
    }

    fn write(&self, domain: &str, key: &str, value: &Value) -> Result<(), BackendError> {
        let text;
        let (kind, value) = match value {
            Value::Bool(flag) => ("-bool", if *flag { "TRUE" } else { "FALSE" }),
            Value::Integer(number) => {
                text = number.to_string();
                ("-int", text.as_str())
            }
            Value::Real(number) => {
                text = number.to_string();
                ("-float", text.as_str())
            }
            Value::String(string) => ("-string", string.as_str()),
        };
        checked(DEFAULTS, &["write", domain, key, kind, value]).map(drop)
    }

    fn delete(&self, domain: &str, key: &str) -> Result<(), BackendError> {
        let output = run(DEFAULTS, &["delete", domain, key], LIMIT)?;
        if output.status.success() || output.stderr.contains("does not exist") {
            Ok(())
        } else {
            Err(output.failure(DEFAULTS))
        }
    }

    fn export_verify(&self, domain: &str, key: &str) -> Result<Option<Value>, BackendError> {
        export_value(&checked(DEFAULTS, &["export", domain, "-"])?.stdout, key)
    }

    fn is_forced(&self, domain: &str, key: &str) -> bool {
        let key = CFString::from_str(key);
        if domain == GLOBAL {
            // SAFETY: a constant CoreFoundation provides for the life of the process.
            CFPreferencesAppValueIsForced(&key, unsafe { kCFPreferencesAnyApplication })
        } else {
            CFPreferencesAppValueIsForced(&key, &CFString::from_str(domain))
        }
    }

    fn killall_finder(&self) -> Result<(), BackendError> {
        let output = run("/usr/bin/killall", &["Finder"], LIMIT)?;
        // Finder not running is fine: it starts with the new values.
        if output.status.success() || output.stderr.contains("No matching processes") {
            Ok(())
        } else {
            Err(output.failure("killall"))
        }
    }

    fn library_hidden(&self) -> Result<bool, BackendError> {
        fs::symlink_metadata(library()?)
            .map(|metadata| metadata.st_flags() & HIDDEN_FLAG != 0)
            .map_err(|error| BackendError::Failed(format!("~/Library can't be read: {error}")))
    }

    fn chflags_library(&self, hidden: bool) -> Result<(), BackendError> {
        let library = library()?;
        let path = library
            .to_str()
            .ok_or_else(|| BackendError::Failed("The home folder's path isn't text.".to_owned()))?;
        let flag = if hidden { "hidden" } else { "nohidden" };
        checked("/usr/bin/chflags", &[flag, path]).map(drop)
    }
}

/// The real `/etc/pam.d/sudo_local`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SudoLocal;

impl SudoTouchIdBackend for SudoLocal {
    fn read_status(&self) -> Result<Option<String>, BackendError> {
        match fs::read_to_string(SUDO_LOCAL) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(BackendError::Failed(format!(
                "{SUDO_LOCAL} can't be read: {error}"
            ))),
        }
    }

    /// The command goes to AppleScript as an argument, not inside its source, so only the
    /// shell quoting in `install_command` stands between the content and the shell.
    fn apply_with_admin(&self, content: &str) -> Result<(), BackendError> {
        let command = install_command(content);
        let output = run(
            "/usr/bin/osascript",
            &[
                "-e",
                "on run argv",
                "-e",
                "do shell script (item 1 of argv) with administrator privileges",
                "-e",
                "end run",
                "--",
                &command,
            ],
            PROMPT_LIMIT,
        )?;
        if output.status.success() {
            Ok(())
        } else if output.stderr.contains("(-128)") {
            Err(BackendError::Cancelled)
        } else {
            Err(output.failure("osascript"))
        }
    }
}
