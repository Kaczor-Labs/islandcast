// Ported from Tinycast fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b (AGPL-3.0-or-later).
// Tests/nc-Taildrop-module-test.swift (model and send engine).

use std::cell::RefCell;

use super::*;

const LAPTOP: &str = "command:nc-taildrop-to-test-laptop";
const OFFLINE: &str = "command:nc-taildrop-to-test-tablet";
const LISTING: &str =
    "100.64.0.2\tTest Laptop\n100.64.0.3\tTest Phone\nfd7a:115c:a1e0::2\tTest Tablet\toffline\n";

/// The device the user picked from the standard listing, or one that is no longer listed.
fn listed(id: &str) -> Device {
    parse_devices(LISTING)
        .into_iter()
        .find(|device| device.id == id)
        .unwrap_or_else(|| Device {
            address: "100.64.0.99".into(),
            id: id.into(),
            name: "Gone".into(),
            online: true,
        })
}

#[test]
fn parses_devices_in_order_without_allowing_cli_options_or_duplicate_ids() {
    let devices = parse_devices(&format!(
        "{LISTING}# a warning\n\tnameless\n--flag\tbad\n100.64.0.9\ttest-laptop\n"
    ));
    let names: Vec<_> = devices.iter().map(Device::name).collect();
    assert_eq!(names, ["Test Laptop", "Test Phone", "Test Tablet"]);
    assert_eq!(devices[0].id(), LAPTOP);
    assert_eq!(devices[1].id(), "command:nc-taildrop-to-test-phone");
    assert_eq!(devices[2].id(), OFFLINE);
    assert!(devices[0].online && devices[1].online && !devices[2].online);
    assert_eq!(devices[2].address, "fd7a:115c:a1e0::2");
    assert!(parse_devices("100.64.0.999\tbad\nabc\tbad\nno tabs").is_empty());
    assert!(owns_command(LAPTOP) && owns_command(STATUS_ID));
    assert!(!owns_command("command:nc-taildrop-toggle"));
}

