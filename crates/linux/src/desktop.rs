//! Applications from XDG desktop entries (Desktop Entry Specification 1.5) and the argv that
//! launches one. No shell runs: `Exec` is split by the specification's own quoting rules.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use crate::which;

/// One application that `scan` found and did not see shadowed or hidden.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopEntry {
    /// The desktop file ID: the path below `applications` with `/` turned into `-`.
    pub id: String,
    pub file: PathBuf,
    pub name: String,
    pub generic_name: Option<String>,
    pub comment: Option<String>,
    pub keywords: Vec<String>,
    /// `Exec` after the string escapes; `argv` splits it.
    pub exec: String,
    pub icon: Option<String>,
    pub no_display: bool,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
    pub try_exec: Option<String>,
    pub terminal: bool,
    pub path: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExecError {
    #[error("Exec has an unterminated quote")]
    Unterminated,
    #[error("Exec has an unknown field code %{0}")]
    FieldCode(char),
    #[error("Exec names no program")]
    Empty,
    #[error("the entry runs in a terminal and neither uwsm-app nor xdg-terminal-exec is on PATH")]
    NoTerminal,
}

/// What to run, without a shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub argv: Vec<OsString>,
    pub working_dir: Option<PathBuf>,
}

/// The `applications` folders in precedence order: `$XDG_DATA_HOME` (else `$HOME/.local/share`),
/// then each `$XDG_DATA_DIRS` entry (else `/usr/local/share:/usr/share`). Relative entries are
/// ignored, as the base directory specification requires.
pub fn application_dirs(
    data_home: Option<&OsStr>,
    data_dirs: Option<&OsStr>,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let data_home = data_home
        .map(Path::new)
        .filter(|dir| dir.is_absolute())
        .map(Path::to_owned)
        .or_else(|| {
            home.filter(|home| home.is_absolute())
                .map(|home| home.join(".local/share"))
        });
    let system: Vec<PathBuf> = match data_dirs.filter(|dirs| !dirs.is_empty()) {
        Some(dirs) => std::env::split_paths(dirs)
            .filter(|dir| dir.is_absolute())
            .collect(),
        None => vec!["/usr/local/share".into(), "/usr/share".into()],
    };
    let mut seen = HashSet::new();
    data_home
        .into_iter()
        .chain(system)
        .map(|dir| dir.join("applications"))
        .filter(|dir| seen.insert(dir.clone()))
        .collect()
}

/// Every application in `dirs`, earlier folders first. The first file with a given ID wins, so
/// a user's copy with `Hidden=true`, or one that does not parse, hides the system's.
pub fn scan(dirs: &[PathBuf]) -> Vec<DesktopEntry> {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for dir in dirs {
        let mut files = Vec::new();
        collect(dir, "", &mut files);
        files.sort();
        for (id, file) in files {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&file)
                && let Some(entry) = parse(&text, id, file)
            {
                entries.push(entry);
            }
        }
    }
    entries
}

fn collect(dir: &Path, prefix: &str, files: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    for item in read.flatten() {
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        let Ok(kind) = item.file_type() else { continue };
        let path = item.path();
        // Symlinked folders are not followed, so a loop cannot recurse forever.
        if kind.is_dir() {
            collect(&path, &format!("{prefix}{name}-"), files);
        } else if name.ends_with(".desktop") && path.is_file() {
            files.push((format!("{prefix}{name}"), path));
        }
    }
}

