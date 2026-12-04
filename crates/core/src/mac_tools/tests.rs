use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;

use super::*;

#[derive(Default)]
struct Fake {
    prefs: RefCell<BTreeMap<(String, String), Value>>,
    library_hidden: Cell<bool>,
    /// Writes to this key report success and are dropped, as cfprefsd does with a refusal.
    refused: Option<&'static str>,
    forced: Option<&'static str>,
    kills: Cell<usize>,
    writes: Cell<usize>,
}

impl Fake {
    fn new() -> Self {
        let fake = Self::default();
        fake.library_hidden.set(true);
        fake
    }

    fn get(&self, domain: &str, key: &str) -> Option<Value> {
        self.prefs
            .borrow()
            .get(&(domain.to_owned(), key.to_owned()))
            .cloned()
    }

    fn put(&self, domain: &str, key: &str, value: Value) {
        self.prefs
            .borrow_mut()
            .insert((domain.to_owned(), key.to_owned()), value);
    }
}

impl PreferenceBackend for &Fake {
    fn read(&self, domain: &str, key: &str) -> Result<Option<Value>, BackendError> {
        Ok(self.get(domain, key))
    }

    fn write(&self, domain: &str, key: &str, value: &Value) -> Result<(), BackendError> {
        self.writes.set(self.writes.get() + 1);
        if self.refused != Some(key) {
            self.put(domain, key, value.clone());
        }
        Ok(())
    }

    fn delete(&self, domain: &str, key: &str) -> Result<(), BackendError> {
        self.writes.set(self.writes.get() + 1);
        self.prefs
            .borrow_mut()
            .remove(&(domain.to_owned(), key.to_owned()));
        Ok(())
    }

    fn export_verify(&self, domain: &str, key: &str) -> Result<Option<Value>, BackendError> {
        Ok(self.get(domain, key))
    }

    fn is_forced(&self, _: &str, key: &str) -> bool {
        self.forced == Some(key)
    }

    fn killall_finder(&self) -> Result<(), BackendError> {
        self.kills.set(self.kills.get() + 1);
        Ok(())
    }

    fn library_hidden(&self) -> Result<bool, BackendError> {
        Ok(self.library_hidden.get())
    }

    fn chflags_library(&self, hidden: bool) -> Result<(), BackendError> {
        self.writes.set(self.writes.get() + 1);
        self.library_hidden.set(hidden);
        Ok(())
    }
}

fn entries(tweaks: &FinderTweaks<&Fake>) -> Vec<JournalEntry> {
    tweaks.journal().expect("the journal reads").entries
}

#[test]
fn journal_names_the_global_domain_one_way_and_keeps_the_first_original() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(
        folder.path().join(JOURNAL_FILE),
        r#"{"version":1,"entries":[
            {"location":{"kind":"default","domain":".GlobalPreferences","key":"AppleShowAllExtensions"},
             "original":null,"written":{"type":"bool","value":true}},
            {"location":{"kind":"default","domain":"NSGlobalDomain","key":"AppleShowAllExtensions"},
             "original":{"type":"bool","value":true},"written":{"type":"bool","value":false}}]}"#,
    )
    .unwrap();
    let fake = Fake::new();
    let tweaks = FinderTweaks::new(&fake, folder.path());
    assert_eq!(
        entries(&tweaks),
        [JournalEntry {
            location: Tweak::Extensions.location(),
            original: None,
            written: Value::Bool(true),
        }]
    );
    assert_eq!(canonical_domain("-g"), GLOBAL);
    assert_eq!(canonical_domain(FINDER), FINDER);
}

