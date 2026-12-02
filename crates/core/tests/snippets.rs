// Ported from Tinycast, Tests/SnippetsTests.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::cell::{Cell, RefCell};
use std::fs;
use std::time::Duration;

use islandcast_core::text_items::Enabled;
use islandcast_core::text_items::placeholders::{
    Arguments, BlankArgument, DateField, DateOffset, DatePart, DateRequest, DynamicValues,
    Expansion, Template, TextContext,
};
use islandcast_core::text_items::snippets::{
    DeliveryError, Draft, Editor, Error, Field, Input, Insertion, KeywordBuffer, ListenerAction,
    ListenerState, Replacement, Snippets, TapState, deliver, listener_action,
};

fn draft(name: &str, body: &str, keyword: Option<&str>) -> Draft {
    Draft {
        name: name.into(),
        body: body.into(),
        keyword: keyword.map(str::to_owned),
        ..Draft::default()
    }
}

#[derive(Default)]
struct Values {
    dates: RefCell<Vec<DateRequest>>,
    uuids: Cell<u32>,
}

impl DynamicValues for Values {
    fn format_date(&self, request: &DateRequest) -> String {
        self.dates.borrow_mut().push(request.clone());
        "captured time".into()
    }
    fn uuid(&self) -> String {
        let next = self.uuids.get() + 1;
        self.uuids.set(next);
        format!("id-{next}")
    }
}

#[test]
fn distinguishes_plain_markdown_and_unreadable_neighbors() {
    let dir = tempfile::tempdir().unwrap();
    let library = Snippets::open(dir.path()).unwrap();
    let root = library.folder();
    fs::create_dir(root.join("folder.md")).unwrap();
    fs::write(root.join(".hidden.md"), "hidden").unwrap();
    fs::write(root.join("other.txt"), "plain text").unwrap();
    fs::write(root.join("plain-name.MD"), "\r\nplain\n ").unwrap();
    fs::write(root.join("bad.md"), "---\rname: invalid\r---\rbody").unwrap();
    fs::write(root.join("bad-utf8.md"), [0xff]).unwrap();
    fs::write(
        root.join("duplicate.md"),
        "---\nname: \"A\"\nNAME: \"B\"\n---\n",
    )
    .unwrap();
    fs::write(root.join("unknown.md"), "---\nunknown: true\n---\n").unwrap();
    fs::write(root.join("missing.md"), "---\nname: \"A\"\n").unwrap();
    fs::write(root.join("folder.md/nested.md"), "nested").unwrap();
    let snapshot = library.list().unwrap();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].draft.name, "Plain Name");
    assert_eq!(snapshot.records[0].draft.body, "\r\nplain\n ");
    assert_eq!(snapshot.issues.len(), 5);
    assert!(matches!(
        snapshot.issues[1].error,
        Error::Frontmatter { line: 2, .. }
    ));
    assert_eq!(
        snapshot.issues[1].to_string(),
        "bad.md: invalid frontmatter on line 2: invalid double-quoted string"
    );
    let repaired = &snapshot.issues[1].id;
    fs::write(
        repaired.path(),
        "---\r\nname: \"Repaired\"\r\n---\r\n body\r\n",
    )
    .unwrap();
    assert_eq!(library.find(repaired).unwrap().draft.body, " body\r\n");
    assert_eq!(library.list().unwrap().search("repaired").count(), 1);
}

#[test]
fn markdown_round_trips_empty_body_metadata_and_whitespace() {
    let dir = tempfile::tempdir().unwrap();
    let library = Snippets::open(dir.path()).unwrap();
    assert!(library.list().unwrap().records.is_empty());
    assert!(matches!(
        library.create(&draft("  ", "body", None)),
        Err(Error::EmptyName)
    ));
    let first = library
        .create(&Draft {
            enabled: false,
            confirm: true,
            pinned: true,
            ..draft("  Quote \" and emoji 😀  ", "", Some("  ;x  "))
        })
        .unwrap();
    let file = std::fs::read_to_string(first.id.path()).unwrap();
    assert!(file.ends_with("---\n"));
    assert!(file.contains("enabled: false\nshow_confirmation: true\npinned: true"));
    assert_eq!(library.find(&first.id).unwrap(), first);
    assert_eq!(first.draft.keyword.as_deref(), Some(";x"));
    let duplicate = library.create(&first.draft).unwrap();
    assert!(
        duplicate
            .id
            .path()
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .ends_with("-2")
    );
    let edited = library
        .edit(
            &first,
            &Draft {
                pinned: true,
                ..draft("Renamed", "  one\n\ntwo\n ", Some("  "))
            },
        )
        .unwrap();
    assert_eq!(edited.id, first.id);
    assert_eq!(edited.draft.keyword, None);
    assert_eq!(library.find(&edited.id).unwrap(), edited);
}

