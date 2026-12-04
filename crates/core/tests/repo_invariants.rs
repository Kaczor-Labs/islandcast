//! Static checks over the workspace that every pull request must keep: rule files, CI and the
//! public source tree.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use regex::Regex;
use sha1::{Digest, Sha1};

const AGENTS: &str = include_str!("../../../AGENTS.md");
const NOT_PLANNED: &str = include_str!("../../../docs/not-planned.md");
const CI: &str = include_str!("../../../.github/workflows/ci.yml");
const CARGO_CONFIG: &str = include_str!("../../../.cargo/config.toml");

/// Claims that held only while the whole app was a Cargo build on GPUI Kit, in lower case.
const STALE: [&str; 10] = [
    "commandlinetools",
    "command line tools are enough",
    "command line tools only",
    "needs xcode to build",
    "must not need xcode",
    "rust with gpui kit",
    "stock gpui kit",
    "gpui kit's stock components",
    "frosted blur",
    "any view, window or component",
];

/// What each rule file has to say about the native app, in lower case.
const REQUIRED: [(&str, &str); 9] = [
    ("AGENTS.md", "xcode"),
    ("AGENTS.md", "swiftui"),
    ("AGENTS.md", "appkit"),
    ("AGENTS.md", "c abi"),
    ("AGENTS.md", "libislandcast_core.a"),
    ("AGENTS.md", "worker"),
    ("docs/not-planned.md", "xcode"),
    ("docs/not-planned.md", "native glass"),
    ("docs/not-planned.md", "solid"),
];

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

/// Folders scanned for private names and account paths.
const SCANNED: [&str; 4] = ["crates", "native", "docs", "design"];

