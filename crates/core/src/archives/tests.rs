// Ported from Tinycast, Tests/nc-Archives-{model,module,compress,password,recovery}-test.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::*;

#[test]
fn routes_compound_names_and_split_volumes() {
    for (file, engine, stem) in [
        ("Trip.TAR.ZST", Engine::Bsdtar, "Trip"),
        ("Trip.TGZ", Engine::HatchZip, "Trip"),
        ("Trip.tar.bz2", Engine::HatchZip, "Trip"),
        ("Trip.rar", Engine::HatchZip, "Trip"),
        ("Trip.part11.RAR", Engine::HatchZip, "Trip"),
        ("Trip.R09", Engine::HatchZip, "Trip"),
        ("Trip.7z.001", Engine::HatchZip, "Trip"),
        ("Trip.017", Engine::HatchZip, "Trip"),
        ("Trip.sitx", Engine::Unar, "Trip"),
        ("Trip.gz", Engine::Gzip, "Trip"),
    ] {
        assert_eq!(
            Route::for_name(file),
            Some(Route {
                engine,
                stem: stem.to_owned()
            })
        );
    }
    assert!(Route::for_name(".zip").is_none());
    assert!(Route::for_name("Trip.txt").is_none());
}

#[test]
fn selection_uses_the_complete_name_and_keeps_links() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Trip");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("notes.txt");
    fs::write(&file, "notes").unwrap();
    let link = folder.join("link");
    symlink("missing.txt", &link).unwrap();

    let one = CompressionPlan::new(Format::Zip, vec![file.clone(), file.clone()]).unwrap();
    assert_eq!(one.label(), "notes.txt.zip");
    assert!(!one.zip_copies);
    assert!(
        CompressionPlan::new(Format::Zip, vec![link.clone()])
            .unwrap()
            .zip_copies
    );
    let plan = CompressionPlan::new(Format::TarZstd, vec![file, link]).unwrap();
    assert_eq!(plan.label(), "Trip.tar.zst");

    symlink("missing", folder.join("Trip.tar.zst")).unwrap();
    let staged = dir.path().join("staged");
    fs::write(&staged, "staged").unwrap();
    let made = plan.publish(&staged, placement::exclusive).unwrap();
    assert_eq!(name(&made), "Trip 2.tar.zst");
    assert_eq!(
        fs::read_link(folder.join("Trip.tar.zst")).unwrap(),
        Path::new("missing")
    );
}

#[test]
fn selection_refuses_root_empty_mixed_folders_and_special_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    let folder = dir.path().join("folder");
    fs::write(&file, "value").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("inside"), "value").unwrap();
    let socket = dir.path().join("socket");
    let _listening = std::os::unix::net::UnixListener::bind(&socket).unwrap();

    let zip = |paths| CompressionPlan::new(Format::Zip, paths);
    assert!(matches!(zip(Vec::new()), Err(Error::EmptySelection)));
    assert!(matches!(
        zip(vec![PathBuf::from("/")]),
        Err(Error::NotCompressible(_))
    ));
    assert!(matches!(
        zip(vec![file, folder.join("inside")]),
        Err(Error::SeveralFolders)
    ));
    assert!(matches!(zip(vec![socket]), Err(Error::NotCompressible(_))));
}

#[test]
fn names_fit_with_room_for_a_counter_and_preserve_graphemes() {
    let dir = tempfile::tempdir().unwrap();
    let stem = format!("{}{}", "x".repeat(242), "é\u{301}🙂");
    let path = dir.path().join(&stem);
    fs::write(&path, "").unwrap();
    let plan = CompressionPlan::new(Format::TarZstd, vec![path]).unwrap();
    assert_eq!(plan.label(), format!("{}.tar.zst", "x".repeat(242)));
}

#[test]
fn listing_refuses_nonlocal_paths_and_children_of_links() {
    let unsafe_names = [
        "/other/place",
        "folder/../place",
        "C:/place",
        "folder\\..\\place",
    ];
    for name in unsafe_names {
        assert!(
            matches!(
                listing::validate(Engine::HatchZip, &hatch_listing(&[name]), 500),
                Err(Error::Unsafe(_))
            ),
            "{name}"
        );
    }
    for names in [
        vec!["linked (symlink)", "linked/child"],
        vec!["linked (symlink)", "LINKED/child"],
        vec!["Report", "report"],
        vec!["café/item", "cafe\u{301}/another"],
        vec!["one (link to ../other)"],
    ] {
        assert!(
            matches!(
                listing::validate(Engine::HatchZip, &hatch_listing(&names), 500),
                Err(Error::Unsafe(_))
            ),
            "{names:?}"
        );
    }
    assert!(
        listing::validate(
            Engine::HatchZip,
            &hatch_listing(&["one", "link (symlink)"]),
            500
        )
        .is_ok()
    );
}