#[test]
fn checks_revisions_for_mutations_and_reloads_after_external_rename() {
    let dir = tempfile::tempdir().unwrap();
    let library = Snippets::open(dir.path()).unwrap();
    let wrote = library.create(&draft("Initial", "original", None)).unwrap();
    fs::write(wrote.id.path(), "changed externally").unwrap();
    assert!(matches!(
        library.edit(&wrote, &draft("Edited", "", None)),
        Err(Error::Changed)
    ));
    assert!(matches!(library.delete(&wrote), Err(Error::Changed)));
    assert_eq!(
        fs::read_to_string(wrote.id.path()).unwrap(),
        "changed externally"
    );

    let new_path = library.folder().join("moved.md");
    fs::rename(wrote.id.path(), &new_path).unwrap();
    assert!(matches!(library.find(&wrote.id), Err(Error::Deleted)));
    assert!(matches!(library.delete(&wrote), Err(Error::Deleted)));
    let current = &library.list().unwrap().records[0];
    assert_ne!(current.id, wrote.id);
    assert_eq!(current.id.path(), new_path);

    let other = tempfile::tempdir().unwrap();
    assert!(matches!(
        Snippets::open(other.path()).unwrap().delete(current),
        Err(Error::OutsideLibrary)
    ));
    library.delete(current).unwrap();
    assert!(library.list().unwrap().records.is_empty());
}

#[cfg(unix)]
#[test]
fn symlink_files_load_and_deletion_leaves_the_target() {
    let temp = tempfile::tempdir().unwrap();
    let library = Snippets::open(&temp.path().join("library")).unwrap();
    let target = temp.path().join("file.md");
    fs::write(&target, "body").unwrap();
    std::os::unix::fs::symlink(&target, library.folder().join("shortcut.md")).unwrap();
    let row = &library.list().unwrap().records[0];
    assert_eq!(row.draft.name, "Shortcut");
    assert_eq!(row.draft.body, "body");
    library.delete(row).unwrap();
    assert_eq!(fs::read_to_string(target).unwrap(), "body");
}

#[cfg(feature = "storage")]
#[test]
fn preferences_and_import_preserve_consent_and_folder_contents() {
    use islandcast_core::text_items::snippets::Preferences;

    let temp = tempfile::tempdir().unwrap();
    let preferences = Preferences::load(temp.path()).unwrap();
    assert!(!preferences.enabled);
    assert_eq!(
        preferences.folder(temp.path()),
        temp.path().join("Snippets")
    );
    let settings = Preferences {
        folder: Some(temp.path().join("Custom")),
        ..preferences
    };
    settings.save(temp.path()).unwrap();
    let library = Snippets::open(&settings.folder(temp.path())).unwrap();
    let added = library
        .import(&[
            draft("Same", "one", Some("k")),
            draft("Same", "two", Some("k")),
        ])
        .unwrap();
    assert_eq!(added.len(), 2);
    assert_ne!(added[0].id, added[1].id);
    assert_eq!(Preferences::load(temp.path()).unwrap(), settings);
    let default = Snippets::open(&temp.path().join("Snippets")).unwrap();
    assert!(default.list().unwrap().records.is_empty());
    assert_eq!(library.list().unwrap().records.len(), 2);
    assert!(matches!(
        Snippets::open(added[0].id.path()),
        Err(Error::Io { .. })
    ));
}

