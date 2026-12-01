// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Model/FileSearch{Scope,Policy,IgnoreList}.swift.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use glob::{MatchOptions, Pattern};
use serde::{Deserialize, Serialize};

pub const DEFAULT_SCOPES: &[&str] = &["~"];
pub const DEFAULT_IGNORES: &[&str] = &[
    "node_modules",
    ".git",
    ".build",
    "build",
    "dist",
    "target",
    "DerivedData",
    "Pods",
    ".next",
    ".venv",
    "*.photoslibrary",
    "~/.Trash",
    "~/.cache",
    "~/.npm",
    "~/Library/Application Support",
    "~/Library/Caches",
    "~/Library/Containers",
    "~/Library/Developer",
    "~/Library/Group Containers",
    "~/Library/Mail",
    "/Library/Caches",
    "/private/var/folders",
    "**/.claude/worktrees",
    "**/.codex/worktrees",
    "**/.cursor/worktrees",
    "**/.gemini/worktrees",
    "**/.windsurf/worktrees",
    "**/.local/share/opencode/worktree",
    "**/conductor/workspaces",
];

/// Only custom ignores and removed defaults are saved, so shipped defaults can evolve.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub enabled: bool,
    pub show_in_launcher: bool,
    pub include_hidden: bool,
    pub scopes: Vec<String>,
    pub added_ignores: Vec<String>,
    pub removed_defaults: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            show_in_launcher: false,
            include_hidden: false,
            scopes: DEFAULT_SCOPES.iter().map(ToString::to_string).collect(),
            added_ignores: Vec::new(),
            removed_defaults: Vec::new(),
        }
    }
}

impl Preferences {
    pub fn ignore_patterns(&self) -> Vec<String> {
        let mut seen: HashSet<&str> = DEFAULT_IGNORES.iter().copied().collect();
        DEFAULT_IGNORES
            .iter()
            .filter(|rule| {
                !self
                    .removed_defaults
                    .iter()
                    .any(|removed| removed == **rule)
            })
            .map(ToString::to_string)
            .chain(
                self.added_ignores
                    .iter()
                    .filter(|rule| seen.insert(rule))
                    .cloned(),
            )
            .collect()
    }

    pub fn add_ignore(&mut self, value: &str) {
        let value = value.trim();
        if value.is_empty() || value.contains('\0') {
            return;
        }
        if DEFAULT_IGNORES.contains(&value) {
            self.removed_defaults.retain(|rule| rule != value);
        } else if !self.added_ignores.iter().any(|rule| rule == value) {
            self.added_ignores.push(value.to_owned());
        }
    }

    pub fn remove_ignore(&mut self, value: &str) {
        if DEFAULT_IGNORES.contains(&value)
            && !self.removed_defaults.iter().any(|rule| rule == value)
        {
            self.removed_defaults.push(value.to_owned());
        }
        self.added_ignores.retain(|rule| rule != value);
    }

    pub fn add_scope(&mut self, path: &Path, home: &Path) {
        let scope = abbreviate(&normalize(path), home);
        if !self
            .scopes
            .iter()
            .any(|saved| expand(saved, home) == expand(&scope, home))
        {
            self.scopes.push(scope);
        }
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            entry => normalized.push(entry),
        }
    }
    normalized
}

pub fn expand(value: &str, home: &Path) -> PathBuf {
    if value == "~" {
        return home.to_owned();
    }
    normalize(
        &value
            .strip_prefix("~/")
            .map_or_else(|| PathBuf::from(value), |tail| home.join(tail)),
    )
}

