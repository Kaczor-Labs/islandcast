//! The rule files must agree on how the app is built: a native Xcode app over the Rust core.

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

#[test]
fn ci_build_jobs_have_timeouts_and_wait_for_the_docs_check() {
    for name in ["linux", "macos"] {
        let header = format!("  {name}:");
        let settings = CI
            .lines()
            .skip_while(|line| *line != header)
            .skip(1)
            .take_while(|line| line.is_empty() || line.starts_with("    "))
            .filter_map(|line| line.strip_prefix("    "))
            .collect::<Vec<_>>();

        assert!(
            settings.contains(&"needs: changes"),
            "{name} must wait for changes"
        );
        assert!(
            settings.iter().any(|line| {
                line.starts_with("if: ")
                    && line.contains("needs.changes.outputs.docs_only != 'true'")
            }),
            "{name} must skip docs-only changes"
        );
        assert!(
            settings
                .iter()
                .filter_map(|line| line.strip_prefix("timeout-minutes: "))
                .any(|value| value.parse::<u16>().is_ok_and(|minutes| minutes > 0)),
            "{name} must have a positive timeout"
        );
    }
}
