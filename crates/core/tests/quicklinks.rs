// Ported from Tinycast, Tests/QuicklinkTests.swift and Tests/QuicklinkCoordinatorTests.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

#![cfg(feature = "storage")]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use islandcast_core::text_items::Enabled;
use islandcast_core::text_items::placeholders::{
    Arguments, DateRequest, DynamicValues, TextContext,
};
use islandcast_core::text_items::quicklinks::{
    Attempt, Bindings, Destination, Draft, Error, Handler, Launch, LinkPlatform, Match, OpenError,
    OpenRequest, Preferences, Quicklinks, Shortcut, Source, request_open,
};

const DAY: i64 = 86_400_000;

fn draft(name: &str, link: &str) -> Draft {
    Draft {
        name: name.into(),
        link: link.into(),
        ..Draft::default()
    }
}

fn enable(store: &Quicklinks) {
    store
        .set_preferences(Preferences {
            enabled: true,
            ..Preferences::default()
        })
        .unwrap();
}

#[test]
fn detects_destination_shapes() {
    let home = Path::new("/home/example");
    for link in [
        "https://example.com",
        "example.com",
        "example.com:8443/path",
        "example.com?q=yes",
    ] {
        assert!(
            matches!(Destination::resolve(link, home), Some(Destination::Web(_))),
            "{link}"
        );
    }
    for link in [
        "smb://files.example.com/share",
        "afp://host/share",
        "ftp://host/file",
        "sftp://host/",
        "nfs://host/",
        "ftps://host/",
    ] {
        assert!(
            matches!(
                Destination::resolve(link, home),
                Some(Destination::Network(_))
            ),
            "{link}"
        );
    }
    for link in ["mailto:someone@example.com", "my-app://open?id=1"] {
        assert!(
            matches!(
                Destination::resolve(link, home),
                Some(Destination::DeepLink(_))
            ),
            "{link}"
        );
    }
    for link in [
        "",
        "search terms",
        "example.com:bad",
        "1.2",
        "single",
        "z:stuff",
        "app:12",
        "https:",
        "home/example",
    ] {
        assert_eq!(Destination::resolve(link, home), None, "{link}");
    }
    for (link, expected) in [
        ("~", "/home/example"),
        ("~/Test Folder", "/home/example/Test Folder"),
        ("/a folder/file", "/a folder/file"),
        ("file:///a%20folder", "/a folder"),
    ] {
        assert_eq!(
            Destination::resolve(link, home),
            Some(Destination::Path(expected.into())),
            "{link}"
        );
    }
}

#[test]
fn validates_and_trims_without_rewriting_draft_on_failure() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    assert!(matches!(
        store.create(&draft("  ", "example.com"), 0),
        Err(Error::EmptyName)
    ));
    assert!(matches!(
        store.create(&draft("Name", "   "), 0),
        Err(Error::EmptyLink)
    ));
    assert!(matches!(
        store.create(&draft("Name", "bad destination"), 0),
        Err(Error::InvalidDestination)
    ));
    assert!(matches!(
        store.create(&draft("N\0ame", "example.com"), 0),
        Err(Error::NullCharacter)
    ));
    let row = store
        .create(&draft("  Straße  ", "  https://example.com  "), 1)
        .unwrap();
    let invalid = draft("STRASSE", "other.example");
    assert!(matches!(
        store.create(&invalid, 2),
        Err(Error::DuplicateName)
    ));
    assert_eq!(invalid.name, "STRASSE");
    assert_eq!(row.draft.name, "Straße");
    assert_eq!(row.draft.link, "https://example.com");
    store.create(&draft("Another", &row.draft.link), 3).unwrap();
    store
        .create(&draft("Template", "{argument | raw}"), 4)
        .unwrap();
    assert!(matches!(
        store.edit(&row.id, &draft("Another", "example.com"), 5),
        Err(Error::DuplicateName)
    ));
    assert_eq!(store.find(&row.id).unwrap(), row);
}