#[test]
fn a_switch_remembers_the_absent_original_and_settles_when_put_back() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let tweaks = FinderTweaks::new(&fake, folder.path());
    tweaks.set(Tweak::PathBar, true).unwrap();
    assert_eq!(fake.get(FINDER, "ShowPathbar"), Some(Value::Bool(true)));
    assert_eq!(entries(&tweaks)[0].original, None);
    assert_eq!(fake.kills.get(), 1);

    tweaks.set(Tweak::PathBar, false).unwrap();
    assert_eq!(fake.get(FINDER, "ShowPathbar"), None);
    assert!(entries(&tweaks).is_empty());
    assert_eq!(fake.kills.get(), 2);

    // Already in the asked state: nothing is written or journaled.
    tweaks.set(Tweak::PathBar, false).unwrap();
    assert_eq!(fake.writes.get(), 2);
}

#[test]
fn the_first_original_survives_later_toggles_and_is_written_back_exactly() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    fake.put(FINDER, "AppleShowAllFiles", Value::String("NO".into()));
    let tweaks = FinderTweaks::new(&fake, folder.path());
    tweaks.set(Tweak::HiddenFiles, true).unwrap();
    fake.put(FINDER, "AppleShowAllFiles", Value::Integer(1));
    tweaks.set(Tweak::HiddenFiles, true).unwrap();
    assert_eq!(
        entries(&tweaks)[0].original,
        Some(Value::String("NO".into()))
    );
    tweaks.set(Tweak::HiddenFiles, false).unwrap();
    assert_eq!(
        fake.get(FINDER, "AppleShowAllFiles"),
        Some(Value::String("NO".into()))
    );
    assert!(entries(&tweaks).is_empty());
}

#[test]
fn trash_and_icloud_switches_write_false_to_turn_on() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let tweaks = FinderTweaks::new(&fake, folder.path());
    let off = tweaks.snapshot();
    assert!(off.tweaks.iter().all(|state| state.on == Some(false)));

    tweaks.set(Tweak::SkipTrashWarning, true).unwrap();
    tweaks.set(Tweak::SaveToDisk, true).unwrap();
    assert_eq!(
        fake.get(FINDER, "WarnOnEmptyTrash"),
        Some(Value::Bool(false))
    );
    assert_eq!(
        fake.get(GLOBAL, "NSDocumentSaveNewDocumentsToCloud"),
        Some(Value::Bool(false))
    );
    // Only the Finder key relaunches Finder.
    assert_eq!(fake.kills.get(), 1);
    assert!(Tweak::SkipTrashWarning.is_on(Some(&Value::Bool(false))));
    assert!(!Tweak::SkipTrashWarning.is_on(None));
    assert!(!Tweak::SaveToDisk.is_on(Some(&Value::Integer(1))));
    let on = tweaks.snapshot();
    let state = |tweak| on.tweaks.iter().find(|state| state.tweak == tweak).unwrap();
    assert_eq!(state(Tweak::SaveToDisk).on, Some(true));
    assert!(state(Tweak::SaveToDisk).changed);
}

#[test]
fn a_refused_write_is_rolled_back_and_leaves_no_journal_entry() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake {
        refused: Some("ShowPathbar"),
        ..Fake::new()
    };
    fake.put(FINDER, "ShowPathbar", Value::Integer(0));
    let tweaks = FinderTweaks::new(&fake, folder.path());
    assert_eq!(tweaks.set(Tweak::PathBar, true), Err(Error::Refused));
    assert_eq!(fake.get(FINDER, "ShowPathbar"), Some(Value::Integer(0)));
    assert!(entries(&tweaks).is_empty());
    assert_eq!(fake.kills.get(), 0);
}

#[test]
fn a_damaged_journal_blocks_every_write_and_is_not_overwritten() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(JOURNAL_FILE);
    fs::write(&path, "{not json").unwrap();
    let fake = Fake::new();
    let tweaks = FinderTweaks::new(&fake, folder.path());
    assert_eq!(tweaks.set(Tweak::PathBar, true), Err(Error::CorruptJournal));
    assert_eq!(tweaks.undo_all(), Err(Error::CorruptJournal));
    assert!(tweaks.snapshot().corrupt_journal);
    assert_eq!(fake.writes.get(), 0);
    assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");
}