#[test]
fn longest_suffix_backspaces_timeout_and_prompt_cancel_are_deterministic() {
    let temp = tempfile::tempdir().unwrap();
    let library = Snippets::open(temp.path()).unwrap();
    let short = library.create(&draft("Short", "1", Some("x"))).unwrap();
    let longest = library.create(&draft("First", "2", Some(";x"))).unwrap();
    library.create(&draft("Second", "3", Some(";X"))).unwrap();
    library
        .create(&Draft {
            enabled: false,
            ..draft("Disabled", "4", Some("?x"))
        })
        .unwrap();
    let oversized = "a".repeat(257);
    library
        .create(&draft("Too long", "5", Some(&oversized)))
        .unwrap();
    let snapshot = library.list().unwrap();
    let mut buffer = KeywordBuffer::default();
    buffer.update(&snapshot, Enabled::On);
    let at = Duration::from_secs;
    assert!(buffer.input(Input::Text("leading;"), at(0)).is_none());
    assert!(buffer.input(Input::Text("z"), at(1)).is_none());
    assert!(buffer.input(Input::DeleteBackward, at(2)).is_none());
    let matched = buffer.input(Input::Text("X"), at(3)).unwrap();
    assert_eq!(matched.id, longest.id);
    assert_eq!(matched.typed, ";X");
    assert!(buffer.begin_prompt(&matched));
    assert!(!buffer.begin_prompt(&matched));
    assert!(buffer.input(Input::Text("x"), at(8)).is_none());
    assert!(buffer.is_current(&matched));
    buffer.finish_prompt();
    assert!(!buffer.is_current(&matched));

    buffer.input(Input::Text(";"), at(10));
    assert_eq!(
        buffer.input(Input::Text("x"), at(25)).unwrap().id,
        longest.id
    );
    buffer.input(Input::Text(";"), at(26));
    buffer.input(Input::Ignore, at(40));
    let matched = buffer.input(Input::Text("x"), at(42)).unwrap();
    assert_eq!(matched.id, short.id);
    buffer.input(Input::Reset, at(43));
    assert!(!buffer.is_current(&matched));
    assert!(buffer.input(Input::Text(&oversized), at(44)).is_none());
    buffer.update(&snapshot, Enabled::Off);
    assert!(buffer.input(Input::Text("x"), at(45)).is_none());
}

#[test]
fn listener_state_tracks_consent_session_and_tap() {
    use ListenerAction::{Install, Keep, Reenable, Remove};
    use ListenerState::{Active, NeedsAccessibility, Off};
    assert_eq!(
        listener_action(Enabled::Off, Active, TapState::Active),
        (Off, Remove)
    );
    assert_eq!(
        listener_action(Enabled::On, NeedsAccessibility, TapState::Active),
        (NeedsAccessibility, Remove)
    );
    assert_eq!(
        listener_action(Enabled::On, Active, TapState::Absent),
        (NeedsAccessibility, Install)
    );
    assert_eq!(
        listener_action(Enabled::On, Active, TapState::Disabled),
        (NeedsAccessibility, Reenable)
    );
    assert_eq!(
        listener_action(Enabled::On, Active, TapState::Active),
        (Active, Keep)
    );
}

#[test]
fn placeholders_keep_invalid_tokens_and_apply_modifiers_in_order() {
    let source = "{clipboard | trim | uppercase}/{clipboard offset=1 | percent-encode}/{clipboard offset=2 | json-stringify}/{selection | raw}/{selectedText}/{clipboard offset=100}/{nonesuch}/{clipboard offset=-1}/{cursor | trim}/{snippet:Other}/{argument name=“a | b” default=\"Aa\" | lowercase}";
    let template = Template::quicklink(source);
    let history = vec!["a/b".into(), "\"\n".into()];
    let context = TextContext::new(Some("  żł ".into()), &history, "{uuid}".into());
    let result = template
        .expand(
            &context,
            &Arguments::new(),
            BlankArgument::UseDefault,
            &Values::default(),
        )
        .unwrap();
    assert!(template.reads_selection());
    assert_eq!(
        result.text,
        "%C5%BB%C5%81/a%2Fb/%5C%22%5Cn/{uuid}/%7Buuid%7D//{nonesuch}/{clipboard offset=-1}/{cursor | trim}/{snippet:Other}/aa"
    );
    assert_eq!(template.arguments()[0].name, "a | b");
    assert_eq!(result.cursor, None);

    let path = Template::quicklink("~/folder/{clipboard}/{argument default=\"x y\"}");
    assert_eq!(
        path.expand(
            &context,
            &Arguments::new(),
            BlankArgument::UseDefault,
            &Values::default()
        )
        .unwrap()
        .text,
        "~/folder/  żł /x y"
    );
}