#[test]
fn persists_identity_pin_and_bindings_and_cleans_up_on_delete() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    let row = store
        .create(
            &Draft {
                pinned: true,
                ..draft("Original", "example.com")
            },
            3,
        )
        .unwrap();
    let shortcut = Shortcut {
        key_code: 3,
        control: true,
        option: true,
        shift: false,
        command: false,
    };
    let bindings = Bindings {
        alias: Some(" alt  ".into()),
        shortcut: Some(shortcut),
        favorite: true,
    };
    store.set_bindings(&row.id, bindings).unwrap();
    store.record_visit(&row.id, "phrase", 4).unwrap();
    store.set_enabled(&row.id, Enabled::Off).unwrap();
    let edited = store
        .edit(
            &row.id,
            &Draft {
                pinned: true,
                ..draft("Edited", "example.org")
            },
            50,
        )
        .unwrap();
    assert_eq!(edited.id, row.id);
    assert_eq!(edited.created_at, 3);
    assert_eq!(edited.pinned_at, Some(3));
    assert!(!edited.enabled);
    assert_eq!(edited.bindings.alias.as_deref(), Some("alt"));
    drop(store);

    let mut store = Quicklinks::open(temp.path()).unwrap();
    assert_eq!(store.find(&row.id).unwrap(), edited);
    let duplicate = store.duplicate(&row.id, 100).unwrap();
    assert_eq!(duplicate.draft.name, "Edited Copy");
    assert_eq!(duplicate.created_at, 100);
    assert_eq!(duplicate.pinned_at, None);
    assert!(!duplicate.enabled);
    assert_eq!(duplicate.bindings, Bindings::default());
    assert_eq!(duplicate.usage_score(100), 1.0);
    assert_eq!(
        store.duplicate(&row.id, 101).unwrap().draft.name,
        "Edited Copy 2"
    );
    store.delete(&row.id).unwrap();
    assert!(matches!(
        store.edit(&row.id, &edited.draft, 200),
        Err(Error::Deleted)
    ));
}

#[test]
fn separates_settings_root_and_browser_visibility() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    let row = store.create(&draft("Docs", "example.com/path"), 0).unwrap();
    let hidden = store
        .create(
            &Draft {
                show_in_root: false,
                ..draft("Hidden", "other.example")
            },
            1,
        )
        .unwrap();
    let shortcut = Shortcut {
        key_code: 5,
        control: false,
        option: true,
        shift: false,
        command: true,
    };
    store
        .set_bindings(
            &hidden.id,
            Bindings {
                shortcut: Some(shortcut),
                ..Bindings::default()
            },
        )
        .unwrap();
    assert!(store.root_entries().unwrap().is_empty());
    assert!(store.browse("").unwrap().is_empty());
    assert_eq!(store.search("COM/PATH").unwrap()[0].id, row.id);
    enable(&store);
    assert_eq!(store.browse("hID").unwrap()[0].id, hidden.id);
    assert_eq!(store.root_entries().unwrap(), vec![row]);
    assert_eq!(
        store.shortcuts().unwrap(),
        vec![(hidden.id.clone(), shortcut)]
    );
    store
        .set_preferences(Preferences {
            enabled: true,
            show_in_launcher: false,
            confirm_browser_delete: false,
            ..Preferences::default()
        })
        .unwrap();
    assert!(store.root_entries().unwrap().is_empty());
    assert_eq!(store.browse("").unwrap().len(), 2);
    store.set_enabled(&hidden.id, Enabled::Off).unwrap();
    assert!(store.shortcuts().unwrap().is_empty());
    assert_eq!(store.list().unwrap().len(), 2);
    assert!(store.search("missing").unwrap().is_empty());
}

#[test]
fn orders_pins_by_time_and_repinning_appends() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    let z = store
        .create(
            &Draft {
                pinned: true,
                ..draft("Zulu", "example.com")
            },
            1,
        )
        .unwrap();
    let a = store.create(&draft("Alpha", "example.com"), 2).unwrap();
    let b = store
        .create(
            &Draft {
                pinned: true,
                ..draft("Bravo", "example.com")
            },
            3,
        )
        .unwrap();
    assert_eq!(store.list().unwrap(), vec![z.clone(), b.clone(), a.clone()]);
    let unpinned = store
        .edit(
            &z.id,
            &Draft {
                pinned: false,
                ..z.draft
            },
            4,
        )
        .unwrap();
    assert_eq!(
        store.list().unwrap(),
        vec![b.clone(), a.clone(), unpinned.clone()]
    );
    let repinned = store
        .edit(
            &z.id,
            &Draft {
                pinned: true,
                ..unpinned.draft
            },
            5,
        )
        .unwrap();
    assert_eq!(store.list().unwrap(), vec![b, repinned, a]);
}

