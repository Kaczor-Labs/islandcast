//! Wayland command-line tools with strict argv and no shell: the clipboard through `wl-copy`
//! and `wl-paste`, text from a screen region through `slurp`, `grim` and `tesseract`, and a
//! colour through `hyprpicker`. Each call blocks until its tool exits, so run it off the
//! interface thread.

use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind, Write};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use islandcast_core::capture::{Color, ColorFormat};

use crate::which;

/// The `PATH` the tools are looked up on.
#[derive(Clone, Debug)]
pub struct Tools {
    path: Option<OsString>,
}

impl Tools {
    pub fn from_env() -> Self {
        Self::with_path(std::env::var_os("PATH"))
    }

    pub fn with_path(path: Option<OsString>) -> Self {
        Self { path }
    }

    fn find(&self, name: &str) -> io::Result<PathBuf> {
        which(OsStr::new(name), self.path.as_deref())
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, format!("{name} is not on PATH")))
    }

    fn run(&self, name: &str, args: &[&OsStr], input: Option<&[u8]>) -> io::Result<Output> {
        let mut child = Command::new(self.find(name)?)
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take();
        // The tool may write output before it has read all input, so input goes from a thread.
        std::thread::scope(|scope| {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                scope.spawn(move || stdin.write_all(input));
            }
            child.wait_with_output()
        })
    }

    /// Puts `data` on the clipboard, as `mime` when given.
    ///
    /// # Errors
    ///
    /// `wl-copy` is missing or fails.
    pub fn copy(&self, data: &[u8], mime: Option<&str>) -> io::Result<()> {
        let mut args: Vec<&OsStr> = Vec::new();
        if let Some(mime) = mime {
            args.extend([OsStr::new("--type"), OsStr::new(mime)]);
        }
        let mut child = Command::new(self.find("wl-copy")?)
            .args(&args)
            .stdin(Stdio::piped())
            // `wl-copy` forks a server that keeps serving the selection. Captured output would
            // stay open in that server, so nothing here waits on it.
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let written = child.stdin.take().map(|mut stdin| stdin.write_all(data));
        let status = child.wait()?;
        written.transpose()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("wl-copy failed: {status}")))
        }
    }

    /// The clipboard as `mime` when given, without a newline added. `None` when it is empty.
    ///
    /// # Errors
    ///
    /// `wl-paste` is missing or fails for another reason, such as an offered type missing.
    pub fn paste(&self, mime: Option<&str>) -> io::Result<Option<Vec<u8>>> {
        let mut args = vec![OsStr::new("--no-newline")];
        if let Some(mime) = mime {
            args.extend([OsStr::new("--type"), OsStr::new(mime)]);
        }
        let output = self.run("wl-paste", &args, None)?;
        if output.status.success() {
            return Ok(Some(output.stdout));
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("Nothing is copied") || stderr.contains("No selection") {
            return Ok(None);
        }
        Err(failure("wl-paste", &output))
    }

    /// The types the clipboard offers, empty when nothing is copied.
    ///
    /// # Errors
    ///
    /// As for `paste`.
    pub fn clipboard_types(&self) -> io::Result<Vec<String>> {
        let output = self.run("wl-paste", &[OsStr::new("--list-types")], None)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("Nothing is copied") || stderr.contains("No selection") {
                return Ok(Vec::new());
            }
            return Err(failure("wl-paste", &output));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// The text in a region the user selects with `slurp`, captured by `grim` and read by
    /// `tesseract` in `language`, such as `eng`. `None` when the selection is cancelled.
    ///
    /// # Errors
    ///
    /// A tool is missing or fails, or `slurp` prints no region.
    pub fn recognize_region(&self, language: &str) -> io::Result<Option<String>> {
        let selected = self.run("slurp", &[], None)?;
        if !selected.status.success() {
            return Ok(None);
        }
        let region = String::from_utf8_lossy(&selected.stdout).trim().to_owned();
        if region.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "slurp printed no region",
            ));
        }
        let still = self.run(
            "grim",
            &[OsStr::new("-g"), OsStr::new(&region), OsStr::new("-")],
            None,
        )?;
        if !still.status.success() || still.stdout.is_empty() {
            return Err(failure("grim", &still));
        }
        let read = self.run(
            "tesseract",
            &[
                OsStr::new("stdin"),
                OsStr::new("stdout"),
                OsStr::new("-l"),
                OsStr::new(language),
            ],
            Some(&still.stdout),
        )?;
        if !read.status.success() {
            return Err(failure("tesseract", &read));
        }
        Ok(Some(
            String::from_utf8_lossy(&read.stdout).trim().to_owned(),
        ))
    }

    /// The colour the user picks with `hyprpicker`, as `#RRGGBB` like the macOS eyedropper.
    /// `None` when the pick is cancelled.
    ///
    /// # Errors
    ///
    /// `hyprpicker` is missing, or prints something that is not a six-digit colour.
    pub fn pick_color(&self) -> io::Result<Option<String>> {
        let output = self.run("hyprpicker", &[OsStr::new("--format=hex")], None)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let Some(last) = stdout.lines().map(str::trim).rfind(|line| !line.is_empty()) else {
            return Ok(None);
        };
        if !output.status.success() {
            return Ok(None);
        }
        parse_hex(last)
            .map(Some)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, format!("not a colour: {last}")))
    }
}

/// `#rrggbb` in either case, formatted as core formats a picked colour.
pub fn parse_hex(text: &str) -> Option<String> {
    Color::from_hex(text.trim()).map(|color| color.format(ColorFormat::Hex))
}

fn failure(name: &str, output: &Output) -> io::Error {
    let stderr = String::from_utf8_lossy(&output.stderr);
    io::Error::other(format!(
        "{name} failed ({}): {}",
        output.status,
        stderr.trim()
    ))
}