#[test]
fn clipboard_history_deduplicates_current_and_limits_captured_rows() {
    let history: Vec<_> = (0..25).map(|i| i.to_string()).collect();
    let template = Template::quicklink(
        "/{clipboard}/{clipboard offset=19}/{clipboard offset=20}/{clipboard offset=21}",
    );
    let expand = |current: &str| {
        let context = TextContext::new(Some(current.into()), &history, String::new());
        template
            .expand(
                &context,
                &Arguments::new(),
                BlankArgument::Keep,
                &Values::default(),
            )
            .unwrap()
            .text
    };
    assert_eq!(expand("0"), "/0/19//");
    assert_eq!(expand("latest"), "/latest/18/19/");
}

#[test]
fn captured_clock_gets_ordered_offsets_and_each_uuid_is_fresh() {
    let source = "/{time offset=\"-2h +4m +1d -1M +3y\"}/{datetime locale=pl_PL}/{day format=EEEE}/{date locale=en_US format=yyy}/{date offset=9s}/{uuid}/{uuid}";
    let template = Template::quicklink(source);
    let dynamic = Values::default();
    let expanded = template
        .expand(
            &TextContext::default(),
            &Arguments::new(),
            BlankArgument::Keep,
            &dynamic,
        )
        .unwrap();
    assert_eq!(
        expanded.text,
        "/captured time/captured time/captured time/{date locale=en_US format=yyy}/{date offset=9s}/id-1/id-2"
    );
    let dates = dynamic.dates.borrow();
    assert_eq!(dates[0].part, DatePart::Time);
    assert_eq!(
        dates[0].offsets,
        [
            DateOffset {
                amount: -2,
                field: DateField::Hour
            },
            DateOffset {
                amount: 4,
                field: DateField::Minute
            },
            DateOffset {
                amount: 1,
                field: DateField::Day
            },
            DateOffset {
                amount: -1,
                field: DateField::Month
            },
            DateOffset {
                amount: 3,
                field: DateField::Year
            },
        ]
    );
    assert_eq!(dates[1].locale.as_deref(), Some("pl_PL"));
    assert_eq!(dates[2].format.as_deref(), Some("EEEE"));
}

#[test]
fn shared_arguments_are_case_sensitive_and_defaults_are_per_occurrence() {
    let template = Template::quicklink(
        "/{query default=one}/{argument default=two}/{argument name=arg default=old}/{argument name=arg}/{argument name=Arg options=\"first, ,second\"}",
    );
    let declared = template.arguments();
    assert_eq!(
        declared
            .iter()
            .map(|arg| (arg.name.as_str(), arg.required))
            .collect::<Vec<_>>(),
        [("Argument", false), ("arg", true), ("Arg", true)]
    );
    assert_eq!(declared[2].options, ["first", "second"]);
    let mut values = Arguments::from([("Argument".into(), " ".into()), ("arg".into(), "a".into())]);
    assert_eq!(
        template.missing_arguments(&values, BlankArgument::UseDefault)[0].name,
        "Arg"
    );
    values.insert("Arg".into(), "second".into());
    assert_eq!(
        template
            .expand(
                &TextContext::default(),
                &values,
                BlankArgument::UseDefault,
                &Values::default()
            )
            .unwrap()
            .text,
        "/one/two/a/a/second"
    );
}

#[test]
fn template_rejects_unknown_choices_even_for_fields_with_defaults() {
    let template = Template::quicklink(
        "/{argument name=Required options=one,two}/{argument name=Optional options=left,right default=left}",
    );
    let fields = template.arguments();
    let mut values = Arguments::from([
        ("Required".into(), "three".into()),
        ("Optional".into(), "Left".into()),
    ]);
    let blank = BlankArgument::UseDefault;
    let expand = |values: &Arguments| {
        template.expand(&TextContext::default(), values, blank, &Values::default())
    };

    assert_eq!(template.missing_arguments(&values, blank), fields);
    assert_eq!(expand(&values), Err(fields));
    values.insert("Required".into(), "two".into());
    values.insert("Optional".into(), " ".into());
    assert_eq!(expand(&values).unwrap().text, "/two/left");
    values.insert("Optional".into(), "right".into());
    assert_eq!(expand(&values).unwrap().text, "/two/right");
}