#[test]
fn listings_refuse_malformed_rows_and_excessive_expansion() {
    assert!(matches!(
        listing::validate(Engine::HatchZip, "          Size  Name\n", 400),
        Err(Error::Listing)
    ));
    assert!(matches!(
        listing::validate(Engine::Bsdtar, "not a tar listing", 400),
        Err(Error::Listing)
    ));
    let listing = "      6 GB  large\n1 files, 6 GB uncompressed, 4 MB archive\n";
    assert!(matches!(
        listing::validate(Engine::HatchZip, listing, 400),
        Err(Error::Unsafe(_))
    ));
    assert!(
        listing::validate(
            Engine::Unar,
            r#"{"lsarContents":[{"XADFileName":"name","XADFileSize":3}]}"#,
            400
        )
        .is_ok()
    );
}

#[test]
fn listings_tell_folders_from_files_in_every_engine() {
    let tar = "drwxr-xr-x  0 me staff 0 Jan  1 12:00 one/\n\
               -rw-r--r--  0 me staff 6 Jan  1 12:00 one/a.txt\n";
    assert!(listing::validate(Engine::Bsdtar, tar, 400).is_ok());
    let clash = "-rw-r--r--  0 me staff 6 Jan  1 12:00 one\n\
                 -rw-r--r--  0 me staff 6 Jan  1 12:00 one/a.txt\n";
    assert!(matches!(
        listing::validate(Engine::Bsdtar, clash, 400),
        Err(Error::Unsafe(_))
    ));
    let lsar = |folder| {
        format!(
            r#"{{"lsarContents":[{{"XADFileName":"one","XADIsDirectory":{folder}}},
               {{"XADFileName":"one/a.txt","XADFileSize":null}}]}}"#
        )
    };
    assert!(listing::validate(Engine::Unar, &lsar("1"), 400).is_ok());
    assert!(matches!(
        listing::validate(Engine::Unar, &lsar("false"), 400),
        Err(Error::Unsafe(_))
    ));
}

#[test]
fn listing_rejects_excess_retained_prefix_data() {
    let name = "folder/".repeat(2_500) + "item";
    assert!(matches!(
        listing::validate(Engine::HatchZip, &hatch_listing(&[&name]), 500),
        Err(Error::Listing)
    ));
}

fn hatch_listing(names: &[&str]) -> String {
    let mut listing = String::new();
    for name in names {
        use std::fmt::Write as _;
        writeln!(listing, "       0 B  {name}").unwrap();
    }
    use std::fmt::Write as _;
    writeln!(
        listing,
        "{} files, 0 B uncompressed, 500 B archive",
        names.len()
    )
    .unwrap();
    listing
}

fn test_tools(tool: &str) -> Option<PathBuf> {
    static PROGRAMS: OnceLock<tempfile::TempDir> = OnceLock::new();
    let tools = PROGRAMS.get_or_init(|| {
        let temp = tempfile::tempdir().unwrap();
        write_program(
            temp.path(),
            "hatchzip",
            r#"#!/bin/sh
case "$1:${2##*/}" in
list:*.listed.zip) cat "$2"; exit 0 ;;
extract:*.listed.zip)
  # A naive tool: it writes every listed name under the output folder, and a half-way
  # failure stops after the first one.
  sed '$d' "$2" | cut -c13- | while IFS= read -r entry; do
    mkdir -p "$(dirname "$4/$entry")" && printf x > "$4/$entry"
    case "$2" in *half*) exit 4 ;; esac
  done
  exit $? ;;
esac
case "$1" in
list)
  case "${2##*/}" in
    locked.zip|proven.zip)
      [ "${HATCHZIP_PASSWORD:-}" = 'right password' ] || exit 5 ;;
    recover.7z|elsewhere.7z)
      [ "${HATCHZIP_PASSWORD:-}" = 'right password' ] || exit 5 ;;
    swapped.zip) printf replaced > "$2.new" && mv "$2.new" "$2" ;;
  esac
  printf '%s\n' '       3 B  notes.txt' '1 file, 3 B uncompressed, 300 B archive' ;;
