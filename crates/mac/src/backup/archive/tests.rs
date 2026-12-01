use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use tempfile::tempdir;

use super::{open, seal};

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