#[test]
fn nested_snippets_resolve_name_before_keyword_and_keep_first_cursor() {
    let temp = tempfile::tempdir().unwrap();
    let library = Snippets::open(temp.path()).unwrap();
    let root = library
        .create(&draft("Root", "👩‍💻{snippet:Part}{selection}{cursor}!", None))
        .unwrap();
    library
        .create(&draft("Other", "wrong", Some("part")))
        .unwrap();
    library
        .create(&draft(
            "Part",
            "{clipboard}{cursor}{argument name=num options=\"one,two\"}{snippet name=\"Root\"}",
            None,
        ))
        .unwrap();
    fs::write(
        library.folder().join("z-part.md"),
        "---\nname: \"Part\"\n---\nsecond",
    )
    .unwrap();
    let snapshot = library.list().unwrap();
    let context = TextContext::new(Some("clip".into()), &[], " selected ".into());
    let run = snapshot
        .prepare(&root.id, context, Values::default())
        .unwrap();
    let fields = run.run(&Arguments::new()).unwrap_err();
    assert_eq!(fields[0].options, ["one", "two"]);
    let blank = Arguments::from([("num".into(), String::new())]);
    assert_eq!(run.run(&blank), Err(fields));
    let args = Arguments::from([("num".into(), "one".into())]);
    let expanded = run.run(&args).unwrap();
    assert_eq!(expanded.text, "👩‍💻clipone{snippet name=\"Root\"} selected !");
    assert_eq!(expanded.cursor, Some(5));
}

#[test]
fn leaves_missing_disabled_and_over_depth_references_literal() {
    let temp = tempfile::tempdir().unwrap();
    let library = Snippets::open(temp.path()).unwrap();
    let root = library
        .create(&draft(
            "Root",
            "{snippet:S1} {snippet:Missing} {snippet:Off}",
            None,
        ))
        .unwrap();
    for index in 1..=6 {
        library
            .create(&draft(
                &format!("S{index}"),
                &format!("{index}{{snippet:S{}}}", index + 1),
                None,
            ))
            .unwrap();
    }
    let off = library
        .create(&Draft {
            enabled: false,
            ..draft("Off", "never", None)
        })
        .unwrap();
    let snapshot = library.list().unwrap();
    assert!(matches!(
        snapshot.prepare(&off.id, TextContext::default(), Values::default()),
        Err(Error::Disabled)
    ));
    let expanded = snapshot
        .prepare(&root.id, TextContext::default(), Values::default())
        .unwrap()
        .run(&Arguments::new())
        .unwrap();
    assert_eq!(
        expanded.text,
        "12345{snippet:S6} {snippet:Missing} {snippet:Off}"
    );
}

struct FakeEditor {
    field: RefCell<Field>,
    reject: Cell<Option<DeliveryError>>,
    ignore_write: Cell<bool>,
    writes: Cell<usize>,
}

impl FakeEditor {
    fn new(text: &str, selected: std::ops::Range<usize>) -> Self {
        Self {
            field: RefCell::new(Field {
                text: text.into(),
                selected,
            }),
            reject: Cell::new(None),
            ignore_write: Cell::new(false),
            writes: Cell::new(0),
        }
    }
}

impl Editor for FakeEditor {
    fn read(&self) -> Result<Field, DeliveryError> {
        Ok(self.field.borrow().clone())
    }
    fn replace(&self, replacement: &Replacement) -> Result<(), DeliveryError> {
        if let Some(error) = self.reject.get() {
            return Err(error);
        }
        assert_eq!(*self.field.borrow(), replacement.before);
        self.writes.set(self.writes.get() + 1);
        if !self.ignore_write.get() {
            self.field.replace(replacement.after.clone());
        }
        Ok(())
    }
}

