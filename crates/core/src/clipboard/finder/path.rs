// Ported from Vorssaint Utils faada18 (GPL-3.0-or-later) for Gecko tab copying.
// Sources/Vorssaint/Services/QuickTools/PastePlainService.swift and
// Sources/Vorssaint/Services/CommandBar/CommandBarMenus.swift.

use thiserror::Error;

use super::super::{Board, BoardWrite, WriteOrigin, clean_web_link, local_path};

const FINDER: &str = "com.apple.finder";

/// How to obtain a scriptable browser's active page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    Safari,
    Chromium,
}

/// An Accessibility window to read, ordered by keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Focused,
    Main,
}

/// Foreground application that the Copy Path command should read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyPathTarget {
    pub pid: i32,
    pub bundle_id: Option<String>,
}

/// Failure reported by the Copy Path command or its platform adapter.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum CopyPathError {
    #[error("copy path is off")]
    Disabled,
    #[error("allow automation access for Finder")]
    FinderAutomation,
    #[error("allow automation access for the browser")]
    BrowserAutomation,
    #[error("allow accessibility access to read the front document")]
    Accessibility,
    #[error("could not read a supported path or URL")]
    Unavailable,
    #[error("could not copy to clipboard")]
    Write,
}

/// Platform reads used by Copy Path.
pub trait CopyPathReader {
    /// Returns Finder's paths or local file URLs in selection order.
    fn finder_selection(&mut self) -> Result<Vec<String>, CopyPathError>;
    /// Returns the front Finder folder, if present.
    fn finder_folder(&mut self) -> Result<Option<String>, CopyPathError>;
    /// Returns the active address from a scriptable browser.
    fn browser_address(
        &mut self,
        bundle: &str,
        kind: Browser,
    ) -> Result<Option<String>, CopyPathError>;
    /// Returns a Gecko browser's focused or first usable web area's URL.
    fn web_area(&mut self, pid: i32) -> Result<Option<String>, CopyPathError>;
    /// Returns one window's first Accessibility document value.
    fn document(&mut self, pid: i32, window: Window) -> Result<Option<String>, CopyPathError>;
    /// Returns the count of selected Gecko tabs.
    fn selected_tabs(&mut self, pid: i32) -> Result<usize, CopyPathError>;
    /// Reads the clipboard value written by Gecko's native Copy Links.
    fn browser_copy(&mut self, pid: i32) -> Result<Option<String>, CopyPathError>;
}

/// Text to write and the number of links copied from a tab selection, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyPathResult {
    pub text: String,
    pub links: Option<usize>,
}

/// Identifies the latest requested Copy Path operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyPathToken(u64);

/// Replaces pending Copy Path requests without letting them overwrite the latest result.
#[derive(Debug, Default)]
pub struct CopyPath {
    serial: u64,
    active: Option<CopyPathToken>,
}

impl CopyPath {
    /// Starts a new command and invalidates any earlier reads.
    pub fn begin(
        &mut self,
        settings: &super::super::Settings,
    ) -> Result<CopyPathToken, CopyPathError> {
        if !settings.switches.contains(&super::super::Switch::CopyPath) {
            return Err(CopyPathError::Disabled);
        }
        self.serial = self.serial.wrapping_add(1);
        let token = CopyPathToken(self.serial);
        self.active = Some(token);
        Ok(token)
    }

    /// Checks whether a worker still belongs to the newest Copy Path request.
    pub fn accepts(&self, token: CopyPathToken) -> bool {
        self.active == Some(token)
    }

    /// Cancels a pending Copy Path command without writing.
    pub fn cancel(&mut self) {
        self.active = None;
    }

