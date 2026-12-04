use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::*;

const HELLO: &str = "#!/bin/bash\n\
# Required parameters:\n\
# @raycast.schemaVersion 1\n\
# @raycast.title Say Hello\n\
# @raycast.mode compact\n\
#\n\
# Optional parameters:\n\
# @raycast.icon hand.wave\n\
# @raycast.packageName Greetings\n\
# @raycast.description Greets someone.\n\
# @raycast.argument1 { \"type\": \"text\", \"placeholder\": \"Name\" }\n\
# @raycast.argument2 { \"type\": \"text\", \"placeholder\": \"Greeting\", \"optional\": true }\n\
echo \"Hello $1\"\n";

fn header(text: &str) -> Header {
    Header::parse(text).expect("the header is valid")
}

#[test]
fn a_raycast_header_reads_every_field() {
    let header = header(HELLO);
    assert_eq!(header.title, "Say Hello");
    assert_eq!(header.mode, Mode::Compact);
    assert_eq!(header.icon.as_deref(), Some("hand.wave"));
    assert_eq!(header.package_name.as_deref(), Some("Greetings"));
    assert_eq!(header.description.as_deref(), Some("Greets someone."));
    assert_eq!(
        header.arguments,
        [
            ArgumentSpec {
                kind: ArgumentKind::Text,
                placeholder: "Name".into(),
                optional: false,
                percent_encoded: false,
                options: Vec::new(),
            },
            ArgumentSpec {
                kind: ArgumentKind::Text,
                placeholder: "Greeting".into(),
                optional: true,
                percent_encoded: false,
                options: Vec::new(),
            },
        ]
    );
}

#[test]
fn islandcast_keys_win_over_raycast_keys_in_any_comment_style() {
    let header = header(
        "// @raycast.title Old\n// @raycast.mode fullOutput\n// @islandcast.mode islandCard\n\
         -- @islandcast.title New\n",
    );
    assert_eq!(header.title, "New");
    assert_eq!(header.mode, Mode::IslandCard);
}

#[test]
fn every_mode_parses_and_inline_runs_once_like_compact() {
    for (text, mode) in [
        ("silent", Mode::Silent),
        ("compact", Mode::Compact),
        ("fullOutput", Mode::FullOutput),
        ("islandCard", Mode::IslandCard),
        ("inline", Mode::Compact),
    ] {
        assert_eq!(Mode::parse(text), Some(mode));
    }
    assert_eq!(Mode::parse("FullOutput"), None);
}

#[test]
fn a_malformed_header_says_what_is_wrong() {
    let cases = [
        ("# @raycast.mode silent\n", HeaderError::MissingTitle),
        ("# @raycast.title T\n", HeaderError::MissingMode),
        (
            "# @raycast.title T\n# @raycast.mode loud\n",
            HeaderError::UnknownMode("loud".into()),
        ),
        (
            "# @raycast.schemaVersion 2\n# @raycast.title T\n# @raycast.mode silent\n",
            HeaderError::SchemaVersion("2".into()),
        ),
        (
            "# @raycast.title T\n# @raycast.mode silent\n# @raycast.argument1 {type: text}\n",
            HeaderError::Argument(1),
        ),
        (
            "# @raycast.title T\n# @raycast.mode silent\n\
             # @raycast.argument2 { \"placeholder\": \"B\" }\n",
            HeaderError::ArgumentGap(2),
        ),
        (
            "# @raycast.title T\n# @raycast.mode silent\n\
             # @raycast.argument1 { \"type\": \"dropdown\", \"placeholder\": \"A\", \"data\": [] }\n",
            HeaderError::EmptyDropdown(1),
        ),
        (
            "# @raycast.title T\n# @raycast.mode silent\n\
             # @raycast.argument1 { \"type\": \"file\", \"placeholder\": \"A\" }\n",
            HeaderError::Argument(1),
        ),
    ];
    for (text, error) in cases {
        assert_eq!(Header::parse(text).err(), Some(error), "{text}");
    }
}

#[test]
fn only_a_plain_symbol_name_becomes_the_icon() {
    let mut header = header(HELLO);
    assert_eq!(header.symbol(), "hand.wave");
    for icon in ["👋", "icon.png", "https://example.com/i.png", "Bad Name"] {
        header.icon = Some(icon.into());
        assert_eq!(header.symbol(), "terminal", "{icon}");
    }
}