#[test]
fn replaces_exact_keyword_and_places_caret_using_graphemes_and_utf16() {
    let editor = FakeEditor::new("😀;X🧑‍🚀 tail", 9..9);
    let expansion = Expansion {
        text: "👩‍💻 ok\n".into(),
        cursor: Some(1),
    };
    deliver(&editor, &expansion, Insertion::Keyword(";x🧑‍🚀")).unwrap();
    assert_eq!(
        *editor.field.borrow(),
        Field {
            text: "😀👩‍💻 ok\n tail".into(),
            selected: 7..7
        }
    );
    assert_eq!(editor.writes.get(), 1);
}

#[test]
fn refuses_missing_keyword_conflicts_and_unverified_writes() {
    let editor = FakeEditor::new("other", 5..5);
    let expansion = Expansion {
        text: "replace".into(),
        cursor: None,
    };
    assert_eq!(
        deliver(&editor, &expansion, Insertion::Keyword(";x")),
        Err(DeliveryError::Changed)
    );
    for error in [
        DeliveryError::MissingTarget,
        DeliveryError::Accessibility,
        DeliveryError::Changed,
        DeliveryError::Refused,
    ] {
        editor.reject.set(Some(error));
        assert_eq!(
            deliver(&editor, &expansion, Insertion::Explicit),
            Err(error)
        );
    }
    assert_eq!(editor.writes.get(), 0);
    assert_eq!(editor.field.borrow().text, "other");
    editor.reject.set(None);
    editor.ignore_write.set(true);
    assert_eq!(
        deliver(&editor, &expansion, Insertion::Explicit),
        Err(DeliveryError::Unverified)
    );
}

#[test]
fn keyword_delivery_waits_for_the_key_and_cancels_on_new_input() {
    use islandcast_core::text_items::snippets::{DeliveryStep, KeywordDelivery};

    let temp = tempfile::tempdir().unwrap();
    let library = Snippets::open(temp.path()).unwrap();
    library
        .create(&draft("Subject", "expanded", Some(";x")))
        .unwrap();
    let mut buffer = KeywordBuffer::default();
    buffer.update(&library.list().unwrap(), Enabled::On);
    let at = Duration::ZERO;

    let editor = FakeEditor::new(";", 1..1);
    let expansion = Expansion {
        text: "expanded".into(),
        cursor: None,
    };
    let matched = buffer.input(Input::Text(";x"), at).unwrap();
    let mut delivery = KeywordDelivery::new(matched, expansion.clone());
    assert_eq!(
        delivery.step(&editor, &buffer),
        Ok(DeliveryStep::Wait(Duration::from_millis(5)))
    );
    assert_eq!(editor.writes.get(), 0);

    editor.field.replace(Field {
        text: ";x".into(),
        selected: 2..2,
    });
    assert_eq!(delivery.step(&editor, &buffer), Ok(DeliveryStep::Inserted));
    assert_eq!(delivery.step(&editor, &buffer), Err(DeliveryError::Changed));
    assert_eq!(editor.writes.get(), 1);

    let matched = buffer.input(Input::Text(";x"), at).unwrap();
    let mut delivery = KeywordDelivery::new(matched, expansion);
    buffer.input(Input::Reset, at);
    assert_eq!(delivery.step(&editor, &buffer), Err(DeliveryError::Changed));
    assert_eq!(editor.writes.get(), 1);
}