/// The `[Desktop Entry]` group of `text` as an application. `None` for another `Type`, a
/// missing `Name` or `Exec`, and `Hidden=true`. Localised keys are skipped.
pub fn parse(text: &str, id: String, file: PathBuf) -> Option<DesktopEntry> {
    let mut group = None;
    let mut fields: Vec<(&str, &str)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if group.is_some() {
                break;
            }
            group = Some(line == "[Desktop Entry]");
            continue;
        }
        if group != Some(true) {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim_end();
            if !key.contains('[') && !fields.iter().any(|(seen, _)| *seen == key) {
                fields.push((key, value.trim_start()));
            }
        }
    }
    let get = |key: &str| fields.iter().find(|(seen, _)| *seen == key).map(|f| f.1);
    let string = |key| get(key).map(unescape).filter(|value| !value.is_empty());
    let list = |key| get(key).map(split_list).unwrap_or_default();
    let flag = |key| get(key) == Some("true");
    if get("Type") != Some("Application") || flag("Hidden") {
        return None;
    }
    Some(DesktopEntry {
        id,
        file,
        name: string("Name")?,
        generic_name: string("GenericName"),
        comment: string("Comment"),
        keywords: list("Keywords"),
        exec: string("Exec")?,
        icon: string("Icon"),
        no_display: flag("NoDisplay"),
        only_show_in: list("OnlyShowIn"),
        not_show_in: list("NotShowIn"),
        try_exec: string("TryExec"),
        terminal: flag("Terminal"),
        path: string("Path").map(PathBuf::from),
    })
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(char) = chars.next() {
        if char != '\\' {
            out.push(char);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            // Unknown escapes stay for the next layer, such as `Exec` quoting.
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    out
}

fn split_list(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut item = String::new();
    let mut chars = value.chars();
    while let Some(char) = chars.next() {
        match char {
            '\\' if chars.as_str().starts_with(';') => {
                chars.next();
                item.push(';');
            }
            // Other escapes, `\\` among them, pass whole to `unescape`.
            '\\' => item.extend(std::iter::once('\\').chain(chars.next())),
            ';' => items.push(std::mem::take(&mut item)),
            other => item.push(other),
        }
    }
    items.push(item);
    items
        .iter()
        .map(|item| unescape(item))
        .filter(|item| !item.is_empty())
        .collect()
}

/// The `XDG_CURRENT_DESKTOP` names, split on `:`.
pub fn current_desktops(value: Option<&OsStr>) -> Vec<String> {
    value
        .and_then(OsStr::to_str)
        .map(|value| {
            value
                .split(':')
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

impl DesktopEntry {
    /// Whether a launcher lists the entry: not `NoDisplay`, shown in one of `desktops`, and its
    /// `TryExec` program, if any, is on `path`.
    pub fn visible(&self, desktops: &[String], path: Option<&OsStr>) -> bool {
        let named = |list: &[String]| list.iter().any(|name| desktops.contains(name));
        !self.no_display
            && (self.only_show_in.is_empty() || named(&self.only_show_in))
            && !named(&self.not_show_in)
            && self
                .try_exec
                .as_ref()
                .is_none_or(|program| which(OsStr::new(program), path).is_some())
    }

    /// `Exec` split into arguments, with no files or URLs: `%f %F %u %U` and the deprecated
    /// codes are removed, `%i` becomes `--icon <Icon>`, `%c` the name, `%k` the entry's file and
    /// `%%` a percent sign.
    ///
    /// # Errors
    ///
    /// An unterminated quote, an unknown field code, or no program at all.
    pub fn argv(&self) -> Result<Vec<String>, ExecError> {
        let mut argv = Vec::new();
        for arg in split_exec(&self.exec)? {
            if arg == "%i" {
                if let Some(icon) = &self.icon {
                    argv.extend(["--icon".to_owned(), icon.clone()]);
                }
                continue;
            }
            let mut out = String::with_capacity(arg.len());
            let mut chars = arg.chars();
            while let Some(char) = chars.next() {
                if char != '%' {
                    out.push(char);
                    continue;
                }
                match chars.next() {
                    Some('%') => out.push('%'),
                    Some('f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm') => {}
                    Some('i') => out.push_str(self.icon.as_deref().unwrap_or_default()),
                    Some('c') => out.push_str(&self.name),
                    Some('k') => out.push_str(&self.file.to_string_lossy()),
                    Some(code) => return Err(ExecError::FieldCode(code)),
                    None => return Err(ExecError::FieldCode(' ')),
                }
            }
            // An argument that was only a removed field code goes away with it.
            if !out.is_empty() || arg.is_empty() {
                argv.push(out);
            }
        }
        if argv.first().is_none_or(String::is_empty) {
            return Err(ExecError::Empty);
        }
        Ok(argv)
    }

    /// The command that starts the entry: under `uwsm-app --` when `uwsm-app` is on `path`, else
    /// the entry's own argv. A terminal entry gets `uwsm-app -T`, else `xdg-terminal-exec`.
    ///
    /// # Errors
    ///
    /// `argv`'s errors, and a terminal entry with neither wrapper on `path`.
    pub fn launch(&self, path: Option<&OsStr>) -> Result<Launch, ExecError> {
        let argv = self.argv()?.into_iter().map(OsString::from);
        let prefix: Vec<OsString> = match which(OsStr::new("uwsm-app"), path) {
            Some(uwsm) if self.terminal => vec![uwsm.into(), "-T".into(), "--".into()],
            Some(uwsm) => vec![uwsm.into(), "--".into()],
            None if self.terminal => vec![
                which(OsStr::new("xdg-terminal-exec"), path)
                    .ok_or(ExecError::NoTerminal)?
                    .into(),
            ],
            None => Vec::new(),
        };
        Ok(Launch {
            argv: prefix.into_iter().chain(argv).collect(),
            working_dir: self.path.clone(),
        })
    }
}

/// Splits `Exec` on unquoted spaces. Inside double quotes a backslash escapes `"`, `` ` ``, `$`
/// and `\`; outside them it escapes any character.
fn split_exec(exec: &str) -> Result<Vec<String>, ExecError> {
    let mut args = Vec::new();
    let mut arg = None::<String>;
    let mut chars = exec.chars();
    while let Some(char) = chars.next() {
        match char {
            ' ' | '\t' | '\n' => args.extend(arg.take()),
            '"' => {
                let arg = arg.get_or_insert_default();
                loop {
                    match chars.next().ok_or(ExecError::Unterminated)? {
                        '"' => break,
                        '\\' => match chars.next().ok_or(ExecError::Unterminated)? {
                            next @ ('"' | '`' | '$' | '\\') => arg.push(next),
                            next => arg.extend(['\\', next]),
                        },
                        other => arg.push(other),
                    }
                }
            }
            '\\' => arg
                .get_or_insert_default()
                .push(chars.next().unwrap_or('\\')),
            other => arg.get_or_insert_default().push(other),
        }
    }
    args.extend(arg);
    Ok(args)
}

#[cfg(test)]
mod tests;
