//! Static checks over the workspace's `crates/` tree that every pull request must keep.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use sha1::{Digest, Sha1};

/// Every call that waits or schedules a wake in `mac` and `app`, by file. A new repeating timer
/// or polling loop changes a count here, so its pull request has to say why the app may wake
/// while idle (`docs/features/island.md` keeps the idle measurement).
const TIMER_INVENTORY: &[(&str, usize)] = &[
    ("crates/app/examples/clipboard/shots.rs", 1),
    ("crates/app/examples/shots.rs", 5),
    ("crates/app/src/archives.rs", 2),
    ("crates/app/src/capture.rs", 2),
    ("crates/app/src/capture/recording.rs", 2),
    ("crates/app/src/clipboard.rs", 6),
    ("crates/app/src/clipboard/taildrop.rs", 1),
    ("crates/app/src/display_sound.rs", 5),
    ("crates/app/src/downloads_extras.rs", 4),
    ("crates/app/src/downloads_extras/tools.rs", 5),
    ("crates/app/src/file_search.rs", 2),
    ("crates/app/src/hyper_key.rs", 2),
    ("crates/app/src/main.rs", 2),
    ("crates/app/src/text_items/activation.rs", 7),
    ("crates/app/src/window_management.rs", 4),
    ("crates/mac/src/archives.rs", 2),
    ("crates/mac/src/backup/archive.rs", 2),
    ("crates/mac/src/capture/recording.rs", 6),
    ("crates/mac/src/clipboard/access.rs", 9),
    ("crates/mac/src/clipboard/files.rs", 3),
    ("crates/mac/src/clipboard/keys.rs", 2),
    ("crates/mac/src/clipboard/monitor.rs", 2),
    ("crates/mac/src/display_sound/audio.rs", 1),
    ("crates/mac/src/display_sound/display_hardware.rs", 2),
    ("crates/mac/src/display_sound/keys.rs", 1),
    ("crates/mac/src/downloads_extras/calculator.rs", 1),
    ("crates/mac/src/downloads_extras/desktop.rs", 1),
    ("crates/mac/src/downloads_extras/model_download.rs", 2),
    ("crates/mac/src/downloads_extras/process.rs", 5),
    ("crates/mac/src/downloads_extras/proxy.rs", 5),
    ("crates/mac/src/downloads_extras/renderer.rs", 4),
    ("crates/mac/src/downloads_extras/torrents.rs", 8),
    ("crates/mac/src/downloads_extras/web.rs", 11),
    ("crates/mac/src/file_search/crawler.rs", 1),
    ("crates/mac/src/hyper_key/observers.rs", 1),
    ("crates/mac/src/keyboard_mouse/quit_protection.rs", 1),
    ("crates/mac/src/keyboard_mouse/tests.rs", 1),
    ("crates/mac/src/system_actions.rs", 6),
    ("crates/mac/src/taildrop/process.rs", 5),
    ("crates/mac/src/text_items/keyword.rs", 1),
    ("crates/mac/src/text_items/transfer.rs", 7),
    ("crates/mac/src/text_items/watch.rs", 5),
    ("crates/mac/src/window_management/space.rs", 2),
];

/// SHA-1 of private words, lowercase, so this public file does not name them.
const PRIVATE_WORD_HASHES: &[&str] = &[
    "d88f743101f85bebe8fbce12587ad2d38b7adc99",
    "90fb792ec144de47d541be308d36843deece49c5",
    "81506e60eee71dc76c4134679bb4df3d66491c5e",
];

/// Made-up account names that tests and fixtures may put after `/Users/` or `/home/`.
const PLACEHOLDER_USERS: &[&str] = &[
    "example", "sam", "samantha", "sample", "sampler", "test", "user",
];

const THIS_FILE: &str = "crates/core/tests/repo_invariants.rs";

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

fn hex_sha1(word: &str) -> String {
    Sha1::digest(word.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn crates_name_no_private_machine_person_or_project() {
    let root = workspace();
    let tokens = Regex::new(r"[A-Za-z0-9]+").expect("token pattern");
    let accounts = Regex::new(r"/(?:Users|home)/([A-Za-z0-9_.-]+)").expect("account pattern");
    let cited = Regex::new(r"Tinycast/Features/Notchcast/[^\s)]*").expect("citation pattern");
    let notchcast = Regex::new(r"(?i)notchcast").expect("name pattern");
    let mut leaks = BTreeSet::new();
    for (path, text) in files(&root, "crates") {
        if path == THIS_FILE {
            continue;
        }
        let words: BTreeSet<String> = tokens
            .find_iter(&text)
            .map(|word| word.as_str().to_lowercase())
            .collect();
        for word in words {
            if PRIVATE_WORD_HASHES.contains(&hex_sha1(&word).as_str()) {
                leaks.insert(format!("{path}: private word (SHA-1 {})", hex_sha1(&word)));
            }
        }
        for account in accounts.captures_iter(&text) {
            let user = account[1].to_lowercase();
            if !PLACEHOLDER_USERS.contains(&user.as_str()) {
                leaks.insert(format!("{path}: {}", &account[0]));
            }
        }
        // The source's own folder may be cited; the name is not ours to use anywhere else.
        if notchcast.is_match(&cited.replace_all(&text, "")) {
            leaks.insert(format!(
                "{path}: Notchcast outside a Tinycast source citation"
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
fn background_timers_match_the_inventory() {
    let root = workspace();
    let timers = Regex::new(
        r"Duration::from_(?:millis|secs|secs_f32|secs_f64|micros|nanos)\b|thread::sleep\b|recv_timeout\b|\.timer\(|Timer::after\b|timerWithTimeInterval",
    )
    .expect("timer pattern");
    let found: BTreeMap<String, usize> = ["crates/app", "crates/mac"]
        .into_iter()
        .flat_map(|dir| files(&root, dir))
        .filter(|(path, _)| path.ends_with(".rs"))
        .map(|(path, text)| (path, timers.find_iter(&text).count()))
        .filter(|&(_, count)| count > 0)
        .collect();
    let expected: BTreeMap<String, usize> = TIMER_INVENTORY
        .iter()
        .map(|&(path, count)| (path.to_owned(), count))
        .collect();
    let table: String = found
        .iter()
        .map(|(path, count)| format!("    (\"{path}\", {count}),\n"))
        .collect();
    assert!(
        found == expected,
        "timers in crates/app or crates/mac changed. If the change keeps the app asleep while \
         idle, replace TIMER_INVENTORY in {THIS_FILE} with:\n{table}"
    );
}