// Token boundaries and spellings from Tinycast/Features/Snippets/Model/SnippetTemplateEngine.swift:
// a token ends at the first `}` (:358), `cursor` and `snippet:` are exact (:390-397), a quoted
// value may touch the next key (:585-609), and a bare value runs to the next `key=` (:613-634).
#[test]
fn placeholder_syntax_matches_the_source_engine() {
    let spaces = " ".repeat(100_000);
    let long = format!("{{argument default=a{spaces}b}}");
    let long_expected = format!("a{spaces}b");
    let cases: &[(&str, &str)] = &[
        (
            "{argument default=\"{uuid}\"}",
            "{argument default=\"id-1\"}",
        ),
        (
            "{\"generated\":\"{date}\"}",
            "{\"generated\":\"captured time\"}",
        ),
        ("struct { value: {uuid} }", "struct { value: id-1 }"),
        ("{CURSOR}|{Cursor}", "{CURSOR}|{Cursor}"),
        ("{Snippet:Other}", "{Snippet:Other}"),
        ("{argument name=\"Name\"default=\"World\"}", "World"),
        (
            "{argument default=hello extra_key=world}",
            "{argument default=hello extra_key=world}",
        ),
        ("{argument default=hello\"world\"}", "hello\"world\""),
        ("{argument name=“Say \"hi\"” default=x}", "x"),
        ("{argument default=“a\\”b”}", "{argument default=“a\\”b”}"),
        ("{date format=“yyyy}", "{date format=“yyyy}"),
        (
            "{date offset=\"+1d\" offset=\"+2d\"}",
            "{date offset=\"+1d\" offset=\"+2d\"}",
        ),
        ("{uuid offset=1}", "{uuid offset=1}"),
        ("{date format=MMM d offset=+1d}", "captured time"),
        ("{{uuid}", "{id-1"),
        (&long, &long_expected),
    ];
    let history = Vec::new();
    let context = TextContext::new(None, &history, String::new());
    for (source, expected) in cases {
        // A path template inserts values without percent-encoding them.
        let path = format!("~/{source}");
        let template = Template::quicklink(&path);
        let text = template
            .expand(
                &context,
                &Arguments::new(),
                BlankArgument::UseDefault,
                &Values::default(),
            )
            .unwrap()
            .text;
        assert_eq!(
            text.strip_prefix("~/"),
            Some(*expected),
            "{}",
            &source[..source.len().min(60)]
        );
    }
}

// Tinycast/Features/Snippets/Model/SnippetMarkdownSerializer.swift:220-223 title-cases each word.
#[test]
fn plain_markdown_names_capitalize_every_word() {
    let dir = tempfile::tempdir().unwrap();
    let library = Snippets::open(dir.path()).unwrap();
    fs::write(library.folder().join("meeting NOTES-v2.md"), "notes").unwrap();
    assert_eq!(
        library.list().unwrap().records[0].draft.name,
        "Meeting Notes V2"
    );
}

#[test]
fn a_snippet_counts_combined_glyphs_as_one_character() {
    assert_eq!(draft("Dev", "👩🏽‍💻 e\u{301}\r\n", None).characters(), 4);
}

// Tinycast/App/AppCore.swift:435 removes the bindings of files a snapshot no longer has.
#[cfg(feature = "storage")]
#[test]
fn a_deleted_snippet_file_loses_its_shortcut() {
    use islandcast_core::text_items::quicklinks::Shortcut;
    use islandcast_core::text_items::snippets::Shortcuts;

    let dir = tempfile::tempdir().unwrap();
    let library = Snippets::open(dir.path()).unwrap();
    let kept = library.create(&draft("Kept", "a", None)).unwrap();
    let gone = library.create(&draft("Gone", "b", None)).unwrap();
    let chord = Shortcut {
        key_code: 0,
        control: false,
        option: true,
        shift: false,
        command: true,
    };
    let key =
        |id: &islandcast_core::text_items::snippets::Id| format!("snippet:{}", id.path().display());
    let mut shortcuts = Shortcuts::default();
    shortcuts.set(key(&kept.id), Some(chord));
    shortcuts.set(key(&gone.id), Some(chord));
    shortcuts.set("search-snippets".into(), Some(chord));
    assert!(!shortcuts.prune_snippets(&library.list().unwrap()));
    library.delete(&gone).unwrap();
    assert!(shortcuts.prune_snippets(&library.list().unwrap()));
    assert!(shortcuts.get(&key(&gone.id)).is_none());
    assert!(shortcuts.get(&key(&kept.id)).is_some());
    assert!(shortcuts.get("search-snippets").is_some());
}

// Tinycast/Features/Snippets/Model/SnippetRepository.swift:135-138 recreates a removed folder on load.
#[test]
fn a_removed_library_folder_is_recreated_and_usable() {
    let dir = tempfile::tempdir().unwrap();
    let library = Snippets::open(&dir.path().join("Snippets")).unwrap();
    fs::remove_dir_all(library.folder()).unwrap();
    assert!(library.list().unwrap().records.is_empty());
    library.create(&draft("Again", "body", None)).unwrap();
    assert_eq!(library.list().unwrap().records.len(), 1);
}