#[test]
fn root_ranking_keeps_bounded_terms_and_decays() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    enable(&store);
    let row = store
        .create(&draft("Reference Manual", "example.com"), 0)
        .unwrap();
    let another = store
        .create(&draft("Reference Site", "example.com"), 0)
        .unwrap();
    store
        .set_bindings(
            &another.id,
            Bindings {
                alias: Some("ref".into()),
                ..Bindings::default()
            },
        )
        .unwrap();
    assert_eq!(store.root_search("ref", 0).unwrap()[0].id, another.id);
    assert_eq!(row.match_kind("rmnl", 0), Some(Match::Fuzzy));
    for query in [" First ", "SECOND", "third", "fourth", " quicklinks "] {
        store.record_visit(&row.id, query, DAY).unwrap();
    }
    let learned = store.find(&row.id).unwrap();
    assert_eq!(learned.learned_terms(DAY), ["second", "third", "fourth"]);
    assert_eq!(learned.match_kind("SECOND", DAY), Some(Match::Learned));
    assert!((learned.usage_score(11 * DAY) * 2.0 - learned.usage_score(DAY)).abs() < 1e-8);
    assert!(learned.learned_terms(18 * DAY).is_empty());
    assert_eq!(learned.usage_score(500 * DAY), 1.0);
    assert_eq!(store.root_search("quicklinks", DAY).unwrap().len(), 2);
}

#[test]
fn corrupt_database_is_left_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("quicklinks.sqlite3");
    let bytes = b"not a SQLite database";
    std::fs::write(&database, bytes).unwrap();
    assert!(matches!(
        Quicklinks::open(temp.path()),
        Err(Error::Storage(_))
    ));
    assert_eq!(std::fs::read(database).unwrap(), bytes);
}

#[test]
fn imports_partial_rows_and_exports_authored_values() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    assert!(matches!(store.export_json(), Err(Error::EmptyArchive)));
    assert!(matches!(
        store.import_json(b"{}", 0),
        Err(Error::InvalidArchive(_))
    ));
    assert!(matches!(
        store.import_json(b"[]", 0),
        Err(Error::EmptyArchive)
    ));
    let original = store.create(&draft("Original", "example.com"), 0).unwrap();
    store
        .set_bindings(
            &original.id,
            Bindings {
                alias: Some("local-alias".into()),
                favorite: true,
                shortcut: None,
            },
        )
        .unwrap();
    let input = br#"[
        {"name": "Same Name", "link": "example.com"},
        {"name": " same name ", "link": "other.example", "isEnabled": false,
         "showsInRootSearch": false, "openWithBundleID": "com.example.Reader",
         "iconSymbol": "paperplane", "createdAt": "2023-08-03T11:00:00Z",
         "pinnedAt": "2023-08-03T12:00:00Z"},
        {"name": "Invalid", "link": "words cannot open"},
        {"link": "third.example"}
    ]"#;
    let report = store.import_json(input, 0).unwrap();
    assert_eq!(
        (report.imported, report.duplicates, report.skipped()),
        (1, 1, 3)
    );
    assert_eq!(
        report
            .invalid
            .iter()
            .map(|row| row.index)
            .collect::<Vec<_>>(),
        [2, 3]
    );

    let export = store.export_json().unwrap();
    let text = std::str::from_utf8(&export).unwrap();
    assert!(text.contains("\"version\": 1"));
    assert!(text.contains("2023-08-03T11:00:00Z"));
    assert!(!text.contains("local-alias"));

    let second_temp = tempfile::tempdir().unwrap();
    let mut second = Quicklinks::open(second_temp.path()).unwrap();
    assert_eq!(second.import_json(&export, 42).unwrap().imported, 2);
    let imported = second.list().unwrap();
    let saved = store.list().unwrap();
    for (source, target) in saved.iter().zip(imported) {
        assert_ne!(source.id, target.id);
        assert_eq!(source.draft, target.draft);
        assert_eq!(source.pinned_at, target.pinned_at);
        assert_eq!(source.created_at, target.created_at);
        assert_eq!(source.enabled, target.enabled);
        assert_eq!(target.bindings, Bindings::default());
    }
}

