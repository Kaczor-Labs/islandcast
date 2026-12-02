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
    /// Reads the user's home and prefers the environment shell over the account shell.
    pub fn current() -> io::Result<Self> {
        Self::with_shell(env::var_os("SHELL").map(PathBuf::from))
    }

    fn with_shell(configured: Option<PathBuf>) -> io::Result<Self> {
        let home = env::home_dir()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "home directory unavailable"))?;
        Ok(Self {
            home,
            shell: configured
                .filter(|path| path.is_absolute())
                .or_else(account_shell),
        })
    }
}

fn account_shell() -> Option<PathBuf> {
    use std::{ffi::CStr, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    let mut record = MaybeUninit::<libc::passwd>::uninit();
    let mut result = std::ptr::null_mut();
    let mut buffer = vec![0; 1024];
    loop {
        // SAFETY: the record, result pointer and buffer are writable and valid for the call.
        let status = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                record.as_mut_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::ERANGE && buffer.len() < 64 * 1024 {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if status != 0 || result.is_null() {
            return None;
        }
        // SAFETY: a successful lookup initialized the record; pw_shell refers to the live buffer.
        let shell = unsafe { record.assume_init().pw_shell };
        if shell.is_null() {
            return None;
        }
        // SAFETY: getpwuid_r supplies a null-terminated shell path on success.
        let path = Path::new(std::ffi::OsStr::from_bytes(
            unsafe { CStr::from_ptr(shell) }.to_bytes(),
        ));
        return path.is_absolute().then(|| path.to_owned());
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

        let result: io::Result<tempfile::TempPath> = (|| {
            let mut file = tempfile::NamedTempFile::new()?;
            file.write_all(invocation.body.as_bytes())?;
            file.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o700))?;
            Ok(file.into_temp_path())
        })();
        let path = match result {
            Ok(path) => path,
            Err(error) => return (Exit::Start(error.to_string()), Vec::new()),
        };
        let command = Command::new(path.as_os_str());
        script_file = Some(path);
        command
    } else {
        let mut command = Command::new(&invocation.shell);
        command.args([invocation.shell_flags(), &invocation.body, "Islandcast"]);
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
    drop(script_file);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_login_environment_uses_the_account_shell() {
        let expected = account_shell().expect("the test account has a shell");
        assert_eq!(
            Shell::with_shell(None).unwrap().shell(),
            Some(expected.as_path())
        );
        assert_eq!(
            Shell::with_shell(Some("/bin/zsh".into())).unwrap().shell(),
            Some(Path::new("/bin/zsh"))
        );
    }
}