pub fn abbreviate(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(tail) if tail.as_os_str().is_empty() => "~".into(),
        Ok(tail) => format!("~/{}", tail.display()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// Serializable crawl request. The same rules apply to the initial crawl and event updates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub home: PathBuf,
    pub roots: Vec<PathBuf>,
    pub ignores: Vec<String>,
    pub include_hidden: bool,
}

impl Policy {
    pub fn new(preferences: &Preferences, home: PathBuf) -> Self {
        let mut roots: Vec<_> = preferences
            .scopes
            .iter()
            .map(|s| expand(s, &home))
            .collect();
        roots.sort();
        roots.dedup();
        let mut folded: Vec<PathBuf> = Vec::new();
        for root in roots {
            if !folded.iter().any(|parent| root.starts_with(parent)) {
                folded.push(root);
            }
        }
        Self {
            home,
            roots: folded,
            ignores: preferences.ignore_patterns(),
            include_hidden: preferences.include_hidden,
        }
    }

    pub fn compile_ignores(&self) -> impl Fn(&str, &Path) -> bool + use<> {
        let patterns: Vec<_> = self
            .ignores
            .iter()
            .filter_map(|raw| {
                let raw = raw.trim();
                if raw.is_empty() || raw.contains('\0') {
                    return None;
                }
                let expanded = raw.strip_prefix("~/").map_or_else(
                    || raw.into(),
                    |tail| self.home.join(tail).to_string_lossy().into_owned(),
                );
                // fnmatch without FNM_PATHNAME treats successive asterisks as one.
                let expanded = regex::Regex::new(r"\*{2,}")
                    .expect("fixed wildcard regex")
                    .replace_all(&expanded, "*")
                    .into_owned();
                let is_path = raw.contains('/');
                let pattern = Pattern::new(&expanded).ok()?;
                Some((is_path, pattern))
            })
            .collect();
        move |name, path| {
            let options = MatchOptions {
                case_sensitive: false,
                require_literal_separator: false,
                require_literal_leading_dot: false,
            };
            patterns.iter().any(|(is_path, pattern)| {
                if *is_path {
                    pattern.matches_path_with(path, options)
                } else {
                    pattern.matches_with(name, options)
                }
            })
        }
    }

    /// Personal files lead other scopes, hidden names rank lower, and bundle contents rank last.
    pub fn prior(&self, path: &Path) -> i32 {
        self.directory_prior(path.parent().unwrap_or(path))
    }

    pub fn directory_prior(&self, path: &Path) -> i32 {
        const SYSTEM: &[&str] = &[
            "System", "Library", "usr", "private", "bin", "sbin", "opt", "cores", "dev", "var",
            "etc", "tmp", "Volumes",
        ];
        const BUNDLES: &[&str] = &[
            "app",
            "appex",
            "framework",
            "bundle",
            "plugin",
            "kext",
            "xpc",
            "photoslibrary",
        ];
        let (path, mut prior) = if let Ok(relative) = path.strip_prefix(&self.home) {
            if let Some(cloud) = [
                "Library/CloudStorage",
                "Library/Mobile Documents/com~apple~CloudDocs",
            ]
            .iter()
            .find_map(|root| relative.strip_prefix(root).ok())
            {
                (cloud, 2)
            } else if relative.starts_with("Library") {
                return 0;
            } else {
                (relative, 2)
            }
        } else {
            let relative = path.strip_prefix("/").unwrap_or(path);
            if relative
                .components()
                .next()
                .is_some_and(|item| SYSTEM.iter().any(|name| item.as_os_str() == *name))
            {
                return 0;
            }
            (relative, 1)
        };
        for part in path.iter() {
            if Path::new(part)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    BUNDLES
                        .iter()
                        .any(|bundle| ext.eq_ignore_ascii_case(bundle))
                })
            {
                return 0;
            }
            if part.to_string_lossy().starts_with('.') {
                prior = 1;
            }
        }
        prior
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_scopes_are_kept_as_settings_but_folded_for_the_crawl() {
        let home = PathBuf::from("/Users/example");
        let mut preferences = Preferences::default();
        preferences.add_scope(&home.join("Documents/../Downloads"), &home);
        preferences.add_scope(&home.join("Downloads"), &home);
        assert_eq!(preferences.scopes, ["~", "~/Downloads"]);
        assert_eq!(Policy::new(&preferences, home.clone()).roots, [home]);
    }

    #[test]
    fn matches_patterns_only_at_their_configured_level() {
        let preferences = Preferences {
            added_ignores: vec!["*.tmp".into(), "**/[Cc]ache/**".into()],
            ..Preferences::default()
        };
        let policy = Policy::new(&preferences, "/Users/example".into());
        let excludes = policy.compile_ignores();
        assert!(excludes("NODE_MODULES", Path::new("/x/NODE_MODULES")));
        assert!(excludes("notes.tmp", Path::new("/x/notes.tmp")));
        assert!(excludes("worktrees", Path::new("/x/.codex/worktrees")));
        assert!(excludes("note", Path::new("/x/cache/note")));
        assert!(excludes(
            "Caches",
            Path::new("/Users/example/Library/Caches")
        ));
        assert!(!excludes("Caches", Path::new("/other/Library/Caches")));
    }

    #[test]
    fn a_removed_default_stays_removed_even_if_it_was_also_added() {
        let mut preferences = Preferences {
            added_ignores: vec![".git".into()],
            ..Preferences::default()
        };
        preferences.remove_ignore(".git");
        assert!(!preferences.ignore_patterns().contains(&".git".into()));
        preferences.add_ignore(".git");
        assert_eq!(preferences.ignore_patterns(), DEFAULT_IGNORES);
    }
}