extract)
  case "${2##*/}" in
    damaged.zip) printf partial > "$4/notes.txt"; exit 4 ;;
    recover.7z) [ -f "$4/checkpoint" ] || exit 1; rm "$4/checkpoint" ;;
    elsewhere.7z) printf '%s\n' 'already partially extracted to another directory' >&2; exit 1 ;;
    nospace.zip) [ "$6" = "-y" ] || exit 3 ;;
    proven.zip) exit 5 ;;
    late.zip) [ "${HATCHZIP_PASSWORD:-}" = 'right password' ] || exit 5 ;;
    rewritten.zip) printf rewritten > "$2.new" && mv "$2.new" "$2" ;;
  esac
  [ "$6" != "-y" ] || rm "$2"
  printf abc > "$4/notes.txt" ;;
check) printf '%s\n' 'Needs 3 B more' ;;
restore) exit 0 ;;
esac
"#,
        );
        write_program(
            temp.path(),
            "ditto",
            r#"#!/bin/sh
out=
for arg in "$@"; do out="$arg"; done
printf partial > "$out"
exit 1
"#,
        );
        temp
    });
    let path = tools.path().join(tool);
    path.is_file().then_some(path)
}

fn write_program(dir: &Path, name: &str, source: &str) {
    let path = dir.join(name);
    fs::write(&path, source).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if from.symlink_metadata()?.is_symlink() {
        symlink(fs::read_link(from)?, to)
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

#[test]
fn a_password_proven_by_the_listing_is_not_asked_for_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("proven.zip");
    fs::write(&path, "data").unwrap();
    let tools = Tools::new(test_tools, copy, placement::exclusive);
    let mut asked = 0;
    let end = tools.extract(
        &Job::new(path, false),
        None,
        &Cancellation::default(),
        |question| {
            asked += 1;
            matches!(question, Question::Password { .. }).then(|| "right password".into())
        },
    );
    assert_eq!(asked, 1);
    assert!(
        matches!(end.result, Err(Error::Password)),
        "{:?}",
        end.result
    );
    assert_eq!(left_in(dir.path()), ["proven.zip"]);
}

#[test]
fn extraction_asks_up_to_three_passwords_and_places_beside_the_archive() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locked.zip");
    fs::write(&path, "data").unwrap();
    fs::write(dir.path().join("notes.txt"), "existing").unwrap();
    let tools = Tools::new(test_tools, copy, placement::exclusive);
    let job = Job::new(path.clone(), false);
    let mut asked = Vec::new();
    let end = tools.extract(&job, None, &Cancellation::default(), |question| {
        let Question::Password { wrong } = question else {
            panic!("expected a password prompt")
        };
        asked.push(wrong);
        Some(
            if asked.len() < 3 {
                "wrong"
            } else {
                "right password"
            }
            .into(),
        )
    });
    assert_eq!(asked, [false, true, true]);
    assert_eq!(end.result.unwrap().unwrap(), dir.path().join("notes 2.txt"));
    assert_eq!(fs::read(dir.path().join("notes 2.txt")).unwrap(), b"abc");
    assert_eq!(fs::read(dir.path().join("notes.txt")).unwrap(), b"existing");
    assert!(path.exists());
    assert!(!job.staging().exists());

    let mut asked = 0;
    let end = tools.extract(&job, None, &Cancellation::default(), |_| {
        asked += 1;
        Some("wrong".into())
    });
    assert_eq!(asked, 3);
    assert!(matches!(end.result, Err(Error::Password)));
    assert!(!job.staging().exists());
}

/// Builds an archive whose listing is its own content, for the naive test tool.
fn listed_archive(dir: &Path, name: &str, entries: &[&str]) -> PathBuf {
    let path = dir.join(format!("{name}.listed.zip"));
    fs::write(&path, hatch_listing(entries)).unwrap();
    path
}

fn left_in(dir: &Path) -> Vec<String> {
    let mut left: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    left
}