#[test]
fn a_running_change_or_a_managed_value_refuses_the_write() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake {
        forced: Some("AppleShowAllExtensions"),
        ..Fake::new()
    };
    let tweaks = FinderTweaks::new(&fake, folder.path());
    assert_eq!(
        tweaks.set(Tweak::Extensions, true),
        Err(Error::Managed(Tweak::Extensions.title()))
    );
    let guard = tweaks.lock().unwrap();
    assert_eq!(tweaks.set(Tweak::PathBar, true), Err(Error::Busy));
    assert_eq!(tweaks.undo_all(), Err(Error::Busy));
    drop(guard);
    assert_eq!(fake.writes.get(), 0);
    assert!(tweaks.snapshot().tweaks[1].managed);
}

#[test]
fn undo_all_restores_ours_skips_outside_changes_and_forgets_restored_ones() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    fake.put(FINDER, "WarnOnEmptyTrash", Value::Bool(true));
    let tweaks = FinderTweaks::new(&fake, folder.path());
    for tweak in [
        Tweak::PathBar,
        Tweak::HiddenFiles,
        Tweak::SkipTrashWarning,
        Tweak::ShowLibrary,
    ] {
        tweaks.set(tweak, true).unwrap();
    }
    assert!(!fake.library_hidden.get());
    // Changed by the user after Islandcast's write.
    fake.put(FINDER, "AppleShowAllFiles", Value::String("maybe".into()));
    // Put back by hand.
    fake.put(FINDER, "WarnOnEmptyTrash", Value::Bool(true));
    let kills = fake.kills.get();

    let report = tweaks.undo_all().unwrap();
    assert_eq!(
        report,
        UndoReport {
            restored: 2,
            skipped: 1,
            failed: 0
        }
    );
    assert_eq!(fake.get(FINDER, "ShowPathbar"), None);
    assert!(fake.library_hidden.get());
    assert_eq!(
        fake.get(FINDER, "AppleShowAllFiles"),
        Some(Value::String("maybe".into()))
    );
    assert!(entries(&tweaks).is_empty());
    // One relaunch for the whole batch.
    assert_eq!(fake.kills.get(), kills + 1);
}

#[test]
fn export_reads_top_level_values_and_skips_nested_ones() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Nested</key>
	<dict>
		<key>ShowPathbar</key>
		<false/>
	</dict>
	<key>ShowPathbar</key>
	<true/>
	<key>Count</key>
	<integer>-3</integer>
	<key>Name</key>
	<string>A &amp; B</string>
	<key>Empty</key>
	<string/>
	<key>List</key>
	<array><string>x</string></array>
</dict>
</plist>"#;
    assert_eq!(
        export_value(xml, "ShowPathbar"),
        Ok(Some(Value::Bool(true)))
    );
    assert_eq!(export_value(xml, "Count"), Ok(Some(Value::Integer(-3))));
    assert_eq!(
        export_value(xml, "Name"),
        Ok(Some(Value::String("A & B".into())))
    );
    assert_eq!(
        export_value(xml, "Empty"),
        Ok(Some(Value::String(String::new())))
    );
    assert_eq!(export_value(xml, "List"), Err(BackendError::Unsupported));
    assert_eq!(export_value(xml, "Missing"), Ok(None));
    assert_eq!(
        export_value("<plist version=\"1.0\">\n<dict/>\n</plist>", "Missing"),
        Ok(None)
    );
    assert!(export_value("garbage", "Missing").is_err());
}

const TEMPLATE: &str = "# sudo_local: local config file which survives system update and is included for sudo\n# uncomment following line to enable Touch ID for sudo\n#auth       sufficient     pam_tid.so\n";