/// Build and vendor folders that hold generated or third-party files.
const SKIPPED: [&str; 4] = ["target", ".build", "DerivedData", "node_modules"];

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
        for entry in fs::read_dir(&folder).expect("readable source folder") {
            let path = entry.expect("folder entry").path();
            if path.is_dir() {
                if path
                    .file_name()
                    .is_some_and(|name| !SKIPPED.iter().any(|skipped| name == *skipped))
                {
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
fn sources_name_no_private_machine_person_or_project() {
    let root = workspace();
    let accounts = Regex::new(r"/(?:Users|home)/([A-Za-z0-9_.-]+)").expect("account pattern");
    let cited =
        Regex::new(&format!(r"Tinycast/Features/{UPSTREAM}/[^\s)]*")).expect("citation pattern");
    let upstream = Regex::new(&format!("(?i){UPSTREAM}")).expect("name pattern");
    let upstream_lower = UPSTREAM.to_ascii_lowercase();
    let mut leaks = BTreeSet::new();
    let mut clean: HashSet<Vec<u8>> = HashSet::new();
    let scanned = SCANNED.iter().flat_map(|dir| files(&root, dir));
    for (path, text) in scanned {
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
        "private names in {SCANNED:?}:\n{}",
        Vec::from_iter(leaks).join("\n")
    );
}

#[test]
fn ci_jobs_have_timeouts() {
    let jobs = CI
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

fn rule_files() -> [(&'static str, String); 3] {
    [
        ("AGENTS.md", AGENTS),
        ("docs/not-planned.md", NOT_PLANNED),
        (".github/workflows/ci.yml", CI),
    ]
    .map(|(name, text)| (name, text.to_lowercase()))
}

fn minimum_macos() -> &'static str {
    let line = CARGO_CONFIG
        .lines()
        .find(|line| line.starts_with("MACOSX_DEPLOYMENT_TARGET"))
        .expect(".cargo/config.toml sets MACOSX_DEPLOYMENT_TARGET");
    let version = line
        .split('"')
        .nth(1)
        .expect("MACOSX_DEPLOYMENT_TARGET is a quoted version");
    version
        .split('.')
        .next()
        .expect("split yields at least one part")
}

#[test]
fn rule_files_carry_no_cargo_only_guidance() {
    let mut found: Vec<String> = Vec::new();
    for (name, text) in rule_files() {
        for phrase in STALE {
            if text.contains(phrase) {
                found.push(format!("{name}: {phrase:?}"));
            }
        }
    }
    assert!(found.is_empty(), "stale guidance:\n{}", found.join("\n"));
}

#[test]
fn rule_files_state_the_native_app_boundaries() {
    let files = rule_files();
    let minimum = format!("macos {}", minimum_macos());
    let required = REQUIRED.into_iter().chain([
        ("AGENTS.md", minimum.as_str()),
        ("docs/not-planned.md", minimum.as_str()),
    ]);
    let mut missing: Vec<String> = Vec::new();
    for (file, phrase) in required {
        let (_, text) = files
            .iter()
            .find(|(name, _)| *name == file)
            .unwrap_or_else(|| panic!("{file} is not a rule file"));
        if !text.contains(phrase) {
            missing.push(format!("{file}: {phrase:?}"));
        }
    }
    assert!(missing.is_empty(), "missing rules:\n{}", missing.join("\n"));
}

/// Lines of one job in ci.yml, after its header and up to the next job.
fn ci_job(name: &str) -> impl Iterator<Item = &'static str> {
    let header = format!("  {name}:");
    let mut lines = CI.lines();
    assert!(
        lines.any(|line| line == header),
        "CI must have a {name} job"
    );
    lines.take_while(|line| line.is_empty() || line.starts_with("    "))
}

#[test]
fn ci_build_jobs_wait_for_the_docs_check() {
    // linux has no `needs: changes`; it runs on every pull request.
    for name in ["facade-address-sanitizer", "macos", "macos-archive"] {
        let job = ci_job(name).collect::<Vec<_>>();
        assert!(
            job.contains(&"    needs: changes"),
            "{name} must wait for changes"
        );
        let condition = job
            .iter()
            .find_map(|line| line.strip_prefix("    if: "))
            .unwrap_or_else(|| panic!("{name} must have a job condition"));
        assert!(
            condition.contains("!cancelled()"),
            "{name} must run when changes is skipped unless the workflow is cancelled"
        );
        assert!(
            condition.contains("needs.changes.outputs.docs_only != 'true'"),
            "{name} must skip docs-only changes"
        );
    }
}

#[test]
fn ci_docs_skip_preserves_files_included_by_tests() {
    let script = ci_job("changes")
        .skip_while(|line| *line != "      - name: Classify changed paths")
        .skip_while(|line| *line != "        run: |")
        .skip(1)
        .map_while(|line| {
            if line.is_empty() {
                Some("")
            } else {
                line.strip_prefix("          ")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        script.contains("$RUNNER_TEMP/changed-paths") && script.contains("$GITHUB_OUTPUT"),
        "Classify changed paths must read changed-paths and write GITHUB_OUTPUT:\n{script}"
    );
    let docs_only = |path: &Path| {
        let runner_temp = tempfile::tempdir().expect("temporary RUNNER_TEMP");
        let output_file = runner_temp.path().join("github-output");
        let mut changed = path.to_str().expect("UTF-8 path").as_bytes().to_vec();
        changed.push(0);
        fs::write(runner_temp.path().join("changed-paths"), changed).expect("write changed-paths");
        fs::write(&output_file, "").expect("create GITHUB_OUTPUT");
        let run = Command::new("bash")
            .args(["-eo", "pipefail", "-c", &script])
            .env("RUNNER_TEMP", runner_temp.path())
            .env("GITHUB_OUTPUT", &output_file)
            .output()
            .expect("run the workflow's classify step with Bash");
        assert!(
            run.status.success(),
            "classify step failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&run.stderr)
        );
        fs::read_to_string(&output_file)
            .expect("read GITHUB_OUTPUT")
            .lines()
            .any(|line| line == "docs_only=true")
    };

    assert!(
        docs_only(Path::new("example.md")),
        "Markdown should skip CI"
    );
    let mut inputs = 0;
    for invocation in include_str!("repo_invariants.rs")
        .split(concat!("include_", "str!("))
        .skip(1)
    {
        let input = invocation
            .trim_start()
            .strip_prefix('"')
            .and_then(|path| path.split_once('"'))
            .expect("include_str! must use a relative path literal")
            .0;
        let mut path = PathBuf::from("crates/core/tests");
        for component in Path::new(input).components() {
            match component {
                Component::Normal(name) => path.push(name),
                Component::ParentDir => assert!(path.pop(), "{input} leaves the repository"),
                Component::CurDir => {}
                _ => panic!("{input} must be a relative path"),
            }
        }
        assert!(
            !docs_only(&path),
            "{} is a test input and must trigger CI",
            path.display()
        );
        inputs += 1;
    }
    assert!(inputs >= 4, "found only {inputs} include_str! inputs");
}