#[test]
fn export_replaces_the_destination_without_writing_through_a_link() {
    let folder = tempfile::tempdir().unwrap();
    let mut links = Quicklinks::open(folder.path()).unwrap();
    let original = folder.path().join("original.json");
    let destination = folder.path().join("Quicklinks.json");
    std::fs::write(&original, b"existing export").unwrap();
    std::os::unix::fs::symlink(&original, &destination).unwrap();

    assert!(matches!(
        links.export_to(&destination),
        Err(Error::EmptyArchive)
    ));
    assert!(
        std::fs::symlink_metadata(&destination)
            .unwrap()
            .is_symlink()
    );
    links
        .create(&draft("Fixture", "https://example.invalid/"), 0)
        .unwrap();
    links.export_to(&destination).unwrap();

    assert_eq!(std::fs::read(&original).unwrap(), b"existing export");
    assert!(
        !std::fs::symlink_metadata(&destination)
            .unwrap()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        links.export_json().unwrap()
    );
    assert_eq!(
        links
            .import_json(&std::fs::read(destination).unwrap(), 0)
            .unwrap()
            .duplicates,
        1
    );
}

#[test]
fn export_keeps_the_existing_mode_and_reports_io_errors_once() {
    use std::{error::Error as _, fs, os::unix::fs::PermissionsExt as _};

    let folder = tempfile::tempdir().unwrap();
    let mut links = Quicklinks::open(folder.path()).unwrap();
    links
        .create(&draft("Fixture", "https://example.invalid/"), 0)
        .unwrap();
    let destination = folder.path().join("Quicklinks.json");
    fs::write(&destination, b"existing export").unwrap();
    fs::set_permissions(&destination, fs::Permissions::from_mode(0o640)).unwrap();
    links.export_to(&destination).unwrap();
    let mode = fs::metadata(&destination).unwrap().permissions().mode() & 0o777;
    let directory = folder.path().join("not-a-file");
    fs::create_dir(&directory).unwrap();
    let error = links.export_to(&directory).unwrap_err();
    assert!(error.source().is_some());
    assert_eq!(
        (mode, error.to_string().as_str()),
        (0o640, "could not write quicklink export")
    );
}

#[test]
fn import_database_failure_rolls_back_and_keeps_old_rows() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    store.create(&draft("Original", "example.com"), 0).unwrap();
    let conn = rusqlite::Connection::open(temp.path().join("quicklinks.sqlite3")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER reject_row BEFORE INSERT ON quicklinks
        WHEN new.name = 'rejected' BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;",
    )
    .unwrap();
    let json =
        br#"[{"name":"First","link":"first.example"},{"name":"Rejected","link":"second.example"}]"#;
    assert!(matches!(store.import_json(json, 0), Err(Error::Storage(_))));
    assert_eq!(store.list().unwrap().len(), 1);
}

struct Fixed;

impl DynamicValues for Fixed {
    fn format_date(&self, _: &DateRequest) -> String {
        "fixed date".into()
    }
    fn uuid(&self) -> String {
        "fixed-id".into()
    }
}