#[test]
fn explains_listing_errors_from_status_and_the_last_stderr_line() {
    let status = |state| format!(r#"{{"BackendState": "{state}"}}"#);
    for state in ["NeedsLogin", "NeedsMachineAuth"] {
        assert_eq!(listing_failure(&status(state), ""), Failure::SignedOut);
    }
    for state in ["Stopped", "NoState"] {
        assert_eq!(listing_failure(&status(state), ""), Failure::NotRunning);
    }
    assert_eq!(listing_failure("", "cannot connect"), Failure::NotRunning);
    assert_eq!(
        listing_failure(&status("Running"), "warn\nfile sharing not enabled\n \n"),
        Failure::Refused("file sharing not enabled".into())
    );
    assert_eq!(refusal(" \n"), Failure::Tool);
    assert_eq!(
        refusal(&"👩‍💻".repeat(130)),
        Failure::Refused("👩‍💻".repeat(120))
    );
}

#[test]
fn uses_local_paths_and_zips_duplicate_folder_names_and_app_bundles() {
    for (raw, path) in [
        ("file:///work/Report%20Final.pdf", "/work/Report Final.pdf"),
        ("file:///work/Docs/", "/work/Docs"),
        ("/work/a.txt", "/work/a.txt"),
        ("/", "/"),
    ] {
        assert_eq!(local_path(raw).as_deref(), Some(Path::new(path)));
    }
    assert_eq!(local_path("https://example.com/a.txt"), None);
    assert_eq!(local_path("file://example.com/a.txt"), None);
    let uploads = uploads(
        [
            ("/a/one.txt", false),
            ("/a/Docs", true),
            ("/b/Docs", true),
            ("/a/App.app", true),
        ]
        .into_iter()
        .map(|(path, folder)| (PathBuf::from(path), folder)),
        Path::new("/scratch"),
    );
    assert_eq!(uploads[0].source, Path::new("/a/one.txt"));
    assert_eq!(
        uploads
            .iter()
            .map(|upload| upload.archive.as_deref())
            .collect::<Vec<_>>(),
        [
            None,
            Some(Path::new("/scratch/Docs.zip")),
            Some(Path::new("/scratch/Docs 2.zip")),
            Some(Path::new("/scratch/App.app.zip"))
        ]
    );
}

struct World {
    cli: Option<&'static str>,
    trusted: bool,
    listing: &'static str,
    status: Option<&'static str>,
    selection: Result<Vec<String>, Failure>,
    zip_ok: bool,
    copy_error: Option<Failure>,
    calls: RefCell<Vec<(String, Vec<OsString>)>>,
    reads: std::cell::Cell<usize>,
    scratch: RefCell<Option<PathBuf>>,
}

impl Default for World {
    fn default() -> Self {
        Self {
            cli: Some(CLI_PATHS[0]),
            trusted: true,
            listing: LISTING,
            status: None,
            selection: Ok(Vec::new()),
            zip_ok: true,
            copy_error: None,
            calls: RefCell::default(),
            reads: std::cell::Cell::default(),
            scratch: RefCell::default(),
        }
    }
}

impl System for World {
    fn cli(&self) -> Option<&'static str> {
        self.cli
    }
    fn trusted(&self, _: &str) -> bool {
        self.trusted
    }

    fn run(&self, tool: &str, args: &[OsString]) -> Result<Output, Failure> {
        self.calls
            .borrow_mut()
            .push((tool.to_owned(), args.to_vec()));
        let mut output = Output {
            success: true,
            ..Output::default()
        };
        if tool == ZIP_TOOL {
            output.success = self.zip_ok;
        } else if args == ["file", "cp", "--targets"] {
            output.success = self.status.is_none();
            output.text = self.listing.to_owned();
        } else if args == ["status", "--json"] {
            output.text = self.status.unwrap_or_default().to_owned();
        } else if let Some(error) = &self.copy_error {
            match error {
                Failure::Refused(reason) => {
                    output.success = false;
                    output.errors = format!("# warning\n{reason}\n");
                }
                _ => return Err(error.clone()),
            }
        }
        Ok(output)
    }

    fn finder_selection(&self) -> Result<Vec<String>, Failure> {
        self.reads.set(self.reads.get() + 1);
        self.selection.clone()
    }

    fn is_folder(&self, path: &Path) -> Option<bool> {
        (path != Path::new("/gone")).then(|| path.ends_with("Docs"))
    }

    fn scratch(&self) -> Result<tempfile::TempDir, Failure> {
        let folder = tempfile::tempdir().map_err(|_| Failure::Tool)?;
        self.scratch.replace(Some(folder.path().into()));
        Ok(folder)
    }

    fn check_cancelled(&self) -> Result<(), Failure> {
        Ok(())
    }
}

impl World {
    fn with_selection(mut self, paths: &[&str]) -> Self {
        self.selection = Ok(paths.iter().map(|path| (*path).to_owned()).collect());
        self
    }

    fn scratch_was_removed(&self) -> PathBuf {
        let scratch = self
            .scratch
            .borrow()
            .clone()
            .expect("the send prepared a scratch folder");
        assert!(!scratch.exists());
        scratch
    }
}

#[test]
fn listing_hides_missing_cli_and_uses_one_status_command_for_other_failures() {
    let mut world = World {
        cli: None,
        ..World::default()
    };
    let missing = devices(&world);
    assert_eq!(missing, Err(Failure::NotInstalled));
    assert!(world.calls.borrow().is_empty());
    assert!(entries(Some(&missing)).is_empty());

    world.cli = Some(CLI_PATHS[0]);
    world.trusted = false;
    let untrusted = devices(&world);
    assert_eq!(untrusted, Err(Failure::Untrusted));
    assert!(world.calls.borrow().is_empty());
    assert_eq!(entries(Some(&untrusted))[0].id, STATUS_ID);

    world.trusted = true;
    world.status = Some(r#"{"BackendState":"NeedsLogin"}"#);
    assert_eq!(devices(&world), Err(Failure::SignedOut));
    let calls = world.calls.take();
    assert_eq!(calls[0].1, ["file", "cp", "--targets"]);
    assert_eq!(calls[1].1, ["status", "--json"]);
    assert_eq!(calls.len(), 2);

    world.listing = "";
    world.status = None;
    assert_eq!(devices(&world), Err(Failure::NoDevices));
    let listed = Ok(parse_devices(LISTING));
    let entries = entries(Some(&listed));
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Taildrop to Test Laptop",
            "Taildrop to Test Phone",
            "Taildrop to Test Tablet"
        ]
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry.symbol.as_deref() == Some(SYMBOL))
    );
}