#[test]
fn hostile_archives_write_nothing_and_a_half_way_failure_leaves_only_the_archive() {
    for (name, entries) in [
        ("climb", &["notes.txt", "../escape"][..]),
        ("absolute", &["/escape"]),
        ("through-link", &["inside (symlink)", "inside/escape"]),
        ("case-clash", &["Report", "report"]),
        ("link-then-file", &["escape (symlink)", "escape"]),
        ("file-and-folder", &["item", "item/child"]),
        ("half", &["a.txt", "b/c.txt"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let archive = listed_archive(dir.path(), name, entries);
        let job = Job::new(archive.clone(), false);
        let tools = Tools::new(test_tools, copy, placement::exclusive);
        let end = tools.extract(&job, None, &Cancellation::default(), |_| None);
        if name == "half" {
            assert!(
                matches!(end.result, Err(Error::Tool(_))),
                "{:?}",
                end.result
            );
        } else {
            assert!(
                matches!(end.result, Err(Error::Unsafe(_))),
                "{name}: {:?}",
                end.result
            );
        }
        assert_eq!(
            left_in(dir.path()),
            [name_of(&archive)],
            "{name}: only the archive is left"
        );
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn compatible_repeats_and_folder_markers_extract() {
    let dir = tempfile::tempdir().unwrap();
    let archive = listed_archive(dir.path(), "fine", &["one/", "one/a.txt", "one/a.txt"]);
    let tools = Tools::new(test_tools, copy, placement::exclusive);
    let end = tools.extract(
        &Job::new(archive, false),
        None,
        &Cancellation::default(),
        |_| None,
    );
    let placed = end.result.unwrap().unwrap();
    assert_eq!(placed, dir.path().join("one"));
    assert_eq!(fs::read(placed.join("a.txt")).unwrap(), b"x");
}

#[test]
fn an_archive_replaced_after_its_listing_passed_is_not_extracted() {
    for (name, in_place) in [
        ("swapped.zip", false),
        ("swapped.zip", true),
        ("rewritten.zip", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, "checked").unwrap();
        let job = Job::new(path.clone(), in_place);
        let tools = Tools::new(test_tools, copy, placement::exclusive);
        let end = tools.extract(&job, None, &Cancellation::default(), |_| None);
        assert!(
            matches!(&end.result, Err(Error::Unsafe(reason)) if reason.contains("changed")),
            "{name} in place {in_place}: {:?}",
            end.result
        );
        let mut left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [name],
            "{name}: nothing is placed and staging is gone"
        );
    }
}

#[test]
fn a_lasting_default_app_failure_is_reported_once_and_retried() {
    let mut settings = Settings::default();
    assert!(settings.claim_done(true, false));
    let mut settings = Settings::decode(&settings.encode());
    assert!(!settings.claimed);
    assert!(!settings.claim_done(true, false));
    assert!(settings.claim_done(false, false));
    assert!(!settings.claim_done(false, true));
    assert!(settings.claim_done(true, false));
}

#[test]
fn an_archive_replaced_while_a_question_is_open_is_not_extracted() {
    // nospace.zip asks to extract in place; late.zip asks for a password only at extraction.
    for (name, in_place) in [("late.zip", true), ("nospace.zip", false)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, "checked").unwrap();
        let swap = || {
            fs::write(path.with_extension("new"), "replaced").unwrap();
            fs::rename(path.with_extension("new"), &path).unwrap();
        };
        let tools = Tools::new(test_tools, copy, placement::exclusive);
        let end = tools.extract(
            &Job::new(path.clone(), in_place),
            None,
            &Cancellation::default(),
            |question| match question {
                Question::InPlace(_) => {
                    swap();
                    Some(String::new())
                }
                Question::Password { .. } => {
                    swap();
                    Some("right password".into())
                }
                _ => Some(String::new()),
            },
        );
        assert!(
            matches!(&end.result, Err(Error::Unsafe(reason)) if reason.contains("changed")),
            "{name}: {:?}",
            end.result
        );
        assert_eq!(left_in(dir.path()), [name], "{name}: nothing is placed");
    }
}

#[test]
fn a_matching_protected_checkpoint_resumes_in_keep_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recover.7z");
    fs::write(&path, "data").unwrap();
    let job = Job::new(path.clone(), true);
    let mut old = Job::new(path.clone(), false);
    old.stopped = Some(Fingerprint::now(4));
    fs::create_dir(old.staging()).unwrap();
    fs::write(old.staging().join("checkpoint"), "previous work").unwrap();
    let tools = Tools::new(test_tools, copy, placement::exclusive);
    let end = tools.extract(&job, Some(&old), &Cancellation::default(), |question| {
        assert!(matches!(question, Question::Password { wrong: false }));
        Some("right password".into())
    });
    assert!(end.result.unwrap().is_some());
    assert!(!old.staging().exists());
    assert!(path.exists(), "a protected 7z resume keeps the archive");
}

#[test]
fn low_space_offers_in_place_once_and_leaves_declined_archive_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nospace.zip");
    fs::write(&path, "data").unwrap();
    let job = Job::new(path.clone(), false);
    let tools = Tools::new(test_tools, copy, placement::exclusive);
    let end = tools.extract(&job, None, &Cancellation::default(), |_| None);
    assert!(matches!(end.result, Err(Error::Tool(_))));
    assert!(!job.staging().exists());
    assert!(path.exists());
    let end = tools.extract(
        &job,
        None,
        &Cancellation::default(),
        |question| match question {
            Question::InPlace(plan) => {
                assert!(plan.contains("Needs 3 B more"));
                Some(String::new())
            }
            Question::InPlaceChanged(true) => Some(String::new()),
            _ => panic!("unexpected question"),
        },
    );
    assert!(end.result.unwrap().is_some());
    assert!(!path.exists());
}

