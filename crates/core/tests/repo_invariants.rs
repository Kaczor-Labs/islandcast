//! The rule files must agree on how the app is built: a native Xcode app over the Rust core.

use std::path::{Component, Path, PathBuf};
use std::process::Command;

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
fn ci_build_jobs_have_timeouts_and_wait_for_the_docs_check() {
    for name in ["changes", "linux", "macos"] {
        let job = ci_job(name).collect::<Vec<_>>();
        let has_setting = |setting| job.contains(&setting);

        assert!(
            job.iter()
                .filter_map(|line| line.strip_prefix("    timeout-minutes: "))
                .any(|value| value.parse::<u16>().is_ok_and(|minutes| minutes > 0)),
            "{name} must have a positive timeout"
        );
        if name == "changes" {
            assert!(
                has_setting("          filter: blob:none"),
                "changes must check out history without blobs"
            );
            assert!(
                has_setting("    if: github.event_name == 'pull_request'"),
                "changes must run only on pull requests"
            );
            continue;
        }

        assert!(
            has_setting("    needs: changes"),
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
        .skip_while(|line| *line != "        run: |")
        .skip(1)
        .map_while(|line| line.strip_prefix("          "))
        .collect::<Vec<_>>()
        .join("\n");
    let script = format!(
        r#"
changed_path=$1
git() {{
    case "$1" in
        cat-file) return 0 ;;
        diff) printf '%s\0' "$changed_path" ;;
        *) return 2 ;;
    esac
}}
{script}
"#
    );
    let docs_only = |path: &Path| {
        let output = Command::new("bash")
            .args(["-eo", "pipefail", "-c", &script, "ci-docs-check"])
            .arg(path)
            .env("BASE_SHA", "base")
            .env("GITHUB_OUTPUT", "/dev/stdout")
            .output()
            .expect("run the workflow's docs check with Bash");
        assert!(
            output.status.success(),
            "docs check failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout == b"docs_only=true\n"
    };

    assert!(
        docs_only(Path::new("example.md")),
        "Markdown should skip CI"
    );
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
    }
}