fn command(text: &str) -> ScriptCommand {
    ScriptCommand {
        path: "/scripts/hello.sh".into(),
        header: header(text),
    }
}

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn the_entry_lists_the_script_with_its_argument_fields() {
    let entry = command(HELLO).entry();
    assert_eq!(entry.id, "script-command:/scripts/hello.sh");
    assert_eq!(entry.name, "Say Hello");
    assert_eq!(entry.subtitle.as_deref(), Some("Greetings"));
    assert_eq!(entry.symbol.as_deref(), Some("hand.wave"));
    let fields: Vec<(&str, bool)> = entry
        .arguments
        .iter()
        .map(|field| (field.name.as_str(), field.required))
        .collect();
    assert_eq!(fields, [("Name", true), ("Greeting", false)]);
}

#[test]
fn a_required_argument_must_be_filled_and_an_optional_one_passes_empty() {
    let command = command(HELLO);
    assert_eq!(
        command.plan(&values(&[("Greeting", "Hi")])),
        Err(PlanError::Missing("Name".into()))
    );
    let plan = command
        .plan(&values(&[("Name", "Ada")]))
        .expect("the required field is filled");
    assert_eq!(plan.program, Path::new("/scripts/hello.sh"));
    assert_eq!(plan.arguments, ["Ada", ""]);
    assert_eq!(plan.directory, Path::new("/scripts"));
}

#[test]
fn argument_values_reach_the_script_literally() {
    let hostile = "$(rm -rf ~); `id` && echo \"x\" | cat > /tmp/y";
    let plan = command(HELLO)
        .plan(&values(&[("Name", hostile)]))
        .expect("the field is filled");
    assert_eq!(plan.arguments[0], hostile);
    assert_eq!(
        command(HELLO).plan(&values(&[("Name", "a\0b")])),
        Err(PlanError::Null("Name".into()))
    );
}

#[test]
fn encoded_and_dropdown_arguments_follow_their_declaration() {
    let command = command(
        "# @raycast.title T\n# @raycast.mode silent\n\
         # @raycast.argument1 { \"type\": \"text\", \"placeholder\": \"Q\", \"percentEncoded\": true }\n\
         # @raycast.argument2 { \"type\": \"dropdown\", \"placeholder\": \"Size\", \
         \"data\": [{\"title\": \"Small\", \"value\": \"s\"}, {\"title\": \"Large\", \"value\": \"l\"}] }\n\
         # @raycast.argument3 { \"type\": \"text\", \"placeholder\": \"Q\", \"optional\": true }\n",
    );
    let names: Vec<String> = command
        .fields()
        .into_iter()
        .map(|field| field.name)
        .collect();
    assert_eq!(names, ["Q", "Size", "Q 3"]);
    let plan = command
        .plan(&values(&[("Q", "a b&c~"), ("Q 3", "x")]))
        .expect("the dropdown falls back to its first value");
    assert_eq!(plan.arguments, ["a%20b%26c~", "s", "x"]);
    assert_eq!(
        command.plan(&values(&[("Q", "a"), ("Size", "m")])),
        Err(PlanError::NotAnOption("Size".into()))
    );
}

#[test]
fn a_json_card_is_read_with_progress_clamped_and_unsafe_actions_dropped() {
    let card = Card::from_output(
        r#"{"title": "Build", "subtitle": "main", "progress": 1.7, "badge": "CI",
            "tone": "success", "detail": "All green",
            "actions": [{"title": "Run", "url": "javascript:alert(1)"},
                        {"title": "Open", "url": "https://example.com/build/1"}]}"#,
        "Fallback",
    );
    assert_eq!(
        card,
        Card {
            title: "Build".into(),
            subtitle: Some("main".into()),
            progress: Some(1.0),
            badge: Some("CI".into()),
            tone: Tone::Success,
            detail: Some("All green".into()),
            action: Some(Action {
                title: "Open".into(),
                url: "https://example.com/build/1".into(),
            }),
        }
    );
    let low = Card::from_output(r#"{"title": "T", "progress": -3, "tone": "loud"}"#, "F");
    assert_eq!((low.progress, low.tone), (Some(0.0), Tone::Neutral));
    let file = Card::from_output(
        r#"{"title": "T", "action": {"title": "x", "url": "file:///etc/passwd"}}"#,
        "F",
    );
    assert_eq!(file.action, None);
    assert_eq!(
        Card::text("ok".into()).pill_width(),
        crate::island::PILL_WIDTH
    );
    assert_eq!(Card::text("x".repeat(200)).pill_width(), 460.0);
    assert_eq!(card.pill_width(), 46.0 + 7.0 * 16.0);
}