#[test]
fn activation_prompts_for_arguments_before_selection_and_keeps_override() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    let row = store
        .create(
            &Draft {
                bundle_id: Some("com.example.Browser".into()),
                ..draft(
                    "Find",
                    "example.com/{argument name=x}/{argument name=y default=local}?q={selection}",
                )
            },
            0,
        )
        .unwrap();
    let root = Source::Root {
        query: "find",
        now: DAY,
    };
    let mut arguments = Arguments::from([("x".into(), " ".into())]);
    let attempt = Attempt {
        source: root,
        handler: Handler::SystemDefault,
        arguments: &arguments,
        context: &TextContext::default(),
        home: Path::new("/"),
    };
    assert!(matches!(
        request_open(&mut store, &row.id, &attempt, &Fixed),
        Err(OpenError::Unavailable)
    ));
    enable(&store);
    let launch = request_open(&mut store, &row.id, &attempt, &Fixed).unwrap();
    assert!(
        matches!(launch, Launch::Arguments { missing, handler: Handler::SystemDefault } if missing.len() == 1 && missing[0].name == "x")
    );
    let handler = attempt.handler;
    arguments.insert("x".into(), "A/B".into());
    let attempt = Attempt {
        source: root,
        handler,
        arguments: &arguments,
        context: &TextContext::default(),
        home: Path::new("/"),
    };
    assert_eq!(
        request_open(&mut store, &row.id, &attempt, &Fixed).unwrap(),
        Launch::SelectionRequired
    );
    let context = TextContext::new(None, &[], "two words".into());
    let attempt = Attempt {
        context: &context,
        ..attempt
    };
    assert_eq!(
        request_open(&mut store, &row.id, &attempt, &Fixed).unwrap(),
        Launch::Open(OpenRequest {
            destination: Destination::Web("https://example.com/A%2FB/local?q=two%20words".into()),
            bundle_id: None
        })
    );
    // The launcher's ranking learns the query, so Reset Ranking forgets it everywhere.
    assert!(store.find(&row.id).unwrap().learned_terms(DAY).is_empty());
}

#[derive(Default)]
struct FakePlatform {
    copied: RefCell<Vec<String>>,
    revealed: RefCell<Vec<PathBuf>>,
    opened: RefCell<Vec<OpenRequest>>,
}

impl LinkPlatform for FakePlatform {
    fn path_exists(&self, path: &Path) -> bool {
        path == Path::new("/exists")
    }
    fn open(
        &self,
        request: &OpenRequest,
        complete: impl FnOnce(Result<(), OpenError>) + Send + 'static,
    ) {
        self.opened.borrow_mut().push(request.clone());
        complete(match &request.bundle_id {
            Some(bundle) if bundle == "com.example.Missing" => {
                Err(OpenError::MissingHandler(bundle.clone()))
            }
            Some(_) => Err(OpenError::Refused("test refusal".into())),
            None => Ok(()),
        });
    }
    fn copy_link(&self, text: &str) -> Result<(), OpenError> {
        if text == "/refuse" {
            return Err(OpenError::CopyFailed);
        }
        self.copied.borrow_mut().push(text.into());
        Ok(())
    }
    fn reveal_path(&self, path: &Path) -> Result<(), OpenError> {
        self.revealed.borrow_mut().push(path.into());
        Ok(())
    }
}

fn run(request: &OpenRequest, platform: &FakePlatform) -> Result<(), OpenError> {
    let (send, receive) = mpsc::channel();
    request.run(platform, move |result| send.send(result).unwrap());
    receive.try_recv().unwrap()
}

#[test]
fn handles_system_open_copy_reveal_errors_and_default_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    let system = FakePlatform::default();
    let template = store.create(&draft("Copy", "~/a/{date}"), 0).unwrap();
    let local = store.create(&draft("Local", "/exists"), 0).unwrap();
    let refusing = store.create(&draft("Refusal", "/refuse"), 0).unwrap();
    store.copy(&template.id, &system).unwrap();
    assert_eq!(*system.copied.borrow(), ["~/a/{date}"]);
    assert!(matches!(
        store.copy(&refusing.id, &system),
        Err(OpenError::CopyFailed)
    ));
    assert!(matches!(
        store.reveal(&template.id, Path::new("/"), &system),
        Err(OpenError::Unresolved)
    ));
    store.reveal(&local.id, Path::new("/"), &system).unwrap();
    assert_eq!(*system.revealed.borrow(), [PathBuf::from("/exists")]);

    let request = OpenRequest {
        destination: Destination::Path("/exists".into()),
        bundle_id: Some("com.example.Missing".into()),
    };
    assert!(matches!(
        run(&request, &system),
        Err(OpenError::MissingHandler(_))
    ));
    assert!(run(&request.use_default_handler(), &system).is_ok());
    let refusal = OpenRequest {
        bundle_id: Some("com.example.Refused".into()),
        ..request.clone()
    };
    assert!(matches!(run(&refusal, &system), Err(OpenError::Refused(_))));
    let missing = OpenRequest {
        destination: Destination::Path("/missing".into()),
        ..request
    };
    assert!(matches!(
        run(&missing, &system),
        Err(OpenError::MissingPath(_))
    ));
    assert_eq!(system.opened.borrow().len(), 3);
}