    /// Reads the requested app, resolving paths and cleaning URLs in source priority order.
    pub fn resolve(
        target: &CopyPathTarget,
        home: &str,
        reader: &mut impl CopyPathReader,
    ) -> Result<CopyPathResult, CopyPathError> {
        let bundle = target.bundle_id.as_deref().unwrap_or_default();
        if bundle == FINDER {
            let paths: Vec<_> = reader
                .finder_selection()?
                .iter()
                .filter_map(|raw| fold_path(raw, home))
                .collect();
            let text = if !paths.is_empty() {
                paths.join("\n")
            } else {
                reader
                    .finder_folder()?
                    .and_then(|folder| fold_path(&folder, home))
                    .ok_or(CopyPathError::Unavailable)?
            };
            return Ok(single(text));
        }
        if is_gecko(bundle) {
            let page = reader
                .web_area(target.pid)?
                .and_then(|raw| document(&raw, home));
            match selected_tab_links(target.pid, page.as_deref(), reader) {
                Ok(Some(links)) => return Ok(links),
                Err(
                    CopyPathError::Accessibility
                    | CopyPathError::FinderAutomation
                    | CopyPathError::BrowserAutomation,
                ) => {
                    return Err(CopyPathError::Accessibility);
                }
                _ => {}
            }
            if let Some(page) = page {
                return Ok(single(page));
            }
        }
        if let Some(kind) = browser(bundle)
            && let Some(link) = reader
                .browser_address(bundle, kind)?
                .as_deref()
                .and_then(clean_web_link)
        {
            return Ok(single(link));
        }
        for window in [Window::Focused, Window::Main] {
            if let Some(raw) = reader
                .document(target.pid, window)?
                .filter(|raw| !raw.is_empty())
            {
                return document(&raw, home)
                    .map(single)
                    .ok_or(CopyPathError::Unavailable);
            }
        }
        Err(CopyPathError::Unavailable)
    }

    /// Copies the latest result as an ordinary clipboard write.
    pub fn finish(
        &mut self,
        token: CopyPathToken,
        result: CopyPathResult,
        board: &mut impl Board,
    ) -> Result<Option<CopyPathResult>, CopyPathError> {
        if self.active != Some(token) {
            return Ok(None);
        }
        self.active = None;
        board
            .write(
                &BoardWrite::Text(result.text.clone()),
                WriteOrigin::Ordinary,
            )
            .map_err(|_| CopyPathError::Write)?;
        Ok(Some(result))
    }
}

fn single(text: String) -> CopyPathResult {
    CopyPathResult { text, links: None }
}

fn selected_tab_links(
    pid: i32,
    active: Option<&str>,
    reader: &mut impl CopyPathReader,
) -> Result<Option<CopyPathResult>, CopyPathError> {
    let count = reader.selected_tabs(pid)?;
    if count < 2 {
        return Ok(None);
    }
    let Some(copied) = reader.browser_copy(pid)? else {
        return Ok(None);
    };
    let lines = || copied.lines().map(str::trim);
    let mut links: Vec<_> = lines().filter_map(clean_web_link).collect();
    if links.is_empty() && active.is_none() {
        links = lines()
            .filter(|line| local_path(line).is_some())
            .map(str::to_owned)
            .collect();
    }
    if links.is_empty()
        || links.len() > count
        || active
            .and_then(clean_web_link)
            .is_some_and(|active| !links.contains(&active))
    {
        return Ok(None);
    }
    Ok(Some(CopyPathResult {
        links: Some(links.len()),
        text: links.join("\n"),
    }))
}

fn document(input: &str, home: &str) -> Option<String> {
    fold_path(input, home).or_else(|| clean_web_link(input))
}

fn fold_path(input: &str, home: &str) -> Option<String> {
    let path = local_path(input)?;
    let path = path.trim_end_matches('/');
    let home = home.trim_end_matches('/');
    Some(if path.is_empty() {
        "/".into()
    } else if home.is_empty() {
        path.into()
    } else if path == home {
        "~".into()
    } else if let Some(suffix) = path
        .strip_prefix(home)
        .filter(|suffix| suffix.starts_with('/'))
    {
        format!("~{suffix}")
    } else {
        path.into()
    })
}

fn browser(bundle: &str) -> Option<Browser> {
    match bundle {
        "com.apple.Safari" | "com.apple.SafariTechnologyPreview" => Some(Browser::Safari),
        "com.google.Chrome"
        | "com.google.Chrome.canary"
        | "org.chromium.Chromium"
        | "com.brave.Browser"
        | "com.microsoft.edgemac"
        | "company.thebrowser.Browser"
        | "com.vivaldi.Vivaldi"
        | "com.operasoftware.Opera" => Some(Browser::Chromium),
        _ => None,
    }
}

fn is_gecko(bundle: &str) -> bool {
    matches!(
        bundle,
        "org.mozilla.firefox"
            | "org.mozilla.firefoxdeveloperedition"
            | "org.mozilla.nightly"
            | "app.zen-browser.zen"
            | "io.gitlab.librewolf-community"
            | "net.waterfox.waterfox"
            | "one.ablaze.floorp"
    )
}
