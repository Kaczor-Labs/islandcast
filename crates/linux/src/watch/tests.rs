use super::Watch;
use crate::tests::readable_within;
use std::fs;
use std::path::PathBuf;

/// The next non-empty drain, waiting for the descriptor as the host's loop would.
fn next(watch: &mut Watch) -> Vec<PathBuf> {
    loop {
        assert!(readable_within(&*watch, 5_000), "no change reported");
        let changed = watch.drain().unwrap();
        if !changed.is_empty() {
            return changed;
        }
    }
}

#[test]
fn reports_each_changed_directory_once_per_drain_in_add_order() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut watch = Watch::new().unwrap();
    watch.add(b.path()).unwrap();
    watch.add(a.path()).unwrap();
    assert!(watch.drain().unwrap().is_empty());
    fs::write(a.path().join("one.sh"), "1").unwrap();
    fs::write(a.path().join("two.sh"), "2").unwrap();
    assert_eq!(next(&mut watch), vec![a.path().to_owned()]);
    assert!(watch.drain().unwrap().is_empty());
    fs::write(a.path().join("three.sh"), "3").unwrap();
    fs::write(b.path().join("x.desktop"), "x").unwrap();
    let mut changed = next(&mut watch);
    if changed.len() == 1 {
        changed.extend(next(&mut watch));
    }
    assert_eq!(changed, vec![b.path().to_owned(), a.path().to_owned()]);
}

#[test]
fn a_missing_directory_is_reported_when_it_appears_goes_and_returns() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("islandcast").join("commands");
    let mut watch = Watch::new().unwrap();
    watch.add(&target).unwrap();
    fs::create_dir_all(&target).unwrap();
    assert_eq!(next(&mut watch), vec![target.clone()]);
    fs::write(target.join("hello.sh"), "#!/bin/sh").unwrap();
    assert_eq!(next(&mut watch), vec![target.clone()]);
    fs::remove_dir_all(&target).unwrap();
    assert_eq!(next(&mut watch), vec![target.clone()]);
    fs::create_dir(&target).unwrap();
    assert_eq!(next(&mut watch), vec![target.clone()]);
    fs::write(target.join("again.sh"), "").unwrap();
    assert_eq!(next(&mut watch), vec![target]);
}

#[test]
fn a_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "").unwrap();
    assert!(Watch::new().unwrap().add(&file).is_err());
}

#[test]
fn a_folder_replaced_by_a_file_and_back_keeps_every_watch_alive() {
    let (root, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let target = root.path().join("commands");
    fs::create_dir(&target).unwrap();
    let mut watch = Watch::new().unwrap();
    watch.add(&target).unwrap();
    watch.add(other.path()).unwrap();
    fs::remove_dir(&target).unwrap();
    fs::write(&target, "not a folder").unwrap();
    assert_eq!(next(&mut watch), vec![target.clone()]);
    fs::write(other.path().join("app.desktop"), "x").unwrap();
    assert_eq!(next(&mut watch), vec![other.path().to_owned()]);
    fs::remove_file(&target).unwrap();
    fs::create_dir(&target).unwrap();
    assert_eq!(next(&mut watch), vec![target.clone()]);
    fs::write(target.join("hello.sh"), "").unwrap();
    assert_eq!(next(&mut watch), vec![target]);
}

#[test]
fn a_file_in_place_of_a_missing_parent_waits_for_a_folder() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("islandcast");
    let target = parent.join("commands");
    let mut watch = Watch::new().unwrap();
    watch.add(&target).unwrap();
    fs::write(&parent, "a file").unwrap();
    assert!(readable_within(&watch, 5_000));
    assert!(watch.drain().unwrap().is_empty());
    fs::remove_file(&parent).unwrap();
    fs::create_dir_all(&target).unwrap();
    assert_eq!(next(&mut watch), vec![target]);
}
