use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use tempfile::tempdir;

use super::{open, seal};

#[test]
fn opens_the_gpui_format_2_archive() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core/tests/fixtures/cutover");
    let payload = base.join("backup-format-2");
    let destination = tempdir().unwrap();
    let names = [
        "manifest.json",
        "clipboard.sqlite3",
        "downloads-extras.sqlite3",
        "settings.json",
    ];
    open(
        &base.join("backup-format-2.islandcast"),
        destination.path(),
        |path, directory| !directory && names.iter().any(|name| path == Path::new(name)),
    )
    .unwrap();
    for name in names {
        assert_eq!(
            fs::read(destination.path().join(name)).unwrap(),
            fs::read(payload.join(name)).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn round_trips_binary_unicode_and_empty_files() {
    let source = tempdir().unwrap();
    let output = tempdir().unwrap();
    let destination = tempdir().unwrap();
    let archive = output.path().join("example.islandcast");
    let bytes: Vec<u8> = (0..251).cycle().take(200_000).collect();
    fs::create_dir(source.path().join("Snippets")).unwrap();
    fs::write(source.path().join("manifest.json"), b"{}").unwrap();
    fs::write(source.path().join("blob"), &bytes).unwrap();
    fs::write(source.path().join("Snippets/Café.md"), []).unwrap();

    seal(source.path(), &archive).unwrap();
    open(&archive, destination.path(), |_, _| true).unwrap();
    assert_eq!(fs::read(destination.path().join("blob")).unwrap(), bytes);
    assert_eq!(
        fs::read(destination.path().join("Snippets/Café.md")).unwrap(),
        b""
    );
}

#[test]
fn rejects_garbage_links_and_unapproved_entries() {
    let source = tempdir().unwrap();
    let output = tempdir().unwrap();
    let destination = tempdir().unwrap();
    let archive = output.path().join("example.islandcast");
    fs::write(&archive, b"not an archive").unwrap();
    assert!(open(&archive, destination.path(), |_, _| true).is_err());

    let outside = output.path().join("outside");
    fs::write(&outside, b"unchanged").unwrap();
    symlink(&outside, source.path().join("link")).unwrap();
    seal(source.path(), &archive).unwrap();
    assert!(open(&archive, destination.path(), |_, _| true).is_err());
    assert!(!destination.path().join("link").exists());
    assert_eq!(fs::read(outside).unwrap(), b"unchanged");

    fs::remove_file(source.path().join("link")).unwrap();
    fs::write(source.path().join("unapproved"), b"unknown").unwrap();
    seal(source.path(), &archive).unwrap();
    assert!(
        open(&archive, destination.path(), |path, _| path
            == Path::new("manifest.json"))
        .is_err()
    );
    assert!(!destination.path().join("unapproved").exists());
}