#[test]
fn failed_workers_remove_partial_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("damaged.zip");
    fs::write(&archive, "data").unwrap();
    let job = Job::new(archive.clone(), false);
    let tools = Tools::new(test_tools, copy, placement::exclusive);
    let end = tools.extract(&job, None, &Cancellation::default(), |_| None);
    assert!(matches!(end.result, Err(Error::Tool(_))));
    assert!(!job.staging().exists());
    assert!(!dir.path().join("notes.txt").exists());

    let plan = CompressionPlan::new(Format::Zip, vec![archive]).unwrap();
    assert!(tools.compress(&plan, &Cancellation::default()).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_missing_in_place_archive_keeps_files_already_extracted() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("Trip.zip");
    let job = Job::new(archive, true);
    fs::create_dir(job.staging()).unwrap();
    fs::write(job.staging().join("saved"), "already extracted").unwrap();
    let tools = Tools::new(|_| None, copy, placement::exclusive);

    let end = tools.extract(&job, None, &Cancellation::default(), |_| None);

    assert!(end.result.is_err());
    assert_eq!(
        end.salvaged.as_deref(),
        Some(dir.path().join("saved").as_path())
    );
    assert_eq!(
        fs::read(dir.path().join("saved")).unwrap(),
        b"already extracted"
    );
    assert!(!job.staging().exists());
}

#[test]
fn multiple_outputs_stay_together_and_publish_exclusively() {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("staging");
    fs::DirBuilder::new().mode(0o700).create(&staging).unwrap();
    fs::write(staging.join("a"), "first").unwrap();
    fs::write(staging.join("b"), "second").unwrap();
    let existing = dir.path().join("Trip");
    fs::DirBuilder::new().mode(0o755).create(&existing).unwrap();
    let expected_mode = existing.metadata().unwrap().permissions().mode() & 0o777;
    let path = placement::place(&staging, dir.path(), "Trip", placement::exclusive)
        .unwrap()
        .unwrap();
    assert_eq!(path, dir.path().join("Trip 2"));
    assert_eq!(
        path.metadata().unwrap().permissions().mode() & 0o777,
        expected_mode,
    );
    assert_eq!(fs::read(path.join("a")).unwrap(), b"first");
    assert_eq!(fs::read(path.join("b")).unwrap(), b"second");
}

// Uses the same executables as the app. On Linux supply a ditto-compatible ZIP adapter and
// the other executables on PATH. CI can run deterministic worker tests without these tools.
#[test]
#[ignore = "requires ditto, HatchZip, 7-Zip, bsdtar and zstd"]
fn round_trip_real_tools_with_large_files_and_symbolic_links() {
    fn locate(tool: &str) -> Option<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join(tool))
            .find(|path| path.is_file())
    }
    const SIZE: u64 = 72 << 20;
    let tools = Tools::new(locate, copy, placement::exclusive);
    for format in [Format::Zip, Format::SevenZip, Format::TarZstd] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("payload");
        let link = dir.path().join("link");
        let mut payload = File::create(&file).unwrap();
        // A sparse input still sends every byte through the codec.
        payload.write_all(b"first bytes").unwrap();
        payload.set_len(SIZE).unwrap();
        symlink("payload", &link).unwrap();
        let plan = CompressionPlan::new(format, vec![file.clone(), link.clone()]).unwrap();
        let archive = tools.compress(&plan, &Cancellation::default()).unwrap();
        let end = tools.extract(
            &Job::new(archive, false),
            None,
            &Cancellation::default(),
            |_| None,
        );
        let extracted = end.result.unwrap().unwrap();
        let received = extracted.join("payload");
        assert_eq!(fs::metadata(&received).unwrap().len(), SIZE);
        let mut prefix = [0; 11];
        std::io::Read::read_exact(&mut File::open(received).unwrap(), &mut prefix).unwrap();
        assert_eq!(&prefix, b"first bytes");
        assert_eq!(
            fs::read_link(extracted.join("link")).unwrap(),
            Path::new("payload")
        );
    }
}

#[test]
fn a_bad_archive_setting_costs_only_its_own_setting() {
    let settings = Settings::decode(
        r#"{"enabled":true,"in_place":"yes","commands":{"Zip":{"visible":false,"alias":"z","hotkey":null}}}"#,
    );
    assert!(settings.enabled);
    assert!(!settings.in_place);
    assert_eq!(settings.binding(Command::Zip).alias, "z");
}
