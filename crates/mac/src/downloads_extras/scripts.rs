//! The macOS login-shell environment and cancellable script worker.

use std::env;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use islandcast_core::downloads_extras::scripts::{Environment, Exit, OUTPUT_LIMIT, Run};

use super::{executable, process};

/// The shell and home directory used to resolve a saved script command.
#[derive(Clone, Debug)]
pub struct Shell {
    home: PathBuf,
    shell: Option<PathBuf>,
}

impl Shell {
    /// Reads the current user's home and configured shell from the process environment.
    pub fn current() -> io::Result<Self> {
        let home = env::home_dir()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "home directory unavailable"))?;
        Ok(Self {
            home,
            shell: env::var_os("SHELL").map(PathBuf::from),
        })
    }
}

impl Environment for Shell {
    fn home(&self) -> &Path {
        &self.home
    }
    fn shell(&self) -> Option<&Path> {
        self.shell.as_deref()
    }
    fn is_directory(&self, path: &Path) -> bool {
        path.is_dir()
    }
    fn is_executable(&self, path: &Path) -> bool {
        executable(path)
    }
}

/// Runs a prepared script off the UI thread, collecting combined output in write order.
pub fn execute(run: &Run, line: impl FnMut(&str)) -> (Exit, Vec<u8>) {
    let invocation = &run.invocation;
    let mut script_file = None;
    let mut command = if invocation.body.starts_with("#!") {
        use std::{io::Write, os::unix::fs::PermissionsExt};

        let result = (|| {
            let mut file = tempfile::NamedTempFile::new()?;
            file.write_all(invocation.body.as_bytes())?;
            file.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o700))?;
            file.into_temp_path().keep().map_err(std::io::Error::from)
        })();
        let path = match result {
            Ok(path) => path,
            Err(error) => return (Exit::Start(error.to_string()), Vec::new()),
        };
        let command = Command::new(&path);
        script_file = Some(path);
        command
    } else {
        let mut command = Command::new(&invocation.shell);
        let flags = if invocation.load_environment {
            "-lic"
        } else {
            "-c"
        };
        command.args([flags, &invocation.body, "Islandcast"]);
        command
    };
    command
        .args(&invocation.arguments)
        .env("ISLANDCAST", "1")
        .stdin(std::process::Stdio::null())
        .current_dir(&invocation.folder);
    let result = process::run(
        &mut command,
        invocation.timeout,
        &run.cancellation,
        process::Capture::CombinedTail(OUTPUT_LIMIT),
        line,
    );
    if let Some(path) = script_file {
        let _ = std::fs::remove_file(path);
    }
    let exit = match result.status {
        Ok(status) => Exit::Code(
            status
                .code()
                .or_else(|| status.signal().map(|signal| 128 + signal))
                .unwrap_or(1),
        ),
        Err(process::Error::Cancelled) => Exit::Cancelled,
        Err(process::Error::Timeout) => Exit::Timeout,
        Err(error) => Exit::Start(error.to_string()),
    };
    (exit, result.stdout)
}
