//! Wayland command-line tools with strict argv and no shell: the clipboard through `wl-copy`
//! and `wl-paste`, text from a screen region through `slurp`, `grim` and `tesseract`, and a
//! colour through `hyprpicker`. Each call blocks until its tool exits, so run it off the
//! interface thread.
//!
//! Volume, brightness and the paste keystroke are built as a `Command` for the host to run as
//! a `process::Job`: Omarchy's own scripts when they are installed, so its overlay shows the
//! change, else `wpctl`, `brightnessctl` and `wtype`. Screenshots and Capture Text go through
//! Omarchy 4.6's `omarchy-capture-screenshot` and `omarchy-capture-text` the same way, else
//! `slurp`, `grim` and `tesseract` here.

use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use islandcast_core::capture::{Color, ColorFormat};

use crate::hyprland::Hyprland;
use crate::which;

/// One volume or brightness change. `Raise` and `Lower` are the tool's own step; `By` is a
/// relative change in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Raise,
    Lower,
    MuteToggle,
    By(i32),
}

/// The step that takes the volume from `current` to `target` percent, as Set Volume needs
/// with Omarchy's script, which only moves relative to the current level.
pub fn volume_step(current: u32, target: u32) -> Option<Step> {
    let change = i64::from(target) - i64::from(current);
    (change != 0).then(|| Step::By(change.clamp(-1000, 1000) as i32))
}

/// The volume in percent from `pactl get-sink-volume` (the channels' average) or from
/// `wpctl get-volume` (a fraction, `[MUTED]` ignored).
pub fn parse_volume(output: &str) -> Option<u32> {
    let line = output
        .lines()
        .find(|line| line.trim_start().starts_with("Volume:"))?;
    let percents: Vec<u32> = line
        .split_whitespace()
        .filter_map(|word| word.strip_suffix('%')?.parse().ok())
        .collect();
    if !percents.is_empty() {
        let sum: u64 = percents.iter().map(|value| u64::from(*value)).sum();
        let count = percents.len() as u64;
        return u32::try_from((sum + count / 2) / count).ok();
    }
    let fraction: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    (fraction.is_finite() && fraction >= 0.0).then(|| (fraction * 100.0).round() as u32)
}

/// Folders where `tesseract` may keep its language data: `TESSDATA_PREFIX` first, then the
/// Arch and Debian locations.
pub fn tessdata_dirs(prefix: Option<&OsStr>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(prefix) = prefix.filter(|prefix| !prefix.is_empty()) {
        dirs.push(PathBuf::from(prefix));
        dirs.push(Path::new(prefix).join("tessdata"));
    }
    dirs.extend(
        [
            "/usr/share/tessdata",
            "/usr/share/tesseract-ocr/5/tessdata",
            "/usr/share/tesseract-ocr/4.00/tessdata",
        ]
        .map(PathBuf::from),
    );
    dirs
}

/// Capture Text's default language: `eng+pol` when Polish data is installed, else `eng`.
pub fn ocr_language(dirs: &[PathBuf]) -> &'static str {
    if dirs.iter().any(|dir| dir.join("pol.traineddata").is_file()) {
        "eng+pol"
    } else {
        "eng"
    }
}

/// What `omarchy-capture-screenshot` lets the user pick, in its own words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotArea {
    /// A free region with windows and monitors hinted; a click takes the one under it.
    Smart,
    Region,
    /// A monitor or window rectangle.
    Windows,
    /// The focused monitor, without a pick.
    Fullscreen,
}

