//! Static checks over the workspace's `crates/` tree that every pull request must keep.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use sha1::{Digest, Sha1};

/// SHA-1 of private words, lowercase, so this public file does not name them.
const PRIVATE_WORD_HASHES: [[u8; 20]; 3] = [
    [
        0xd8, 0x8f, 0x74, 0x31, 0x01, 0xf8, 0x5b, 0xeb, 0xe8, 0xfb, 0xce, 0x12, 0x58, 0x7a, 0xd2,
        0xd3, 0x8b, 0x7a, 0xdc, 0x99,
    ],
    [
        0x90, 0xfb, 0x79, 0x2e, 0xc1, 0x44, 0xde, 0x47, 0xd5, 0x41, 0xbe, 0x30, 0x8d, 0x36, 0x84,
        0x3d, 0xee, 0xce, 0x49, 0xc5,
    ],
    [
        0x81, 0x50, 0x6e, 0x60, 0xee, 0xe7, 0x1d, 0xc7, 0x6c, 0x41, 0x34, 0x67, 0x9b, 0xb4, 0xdf,
        0x3d, 0x66, 0x49, 0x1c, 0x5e,
    ],
];

/// Made-up account names that tests and fixtures may use for a home folder.
const PLACEHOLDER_USERS: &[&str] = &[
    "example", "sam", "samantha", "sample", "sampler", "test", "user",
];

const THIS_FILE: &str = "crates/core/tests/repo_invariants.rs";

/// The upstream app named only inside Tinycast source citations, split so this file does not
/// name it.
const UPSTREAM: &str = concat!("Notch", "cast");

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

/// Text files under `dir`, as workspace-relative paths with `/` separators, and their text.
fn files(root: &Path, dir: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut pending = vec![root.join(dir)];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).expect("readable crates folder") {
            let path = entry.expect("folder entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "target") {
                    pending.push(path);
                }
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let relative = path
                .strip_prefix(root)
                .expect("under the workspace")
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            found.push((relative, text));
        }
    }
    found.sort();
    found
}

#[test]
fn crates_name_no_private_machine_person_or_project() {
    let root = workspace();
    let accounts = Regex::new(r"/(?:Users|home)/([A-Za-z0-9_.-]+)").expect("account pattern");
    let cited =
        Regex::new(&format!(r"Tinycast/Features/{UPSTREAM}/[^\s)]*")).expect("citation pattern");
    let upstream = Regex::new(&format!("(?i){UPSTREAM}")).expect("name pattern");
    let upstream_lower = UPSTREAM.to_ascii_lowercase();
    let mut leaks = BTreeSet::new();
    let mut clean: HashSet<Vec<u8>> = HashSet::new();
    for (path, text) in files(&root, "crates") {
        if path == THIS_FILE {
            continue;
        }
        let lower = text.to_ascii_lowercase();
        for word in lower.as_bytes().split(|byte| !byte.is_ascii_alphanumeric()) {
            if word.is_empty() || clean.contains(word) {
                continue;
            }
            let digest = Sha1::digest(word);
            if let Some(index) = PRIVATE_WORD_HASHES
                .iter()
                .position(|hash| hash == digest.as_slice())
            {
                leaks.insert(format!("{path}: private word #{index}"));
            } else {
                clean.insert(word.to_vec());
            }
        }
        for account in accounts.captures_iter(&text) {
            let user = account[1].to_lowercase();
            if !PLACEHOLDER_USERS.contains(&user.as_str()) {
                leaks.insert(format!("{path}: {}", &account[0]));
            }
        }
        // The source's own folder may be cited; the name is not ours to use anywhere else.
        if lower.contains(&upstream_lower) && upstream.is_match(&cited.replace_all(&text, "")) {
            leaks.insert(format!(
                "{path}: {UPSTREAM} outside a Tinycast source citation"
            ));
        }
    }
    assert!(
        leaks.is_empty(),
        "private names in crates/:\n{}",
        Vec::from_iter(leaks).join("\n")
    );
}

#[test]
fn ci_jobs_have_timeouts() {
    let ci = include_str!("../../../.github/workflows/ci.yml");
    let jobs = ci
        .split_once("\njobs:\n")
        .expect("ci.yml has a jobs section")
        .1;
    let mut missing = Vec::new();
    let mut current: Option<(&str, bool)> = None;
    for line in jobs.lines() {
        if let Some(name) = line
            .strip_prefix("  ")
            .and_then(|rest| rest.strip_suffix(':'))
            .filter(|name| !name.starts_with([' ', '#']))
        {
            if let Some((job, false)) = current {
                missing.push(job);
            }
            current = Some((name, false));
            continue;
        }
        if let (Some((_, found)), Some(value)) =
            (current.as_mut(), line.strip_prefix("    timeout-minutes: "))
        {
            *found = value.parse::<u16>().is_ok_and(|minutes| minutes > 0);
        }
    }
    if let Some((job, false)) = current {
        missing.push(job);
    }
    assert!(current.is_some(), "ci.yml defines no jobs");
    assert!(
        missing.is_empty(),
        "CI jobs without a positive timeout: {missing:?}"
    );
}
