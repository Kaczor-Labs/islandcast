// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Model/FileSearchIgnoreList.swift.

use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use islandcast_core::file_search::Policy;

// Darwin's fnmatch.h. Without FNM_PATHNAME the wildcards also match slashes.
const FNM_CASEFOLD: libc::c_int = 0x10;

#[derive(Default)]
pub(super) struct Ignores {
    names: Vec<CString>,
    globs: Vec<CString>,
    paths: Vec<(CString, Option<CString>)>,
}

impl Ignores {
    pub fn new(policy: &Policy) -> Self {
        let mut ignores = Self::default();
        for rule in &policy.ignores {
            let rule = rule.trim();
            if rule.is_empty() {
                continue;
            }
            if rule.contains('/') {
                let expanded = rule.strip_prefix("~/").map_or_else(
                    || rule.to_owned(),
                    |tail| format!("{}/{tail}", policy.home.display()),
                );
                if let Ok(pattern) = CString::new(expanded) {
                    let tail = (!rule.contains(['[', '\\']))
                        .then(|| rule.rsplit('/').next())
                        .flatten()
                        .filter(|tail| !tail.is_empty() && !wildcards(tail))
                        .and_then(|tail| CString::new(tail).ok());
                    ignores.paths.push((pattern, tail));
                }
            } else if let Ok(pattern) = CString::new(rule) {
                if wildcards(rule) {
                    ignores.globs.push(pattern);
                } else {
                    ignores.names.push(pattern);
                }
            }
        }
        ignores
    }

    pub fn excludes(&self, name: &CStr, path: impl FnOnce() -> PathBuf) -> bool {
        if self.names.iter().any(|pattern| same_name(name, pattern))
            || self.globs.iter().any(|pattern| matches(name, pattern))
        {
            return true;
        }
        let mut candidates = self
            .paths
            .iter()
            .filter(|(_, tail)| tail.as_ref().is_none_or(|tail| same_name(name, tail)));
        let Some((first, _)) = candidates.next() else {
            return false;
        };
        let path = path();
        let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        matches(&path, first) || candidates.any(|(pattern, _)| matches(&path, pattern))
    }
}

fn wildcards(rule: &str) -> bool {
    rule.contains(['*', '?', '['])
}

fn same_name(candidate: &CStr, pattern: &CStr) -> bool {
    // SAFETY: Both C strings live through the comparison.
    candidate.to_bytes().len() == pattern.to_bytes().len()
        && unsafe { libc::strcasecmp(candidate.as_ptr(), pattern.as_ptr()) == 0 }
}

fn matches(candidate: &CStr, pattern: &CStr) -> bool {
    // SAFETY: Both C strings live through the call and flags use the Darwin ABI.
    unsafe { libc::fnmatch(pattern.as_ptr(), candidate.as_ptr(), FNM_CASEFOLD) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use islandcast_core::file_search::Preferences;
    use std::cell::Cell;

    #[test]
    fn path_patterns_skip_constructing_unrelated_paths() {
        let preferences = Preferences {
            added_ignores: vec!["**/[Cc]ache/**".into()],
            ..Preferences::default()
        };
        let mut policy = Policy::new(&preferences, "/Users/example".into());
        policy.ignores.truncate(policy.ignores.len() - 1);
        let ignores = Ignores::new(&policy);
        let calls = Cell::new(0);
        assert!(!ignores.excludes(c"report.txt", || {
            calls.set(calls.get() + 1);
            "/Users/example/Documents/report.txt".into()
        }));
        assert_eq!(calls.get(), 0);
        assert!(ignores.excludes(c"NODE_MODULES", || unreachable!(
            "literal names need no path"
        )));
        assert!(ignores.excludes(c"worktrees", || "/nested/.codex/worktrees".into()));
        let ignores = Ignores::new(&Policy::new(&preferences, "/Users/example".into()));
        assert!(ignores.excludes(c"note", || "/some/Cache/folder/note".into()));
    }
}