#[test]
fn internal_links_dispatch_without_allowing_quicklink_chaining() {
    let dir = tempfile::tempdir().unwrap();
    let mut library = Quicklinks::open(dir.path()).unwrap();
    enable(&library);
    let internal = library
        .create(&draft("Search", "islandcast://search?query=text"), 0)
        .unwrap();
    let chained = library
        .create(
            &draft("Chain", "islandcast://member@%71uicklink/another"),
            0,
        )
        .unwrap();
    let arguments = Arguments::new();
    let context = TextContext::default();
    let attempt = Attempt {
        source: Source::Shortcut,
        handler: Handler::Configured,
        arguments: &arguments,
        context: &context,
        home: Path::new("/"),
    };
    assert!(matches!(
        request_open(&mut library, &internal.id, &attempt, &Fixed),
        Ok(Launch::Internal(_))
    ));
    assert!(matches!(
        request_open(&mut library, &chained.id, &attempt, &Fixed),
        Err(OpenError::ChainedQuicklink)
    ));
}

#[test]
fn shortcut_uses_selection_for_first_text_argument_and_can_resume_after_empty_copy() {
    use islandcast_core::text_items::quicklinks::request_open_after_selection;

    let dir = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(dir.path()).unwrap();
    store
        .set_preferences(Preferences {
            enabled: true,
            pass_selected_text: true,
            ..Preferences::default()
        })
        .unwrap();
    let row = store
        .create(&draft("Search", "https://example.com/?q={argument}"), 0)
        .unwrap();
    let arguments = Arguments::new();
    let mut context = TextContext::default();
    let attempt = Attempt {
        source: Source::Shortcut,
        handler: Handler::Configured,
        arguments: &arguments,
        context: &context,
        home: Path::new("/"),
    };
    assert!(matches!(
        request_open(&mut store, &row.id, &attempt, &Fixed),
        Ok(Launch::SelectionRequired)
    ));
    assert!(matches!(
        request_open_after_selection(&mut store, &row.id, &attempt, &Fixed),
        Ok(Launch::Arguments { .. })
    ));

    context.selection = " \n".into();
    let attempt = Attempt {
        source: Source::Shortcut,
        handler: Handler::Configured,
        arguments: &arguments,
        context: &context,
        home: Path::new("/"),
    };
    assert!(matches!(
        request_open_after_selection(&mut store, &row.id, &attempt, &Fixed),
        Ok(Launch::Arguments { .. })
    ));

    context.selection = "  selected value\n".into();
    let attempt = Attempt {
        source: Source::Shortcut,
        handler: Handler::Configured,
        arguments: &arguments,
        context: &context,
        home: Path::new("/"),
    };
    let launch = request_open_after_selection(&mut store, &row.id, &attempt, &Fixed).unwrap();
    assert!(
        matches!(launch, Launch::Open(request) if request.destination == Destination::Web("https://example.com/?q=selected%20value".into()))
    );
}

// Tinycast/Features/Quicklinks/Model/Quicklink.swift:79-81 reads null flags as missing, and
// QuicklinkStore.swift:224-230 drops a blank app or icon.
#[test]
fn import_reads_null_flags_and_drops_blank_optional_fields() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Quicklinks::open(temp.path()).unwrap();
    let input = br#"[{"name": "Docs", "link": "example.com", "isEnabled": null,
        "showsInRootSearch": null, "openWithBundleID": "  ", "iconSymbol": " book "}]"#;
    assert_eq!(store.import_json(input, 0).unwrap().imported, 1);
    let row = &store.list().unwrap()[0];
    assert!(row.enabled && row.draft.show_in_root);
    assert_eq!(row.draft.bundle_id, None);
    assert_eq!(row.draft.icon.as_deref(), Some("book"));
}