#[test]
fn sudo_local_counts_only_an_active_sufficient_pam_tid_line() {
    assert_eq!(status(None), TouchIdStatus::NotEnabled);
    assert_eq!(status(Some(TEMPLATE)), TouchIdStatus::NotEnabled);
    assert_eq!(
        status(Some("auth required pam_tid.so\n")),
        TouchIdStatus::NotEnabled
    );
    assert_eq!(
        status(Some(
            "auth optional pam_reattach.so\n  auth\tsufficient   pam_tid.so  \n"
        )),
        TouchIdStatus::Enabled
    );
    assert_eq!(
        status(Some("auth sufficient /usr/lib/pam/pam_tid.so.2")),
        TouchIdStatus::Enabled
    );
}

#[test]
fn sudo_local_rendering_keeps_unrelated_lines_and_round_trips() {
    let enabled = rendered(Some(TEMPLATE), true);
    assert_eq!(
        enabled,
        TEMPLATE.replace("#auth       sufficient", "auth       sufficient")
    );
    assert_eq!(rendered(Some(&enabled), false), TEMPLATE);
    assert_eq!(rendered(Some(&enabled), true), enabled);

    let other = "auth optional pam_reattach.so";
    let appended = rendered(Some(other), true);
    assert_eq!(
        appended,
        "auth optional pam_reattach.so\nauth       sufficient     pam_tid.so\n"
    );
    assert_eq!(status(Some(&appended)), TouchIdStatus::Enabled);
    let fresh = rendered(None, true);
    assert_eq!(status(Some(&fresh)), TouchIdStatus::Enabled);
    assert!(
        fresh
            .lines()
            .all(|line| line.starts_with('#') || line.contains("pam_tid.so"))
    );
    assert_eq!(rendered(None, false), "");
}

#[test]
fn the_admin_command_quotes_the_content_and_only_replaces_sudo_local() {
    let command = install_command("auth sufficient pam_tid.so\n# it's $(rm -rf /)\n");
    assert!(command.contains(
        r"'auth sufficient pam_tid.so
# it'\''s $(rm -rf /)
'"
    ));
    assert!(command.ends_with(" /etc/pam.d/sudo_local"));
    assert!(command.contains("/bin/chmod 644 "));
    assert!(!command.contains("/etc/pam.d/sudo "));
}

struct FakeSudo {
    content: RefCell<Option<String>>,
    cancel: bool,
    applied: Cell<usize>,
}

impl SudoTouchIdBackend for FakeSudo {
    fn read_status(&self) -> Result<Option<String>, BackendError> {
        Ok(self.content.borrow().clone())
    }

    fn apply_with_admin(&self, content: &str) -> Result<(), BackendError> {
        if self.cancel {
            return Err(BackendError::Cancelled);
        }
        self.applied.set(self.applied.get() + 1);
        *self.content.borrow_mut() = Some(content.to_owned());
        Ok(())
    }
}

#[test]
fn touch_id_asks_for_rights_only_to_change_the_file() {
    let sudo = FakeSudo {
        content: RefCell::new(Some(TEMPLATE.to_owned())),
        cancel: false,
        applied: Cell::new(0),
    };
    assert_eq!(touch_id_status(&sudo), Ok(TouchIdStatus::NotEnabled));
    assert_eq!(set_touch_id(&sudo, false), Ok(TouchIdStatus::NotEnabled));
    assert_eq!(sudo.applied.get(), 0);
    assert_eq!(set_touch_id(&sudo, true), Ok(TouchIdStatus::Enabled));
    assert_eq!(sudo.applied.get(), 1);
    assert_eq!(touch_id_status(&sudo), Ok(TouchIdStatus::Enabled));

    let cancelled = FakeSudo {
        content: RefCell::new(None),
        cancel: true,
        applied: Cell::new(0),
    };
    assert_eq!(set_touch_id(&cancelled, true), Err(Error::Cancelled));
}

#[test]
fn a_commented_touch_id_line_with_trailing_text_is_not_uncommented() {
    let noted = "# auth sufficient pam_tid.so # enable touch id\n";
    assert_eq!(
        rendered(Some(noted), true),
        format!("{noted}auth       sufficient     pam_tid.so\n")
    );
}