/// Where `omarchy-capture-screenshot` puts the shot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotOutput {
    Copy,
    Save,
}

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
        let Some(png) = self.screenshot_region()? else {
            return Ok(None);
        };
        let read = self.run(
            "tesseract",
            &[
                OsStr::new("stdin"),
                OsStr::new("stdout"),
                OsStr::new("-l"),
                OsStr::new(language),
            ],
            Some(&png),
        )?;
        if !read.status.success() {
            return Err(failure("tesseract", &read));
        }
        Ok(Some(
            String::from_utf8_lossy(&read.stdout).trim().to_owned(),
        ))
    }

    /// The PNG of a region the user selects with `slurp`, captured by `grim`. `None` when the
    /// selection is cancelled.
    ///
    /// # Errors
    ///
    /// A tool is missing or fails, or `slurp` prints no region.
    pub fn screenshot_region(&self) -> io::Result<Option<Vec<u8>>> {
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
        Ok(Some(still.stdout))
    }

    /// `omarchy-capture-screenshot <area> <copy|save>`, which hands the shot to Omasnap with
    /// its notification. `None` without Omarchy 4.6, whose older `omarchy-cmd-screenshot` is
    /// gone; the host then captures with `screenshot_region`.
    pub fn omarchy_screenshot_command(
        &self,
        area: ScreenshotArea,
        output: ShotOutput,
    ) -> Option<Command> {
        let area = match area {
            ScreenshotArea::Smart => "smart",
            ScreenshotArea::Region => "region",
            ScreenshotArea::Windows => "windows",
            ScreenshotArea::Fullscreen => "fullscreen",
        };
        let output = match output {
            ShotOutput::Copy => "copy",
            ShotOutput::Save => "save",
        };
        self.command("omarchy-capture-screenshot", &[area, output])
            .ok()
    }

    /// `omarchy-capture-text`, which reads a region the user selects in `language` (its
    /// `OMARCHY_OCR_LANGS`), puts the text on the clipboard and notifies; it prints nothing.
    /// `None` without Omarchy 4.6; the host then calls `recognize_region`.
    pub fn omarchy_text_command(&self, language: &str) -> Option<Command> {
        let mut command = self.command("omarchy-capture-text", &[]).ok()?;
        command.env("OMARCHY_OCR_LANGS", language);
        Some(command)
    }

    /// `recognize_region` in the default language of `ocr_language`.
    ///
    /// # Errors
    ///
    /// As for `recognize_region`.
    pub fn recognize_region_default(&self) -> io::Result<Option<String>> {
        let dirs = tessdata_dirs(std::env::var_os("TESSDATA_PREFIX").as_deref());
        self.recognize_region(ocr_language(&dirs))
    }

    fn command(&self, name: &str, args: &[&str]) -> io::Result<Command> {
        let mut command = Command::new(self.find(name)?);
        command.args(args);
        Ok(command)
    }

    /// `omarchy-audio-output-volume`, which also shows Omarchy's overlay, else `wpctl` on the
    /// default sink, never above 100%.
    ///
    /// # Errors
    ///
    /// `By(0)`, or neither tool on `PATH`.
    pub fn volume_command(&self, step: Step) -> io::Result<Command> {
        if step == Step::By(0) {
            return Err(io::Error::new(ErrorKind::InvalidInput, "no volume change"));
        }
        if let Ok(omarchy) = self.find("omarchy-audio-output-volume") {
            let arg = match step {
                Step::Raise => "raise".to_owned(),
                Step::Lower => "lower".to_owned(),
                Step::MuteToggle => "mute-toggle".to_owned(),
                Step::By(change) => format!("{change:+}"),
            };
            let mut command = Command::new(omarchy);
            command.arg(arg);
            return Ok(command);
        }
        const SINK: &str = "@DEFAULT_AUDIO_SINK@";
        let set = |amount: String| self.command("wpctl", &["set-volume", "-l", "1", SINK, &amount]);
        match step {
            Step::Raise => set("5%+".into()),
            Step::Lower => set("5%-".into()),
            Step::MuteToggle => self.command("wpctl", &["set-mute", SINK, "toggle"]),
            Step::By(change) if change > 0 => set(format!("{change}%+")),
            Step::By(change) => set(format!("{}%-", change.unsigned_abs())),
        }
    }

    /// The command whose output `parse_volume` reads: `pactl`, else `wpctl`, in the C locale.
    ///
    /// # Errors
    ///
    /// Neither tool on `PATH`.
    pub fn volume_read_command(&self) -> io::Result<Command> {
        let mut command = self
            .command("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])
            .or_else(|_| self.command("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]))?;
        // `pactl` translates its labels and a locale may write a decimal comma.
        command.env("LC_ALL", "C");
        Ok(command)
    }

    /// `omarchy-brightness-display`, which also shows Omarchy's overlay, else `brightnessctl`,
    /// both with `brightnessctl`'s `+N%` and `N%-`. `Raise` and `Lower` move 5%.
    ///
    /// # Errors
    ///
    /// `MuteToggle` or `By(0)`, or neither tool on `PATH`.
    pub fn brightness_command(&self, step: Step) -> io::Result<Command> {
        let change = match step {
            Step::Raise => 5,
            Step::Lower => -5,
            Step::By(change) if change != 0 => change,
            _ => {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "not a brightness change",
                ));
            }
        };
        let amount = if change > 0 {
            format!("+{change}%")
        } else {
            format!("{}%-", change.unsigned_abs())
        };
        self.command("omarchy-brightness-display", &[&amount])
            .or_else(|_| self.command("brightnessctl", &["set", &amount]))
    }

    /// Pastes into the focused window. On Omarchy, given its Hyprland, this dispatches
    /// `o.universal_paste` and returns `None`; elsewhere, or when Hyprland refuses, it returns
    /// `wtype -M ctrl v -m ctrl` for the host to run.
    ///
    /// # Errors
    ///
    /// The fallback is needed and `wtype` is not on `PATH`.
    pub fn universal_paste(&self, omarchy: Option<&Hyprland>) -> io::Result<Option<Command>> {
        if omarchy.is_some_and(|hyprland| hyprland.dispatch("o.universal_paste", "").is_ok()) {
            return Ok(None);
        }
        self.command("wtype", &["-M", "ctrl", "v", "-m", "ctrl"])
            .map(Some)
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

#[cfg(test)]
mod tests;