#[test]
fn plain_text_or_broken_json_falls_back_to_a_text_card() {
    let plain = Card::from_output("Deployed\nall 3 hosts\n", "Deploy");
    assert_eq!(plain.title, "Deployed");
    assert_eq!(plain.detail.as_deref(), Some("all 3 hosts"));
    assert_eq!(plain.tone, Tone::Neutral);
    let broken = Card::from_output("{\"title\": ", "Deploy");
    assert_eq!(broken.title, "{\"title\":");
    let untitled = Card::from_output(r#"{"title": "  "}"#, "Deploy");
    assert_eq!(untitled.title, "{\"title\": \" \"}");
    assert_eq!(Card::from_output("  \n", "Deploy").title, "Deploy");
}

fn finished(exit: Exit, stdout: &str, stderr: &str) -> Finished {
    Finished {
        exit,
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
        truncated: false,
    }
}

#[test]
fn each_mode_presents_its_output_its_own_way() {
    let done = finished(Exit::Code(0), "\x1b[32mstep 1\x1b[0m\nstep 2\n", "");
    assert_eq!(
        presentation("Job", Mode::Silent, &finished(Exit::Code(0), "", "")),
        Presentation::Nothing
    );
    let Presentation::Card(card) = presentation("Job", Mode::Silent, &done) else {
        panic!("silent shows its last line");
    };
    assert_eq!(card.title, "step 2");
    let Presentation::Card(card) = presentation("Job", Mode::Compact, &done) else {
        panic!("compact shows a card");
    };
    assert_eq!((card.title.as_str(), card.tone), ("step 2", Tone::Neutral));
    assert_eq!(
        presentation("Job", Mode::FullOutput, &done),
        Presentation::Page {
            title: "Job".into(),
            text: "step 1\nstep 2".into(),
        }
    );
    let Presentation::Card(card) = presentation(
        "Job",
        Mode::IslandCard,
        &finished(Exit::Code(0), r#"{"title": "42%", "progress": 0.42}"#, ""),
    ) else {
        panic!("islandCard shows a card");
    };
    assert_eq!(card.progress, Some(0.42));
}

#[test]
fn a_failure_shows_a_danger_card_or_a_page_with_the_status() {
    let failed = finished(Exit::Code(3), "partial\n", "boom: no network\n");
    for mode in [Mode::Silent, Mode::Compact, Mode::IslandCard] {
        let Presentation::Card(card) = presentation("Job", mode, &failed) else {
            panic!("a failure is shown");
        };
        assert_eq!(card.title, "boom: no network");
        assert_eq!(card.subtitle.as_deref(), Some("Job failed (exit 3)"));
        assert_eq!(card.tone, Tone::Danger);
    }
    assert_eq!(
        presentation("Job", Mode::FullOutput, &failed),
        Presentation::Page {
            title: "Job".into(),
            text: "partial\nboom: no network\n\nJob failed (exit 3)".into(),
        }
    );
    let Presentation::Card(card) =
        presentation("Job", Mode::Compact, &finished(Exit::TimedOut, "", ""))
    else {
        panic!("a timeout is shown");
    };
    assert_eq!(card.title, "Job timed out after 15 seconds");
    let mut long = finished(Exit::Code(0), "a\n", "");
    long.truncated = true;
    let Presentation::Page { text, .. } = presentation("Job", Mode::FullOutput, &long) else {
        panic!("full output is a page");
    };
    assert_eq!(text, "a\n\nOutput cut at 256 KB.");
}

#[test]
fn output_capture_keeps_only_the_first_limit_bytes_per_stream() {
    let mut stdout = OutputCapture::default();
    let mut stderr = OutputCapture::default();
    stdout.push(&vec![b'a'; OUTPUT_LIMIT - 2]);
    stdout.push(b"bc");
    stderr.push(&vec![b'e'; OUTPUT_LIMIT]);
    let exact = Finished::from_captures(Exit::Code(0), stdout.clone(), stderr.clone());
    assert!(!exact.truncated, "exactly the limit fits");

    stdout.push(b"dropped");
    let finished = Finished::from_captures(Exit::Code(0), stdout, stderr);
    assert!(finished.truncated);
    assert_eq!(
        finished.stdout,
        [vec![b'a'; OUTPUT_LIMIT - 2], b"bc".to_vec()].concat()
    );
    assert_eq!(finished.stderr, vec![b'e'; OUTPUT_LIMIT]);

    let mut stderr = OutputCapture::default();
    stderr.push(&vec![b'e'; OUTPUT_LIMIT + 1]);
    let finished = Finished::from_captures(Exit::Code(1), OutputCapture::default(), stderr);
    assert!(finished.truncated, "stderr alone can overflow");
    assert!(finished.stdout.is_empty());
    assert_eq!(finished.stderr, vec![b'e'; OUTPUT_LIMIT]);
}

fn script(folder: &Path, name: &str, body: &str, mode: u32) {
    let path = folder.join(name);
    fs::write(&path, body).expect("the script is written");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

#[test]
fn a_scan_lists_valid_executables_by_title_and_skips_the_rest() {
    let folder = tempfile::tempdir().expect("a scratch folder");
    let valid =
        |title: &str| format!("#!/bin/sh\n# @raycast.title {title}\n# @raycast.mode silent\n");
    script(folder.path(), "z.sh", &valid("alpha"), 0o755);
    script(folder.path(), "a.sh", &valid("Beta"), 0o700);
    script(folder.path(), "plain.sh", &valid("Gamma"), 0o644);
    script(folder.path(), "broken.sh", "#!/bin/sh\necho hi\n", 0o755);
    script(folder.path(), ".hidden.sh", &valid("Hidden"), 0o755);
    fs::create_dir(folder.path().join("nested")).expect("a nested folder");
    let catalog = scan(folder.path());
    let titles: Vec<&str> = catalog
        .commands
        .iter()
        .map(|command| command.header.title.as_str())
        .collect();
    assert_eq!(titles, ["alpha", "Beta"]);
    let skipped: Vec<(&str, &SkipReason)> = catalog
        .skipped
        .iter()
        .map(|skip| {
            (
                skip.path.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                &skip.reason,
            )
        })
        .collect();
    assert_eq!(
        skipped,
        [
            ("broken.sh", &SkipReason::Header(HeaderError::MissingTitle)),
            ("plain.sh", &SkipReason::NotExecutable),
        ]
    );
    let id = catalog.commands[0].entry_id();
    assert_eq!(
        catalog.command(&id).map(|c| c.header.title.as_str()),
        Some("alpha")
    );
    assert_eq!(catalog.entries().len(), 2);
    assert!(scan(&folder.path().join("missing")).commands.is_empty());
}

#[test]
fn duplicate_placeholders_skip_already_used_suffixes() {
    let command = command(
        "# @raycast.title T\n# @raycast.mode silent\n\
         # @raycast.argument1 { \"type\": \"text\", \"placeholder\": \"A\" }\n\
         # @raycast.argument2 { \"type\": \"text\", \"placeholder\": \"A 3\" }\n\
         # @raycast.argument3 { \"type\": \"text\", \"placeholder\": \"A\" }\n",
    );
    let names: Vec<String> = command
        .fields()
        .into_iter()
        .map(|field| field.name)
        .collect();
    assert_eq!(names, ["A", "A 3", "A 4"]);
}

#[test]
fn failure_status_subtitle_is_capped_to_line_limit() {
    let long_title = "x".repeat(150);
    let Presentation::Card(card) = presentation(
        &long_title,
        Mode::Compact,
        &finished(Exit::Code(2), "", "boom\n"),
    ) else {
        panic!("a failure is shown");
    };
    let subtitle = card.subtitle.expect("subtitle holds failure status");
    assert_eq!(subtitle.chars().count(), 120);
}