#[test]
fn sends_in_finder_order_with_one_argument_per_path_and_progress_per_item() {
    let world = World::default().with_selection(&[
        "file:///work/a.txt",
        "file:///work/b%20c.pdf",
        "file:///work/Docs/",
        "file:///gone",
    ]);
    let mut steps = Vec::new();
    assert_eq!(
        send(&listed(LAPTOP), &world, |done, total| steps
            .push((done, total))),
        Ok(3)
    );
    assert_eq!(steps, [(0, 3), (1, 3), (2, 3)]);
    assert_eq!(Progress::sending("Test Laptop", 0, 1).fraction, None);
    let progress = Progress::sending("Test Laptop", 2, 3);
    assert_eq!(progress.text, "Sending 3 items to Test Laptop");
    assert_eq!(progress.fraction, Some(2.0 / 3.0));
    let scratch = world.scratch_was_removed().join("Docs.zip");
    let archive = scratch.to_str().expect("test tempdir has a UTF-8 path");
    let calls = world.calls.take();
    let expected: &[(&str, &[&str])] = &[
        (CLI_PATHS[0], &["file", "cp", "--targets"]),
        (CLI_PATHS[0], &["file", "cp", "/work/a.txt", "100.64.0.2:"]),
        (
            CLI_PATHS[0],
            &["file", "cp", "/work/b c.pdf", "100.64.0.2:"],
        ),
        (
            ZIP_TOOL,
            &["-c", "-k", "--keepParent", "/work/Docs", archive],
        ),
        (CLI_PATHS[0], &["file", "cp", archive, "100.64.0.2:"]),
    ];
    assert_eq!(calls.len(), expected.len());
    for ((tool, args), (expected_tool, expected_args)) in calls.iter().zip(expected) {
        assert_eq!(tool, expected_tool);
        assert_eq!(args, expected_args);
    }
}

#[test]
fn unavailable_device_or_selection_prevents_sending() {
    let mut world = World::default().with_selection(&["/gone"]);
    let send_to = |id, world: &World| send(&listed(id), world, |_, _| {});
    assert_eq!(
        send_to(OFFLINE, &world),
        Err(Failure::DeviceOffline("Test Tablet".into()))
    );
    assert_eq!(
        send_to("command:nc-taildrop-to-gone", &world),
        Err(Failure::DeviceGone)
    );
    assert_eq!(world.reads.get(), 0);
    assert_eq!(send_to(LAPTOP, &world), Err(Failure::NothingSelected));
    world.selection = Err(Failure::FinderAutomation);
    assert_eq!(send_to(LAPTOP, &world), Err(Failure::FinderAutomation));
    assert!(world.scratch.borrow().is_none());
    assert!(
        world
            .calls
            .borrow()
            .iter()
            .all(|(_, args)| args == &["file", "cp", "--targets"])
    );
}

#[test]
fn zip_error_cli_refusal_and_cancellation_stop_and_clean_up() {
    let mut world = World {
        zip_ok: false,
        ..World::default()
    }
    .with_selection(&["/work/Docs", "/work/a.txt"]);
    let run = |world: &World| send(&listed(LAPTOP), world, |_, _| {});
    assert_eq!(run(&world), Err(Failure::ZipFailed("Docs".into())));
    assert_eq!(world.calls.take().len(), 2);
    world.scratch_was_removed();

    world.zip_ok = true;
    for error in [
        Failure::Refused("permission denied".into()),
        Failure::Cancelled,
    ] {
        world.copy_error = Some(error.clone());
        assert_eq!(run(&world), Err(error));
        assert_eq!(world.calls.take().len(), 3);
        world.scratch_was_removed();
    }
}

#[test]
fn a_different_device_with_the_same_id_does_not_receive_the_selection() {
    let mut world = World::default().with_selection(&["/work/a.txt"]);
    let chosen = listed(LAPTOP);
    world.listing = "100.64.0.9\ttest-laptop\n100.64.0.2\tTest Laptop\n";
    assert_eq!(send(&chosen, &world, |_, _| {}), Err(Failure::DeviceGone));
    assert_eq!(
        world.reads.get(),
        0,
        "Finder is not read for a vanished target"
    );
    assert!(
        world
            .calls
            .borrow()
            .iter()
            .all(|(_, args)| args == &["file", "cp", "--targets"]),
        "nothing is sent to the other device"
    );
}
