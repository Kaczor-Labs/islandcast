//! Touch ID for sudo: the `pam_tid.so` line in `/etc/pam.d/sudo_local`.

use super::{BackendError, Error};

pub const SUDO_LOCAL: &str = "/etc/pam.d/sudo_local";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchIdStatus {
    Enabled,
    NotEnabled,
}

/// Reads and writes `sudo_local`. Only [`SudoTouchIdBackend::apply_with_admin`] needs rights.
pub trait SudoTouchIdBackend {
    /// The file's text, `None` when it does not exist.
    ///
    /// # Errors
    /// The file exists and can't be read.
    fn read_status(&self) -> Result<Option<String>, BackendError>;
    /// Replaces the file with `content` after an administrator prompt.
    ///
    /// # Errors
    /// The prompt was canceled or the write failed.
    fn apply_with_admin(&self, content: &str) -> Result<(), BackendError>;
}

const TOUCH_ID_LINE: &str = "auth       sufficient     pam_tid.so";
const STAGED: &str = "/etc/pam.d/sudo_local.islandcast";

/// Whether a line, comment marks removed by the caller, turns Touch ID on for sudo.
fn enables(line: &str) -> bool {
    let mut words = line.split_whitespace();
    words.next() == Some("auth")
        && words.next() == Some("sufficient")
        && words.next().is_some_and(|module| {
            module
                .rsplit('/')
                .next()
                .is_some_and(|name| name.starts_with("pam_tid.so"))
        })
        && words.next().is_none()
}

/// A commented-out Touch ID line, without its comment marks.
fn commented(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?;
    let rest = rest.trim_start_matches('#').trim_start();
    enables(rest).then_some(rest)
}

pub fn status(content: Option<&str>) -> TouchIdStatus {
    let enabled = content.is_some_and(|text| {
        text.lines()
            .any(|line| !line.trim_start().starts_with('#') && enables(line))
    });
    if enabled {
        TouchIdStatus::Enabled
    } else {
        TouchIdStatus::NotEnabled
    }
}

/// The file with Touch ID on or off. Every other line stays as it was: enabling uncomments
/// the first commented Touch ID line or appends one, disabling comments the active ones out.
pub fn rendered(content: Option<&str>, enable: bool) -> String {
    let Some(text) = content else {
        return if enable {
            format!(
                "# sudo_local: local sudo settings kept across macOS updates.\n{TOUCH_ID_LINE}\n"
            )
        } else {
            String::new()
        };
    };
    if (status(content) == TouchIdStatus::Enabled) == enable {
        return text.to_owned();
    }
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if enable {
        match lines.iter().position(|line| commented(line).is_some()) {
            Some(index) => {
                let line = commented(&lines[index]).unwrap_or(TOUCH_ID_LINE).to_owned();
                lines[index] = line;
            }
            None => lines.push(TOUCH_ID_LINE.to_owned()),
        }
    } else {
        for line in &mut lines {
            if !line.trim_start().starts_with('#') && enables(line) {
                line.insert(0, '#');
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Quotes `text` as one word for `/bin/sh`.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The root shell command that replaces `sudo_local` with `content` in one rename: written
/// beside it, owned by root, mode 644, then moved over it. `/etc/pam.d/sudo` is never named.
pub fn install_command(content: &str) -> String {
    format!(
        "umask 022 && /usr/bin/printf '%s' {content} > {STAGED} && /usr/sbin/chown root:wheel {STAGED} && /bin/chmod 644 {STAGED} && /bin/mv -f {STAGED} {SUDO_LOCAL}",
        content = quoted(content),
    )
}

/// # Errors
/// The file can't be read.
pub fn touch_id_status(backend: &impl SudoTouchIdBackend) -> Result<TouchIdStatus, Error> {
    Ok(status(backend.read_status()?.as_deref()))
}

/// Changes the file only when it says otherwise, then reads it back.
///
/// # Errors
/// Reading, the prompt or the write failed, or the file still says otherwise afterwards.
pub fn set_touch_id(
    backend: &impl SudoTouchIdBackend,
    enable: bool,
) -> Result<TouchIdStatus, Error> {
    let wanted = if enable {
        TouchIdStatus::Enabled
    } else {
        TouchIdStatus::NotEnabled
    };
    let current = backend.read_status()?;
    if status(current.as_deref()) == wanted {
        return Ok(wanted);
    }
    backend.apply_with_admin(&rendered(current.as_deref(), enable))?;
    let now = touch_id_status(backend)?;
    if now == wanted {
        Ok(now)
    } else {
        Err(Error::Refused)
    }
}
