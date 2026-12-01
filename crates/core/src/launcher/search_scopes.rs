// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/SearchScopes.swift (`defaults`, `abbreviate`, `expand`,
// `normalize`). Tests ported from Tests/ScopesTests.swift at the same commit.
// AGPL-3.0-or-later.
//
// Changed in the port: the home folder is passed in instead of read from the system, so the
// rules run anywhere. Walking the folders for applications stays with the scan that reads them.

//! The folders and single applications the launcher looks for applications in.

use std::collections::HashSet;

/// Seeded on a fresh install. Order matters: the scan keeps the first copy of a bundle.
pub const DEFAULTS: [&str; 8] = [
    "/Applications",
    "/Applications/Utilities",
    "/System/Applications",
    "/System/Applications/Utilities",
    "/System/Library/CoreServices/Applications",
    // Cryptex-delivered system apps; the `/Applications` Safari is a hidden symlink.
    "/System/Volumes/Preboot/Cryptexes/App/System/Applications",
    // The one user-facing app in CoreServices, so the directory itself is no default.
    "/System/Library/CoreServices/Finder.app",
    "~/Applications",
];

pub fn defaults() -> Vec<String> {
    DEFAULTS.map(str::to_owned).to_vec()
}

/// With the home folder written as `~` and no trailing slash, so a stored scope reads the same
/// on another Mac.
pub fn abbreviate(path: &str, home: Option<&str>) -> String {
    let trimmed = trim_trailing_slash(path);
    match home.and_then(|home| trimmed.strip_prefix(home)) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => trimmed.to_owned(),
    }
}

/// The path a scope names on this Mac.
pub fn expand(path: &str, home: Option<&str>) -> String {
    let trimmed = trim_trailing_slash(path);
    match (trimmed.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            format!("{home}{rest}")
        }
        _ => trimmed.to_owned(),
    }
}

/// Abbreviates every path and drops blanks and duplicates, keeping the order.
pub fn normalize<P: AsRef<str>>(
    paths: impl IntoIterator<Item = P>,
    home: Option<&str>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .map(|path| abbreviate(path.as_ref(), home))
        .filter(|path| !path.is_empty() && seen.insert(path.clone()))
        .collect()
}

/// Whether a scope names one application instead of a folder of them.
pub fn is_application(scope: &str) -> bool {
    trim_trailing_slash(scope).ends_with(".app")
}

fn trim_trailing_slash(path: &str) -> &str {
    let mut path = path.trim_matches(' ');
    while path.len() > 1 && path.ends_with('/') {
        path = &path[..path.len() - 1];
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: Option<&str> = Some("/Users/sample");

    #[test]
    fn a_scope_is_stored_with_a_tilde_and_read_back_as_a_path() {
        assert_eq!(expand("~/Applications", HOME), "/Users/sample/Applications");
        assert_eq!(
            abbreviate("/Users/sample/Applications", HOME),
            "~/Applications"
        );
        assert_eq!(
            abbreviate(&expand("~/Applications", HOME), HOME),
            "~/Applications"
        );
        assert_eq!(expand("/Applications", HOME), "/Applications");
        assert_eq!(abbreviate("/Applications/", HOME), "/Applications");
        assert_eq!(abbreviate("/", HOME), "/");
        // A folder that only starts like the home folder is not inside it.
        assert_eq!(abbreviate("/Users/sampler", HOME), "/Users/sampler");
        assert_eq!(expand("~other/Applications", HOME), "~other/Applications");
        assert_eq!(expand("~/Applications", None), "~/Applications");
    }

    #[test]
    fn normalizing_abbreviates_then_drops_blanks_and_duplicates_in_order() {
        assert_eq!(
            normalize(
                [
                    "/Users/sample/Applications",
                    "~/Applications/",
                    "/Applications"
                ],
                HOME
            ),
            ["~/Applications", "/Applications"]
        );
        assert_eq!(normalize(["/B", "/A"], HOME), ["/B", "/A"]);
        assert_eq!(normalize(["  ", "/A"], HOME), ["/A"]);
        assert_eq!(normalize(DEFAULTS, HOME), DEFAULTS);
    }

    #[test]
    fn an_application_is_told_from_a_folder_by_its_name() {
        assert!(is_application("/System/Library/CoreServices/Finder.app"));
        assert!(is_application("~/Applications/Notes.app/"));
        assert!(!is_application("/Applications"));
    }
}
