// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// the application bindings of Tinycast/Features/HotKeys/Service/HotKeyManager.swift and
// Tinycast/Features/HotKeys/Model/HotKeyAction.swift, `hotKeyAction` of
// Tinycast/Features/Launcher/Service/AppIndex.swift and `allowsHotKey` of
// Tinycast/Features/Launcher/Service/VisibilityStore.swift. AGPL-3.0-or-later.
//
// Changed in the port: a binding is a chord, so the source's modifier-only bindings are left
// out. The bindings are one map in the settings file, in place of a defaults key per
// application and an index of the bound ones.

//! The hot key each application was given. Pressing it brings the application forward.

use std::collections::BTreeMap;

use super::index::{Entry, Kind};
use super::visibility::Visibility;
use crate::chord::Chord;

/// The recorded hot keys, by bundle identifier: what survives a reinstall of the application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppHotkeys {
    chords: BTreeMap<String, Chord>,
    revision: u64,
}

impl AppHotkeys {
    /// A stored chord the recorder would refuse is dropped.
    pub fn new(chords: BTreeMap<String, Chord>) -> Self {
        Self {
            chords: chords
                .into_iter()
                .filter(|(_, chord)| chord.is_valid())
                .collect(),
            revision: 0,
        }
    }

    pub fn all(&self) -> &BTreeMap<String, Chord> {
        &self.chords
    }

    /// Changes with every edit, so what is registered with macOS can follow.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The bundle identifier an entry's hot key is stored under. Only an application has one.
    pub fn key(entry: &Entry) -> Option<&str> {
        match entry.kind {
            Kind::Application => entry.bundle_id.as_deref(),
            Kind::SystemAction
            | Kind::Command
            | Kind::WindowCommand
            | Kind::Quicklink
            | Kind::Snippet => None,
        }
    }

    pub fn chord(&self, bundle_id: &str) -> Option<Chord> {
        self.chords.get(bundle_id).copied()
    }

    /// The hot key of the application an entry stands for.
    pub fn chord_of(&self, entry: &Entry) -> Option<Chord> {
        self.chord(Self::key(entry)?)
    }

    /// Gives the application a hot key, or takes it away.
    pub fn set(&mut self, bundle_id: &str, chord: Option<Chord>) {
        let before = match chord {
            Some(chord) => self.chords.insert(bundle_id.to_owned(), chord),
            None => self.chords.remove(bundle_id),
        };
        if before != chord {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// The application that already holds `chord`, other than the one being recorded.
    pub fn owner(&self, chord: Chord, recording: Option<&str>) -> Option<&str> {
        self.chords
            .iter()
            .find(|(bundle_id, held)| **held == chord && Some(bundle_id.as_str()) != recording)
            .map(|(bundle_id, _)| bundle_id.as_str())
    }

    /// A deleted application takes its Settings row with it, so nothing else could clear its
    /// hot key.
    pub fn remove_uninstalled(&mut self, is_uninstalled: impl Fn(&str) -> bool) {
        let before = self.chords.len();
        self.chords
            .retain(|bundle_id, _| !is_uninstalled(bundle_id));
        if self.chords.len() != before {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Include Shift redefines the Hyper chord, and a stored combo has the old one baked in.
    /// A retargeted chord something else holds is skipped rather than taken over.
    pub fn retarget(
        &mut self,
        retarget: impl Fn(Chord) -> Chord,
        is_held_elsewhere: impl Fn(Chord) -> bool,
    ) {
        let bound: Vec<String> = self.chords.keys().cloned().collect();
        for bundle_id in bound {
            let Some(chord) = self.chord(&bundle_id) else {
                continue;
            };
            let retargeted = retarget(chord);
            if retargeted != chord
                && self.owner(retargeted, Some(&bundle_id)).is_none()
                && !is_held_elsewhere(retargeted)
            {
                self.set(&bundle_id, Some(retargeted));
            }
        }
    }

    /// What macOS is asked to listen for. Switching Applications off takes every hot key with
    /// it; hiding one application from the launcher leaves its hot key alone.
    pub fn registrations<'hotkeys>(
        &'hotkeys self,
        visibility: &Visibility,
    ) -> impl Iterator<Item = (&'hotkeys str, Chord)> + use<'hotkeys> {
        let enabled = visibility.is_kind_enabled(Kind::Application);
        self.chords
            .iter()
            .filter(move |_| enabled)
            .map(|(bundle_id, chord)| (bundle_id.as_str(), *chord))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chord::Modifiers;

    const COMMAND: Modifiers = Modifiers {
        command: true,
        option: false,
        control: false,
        shift: false,
        function: false,
    };

    fn chord(key_code: u16) -> Chord {
        Chord {
            key_code,
            modifiers: COMMAND,
        }
    }

    fn registered(hotkeys: &AppHotkeys, visibility: &Visibility) -> Vec<(String, Chord)> {
        hotkeys
            .registrations(visibility)
            .map(|(bundle_id, chord)| (bundle_id.to_owned(), chord))
            .collect()
    }

    #[test]
    fn a_hot_key_is_kept_by_bundle_identifier_and_only_for_an_application() {
        let mut hotkeys = AppHotkeys::default();
        hotkeys.set("com.example.notes", Some(chord(45)));
        let mut notes = Entry::new("/Applications/Notes.app", "Notes", Kind::Application);
        assert_eq!(hotkeys.chord_of(&notes), None, "no bundle identifier yet");
        notes.bundle_id = Some("com.example.notes".into());
        assert_eq!(hotkeys.chord_of(&notes), Some(chord(45)));
        let mut action = Entry::new("system-action:sleep", "Sleep", Kind::SystemAction);
        action.bundle_id = Some("com.example.notes".into());
        assert_eq!(hotkeys.chord_of(&action), None);
    }

    #[test]
    fn setting_and_clearing_move_the_revision_only_when_something_changed() {
        let mut hotkeys = AppHotkeys::default();
        hotkeys.set("com.example.notes", None);
        assert_eq!(hotkeys.revision(), 0);
        hotkeys.set("com.example.notes", Some(chord(45)));
        hotkeys.set("com.example.notes", Some(chord(45)));
        assert_eq!(hotkeys.revision(), 1);
        hotkeys.set("com.example.notes", None);
        assert_eq!(hotkeys.revision(), 2);
        assert!(hotkeys.all().is_empty());
    }

    #[test]
    fn a_chord_another_application_holds_names_its_owner() {
        let mut hotkeys = AppHotkeys::default();
        hotkeys.set("com.example.notes", Some(chord(45)));
        assert_eq!(
            hotkeys.owner(chord(45), Some("com.example.mail")),
            Some("com.example.notes")
        );
        assert_eq!(hotkeys.owner(chord(45), Some("com.example.notes")), None);
        assert_eq!(hotkeys.owner(chord(45), None), Some("com.example.notes"));
        assert_eq!(hotkeys.owner(chord(46), Some("com.example.mail")), None);
    }

    #[test]
    fn switching_applications_off_unregisters_and_switching_them_on_registers_again() {
        let mut hotkeys = AppHotkeys::default();
        hotkeys.set("com.example.notes", Some(chord(45)));
        let mut visibility = Visibility::default();
        let all = vec![("com.example.notes".to_owned(), chord(45))];
        assert_eq!(registered(&hotkeys, &visibility), all);
        visibility.set_kind_enabled(false, Kind::Application);
        assert!(registered(&hotkeys, &visibility).is_empty());
        hotkeys.set("com.example.mail", Some(chord(46)));
        assert!(
            registered(&hotkeys, &visibility).is_empty(),
            "binding a refused application leaves it unregistered"
        );
        visibility.set_kind_enabled(true, Kind::Application);
        assert_eq!(registered(&hotkeys, &visibility).len(), 2);
        visibility.set_item_visible(false, "com.example.notes");
        assert_eq!(
            registered(&hotkeys, &visibility).len(),
            2,
            "an application hidden from the launcher keeps its hot key"
        );
    }

    #[test]
    fn an_uninstalled_application_loses_its_hot_key() {
        let mut hotkeys = AppHotkeys::default();
        hotkeys.set("com.example.notes", Some(chord(45)));
        hotkeys.set("com.example.mail", Some(chord(46)));
        let revision = hotkeys.revision();
        hotkeys.remove_uninstalled(|_| false);
        assert_eq!(hotkeys.revision(), revision);
        hotkeys.remove_uninstalled(|bundle_id| bundle_id == "com.example.mail");
        assert_eq!(hotkeys.chord("com.example.mail"), None);
        assert_eq!(hotkeys.chord("com.example.notes"), Some(chord(45)));
        assert_ne!(hotkeys.revision(), revision);
    }

    #[test]
    fn retargeting_skips_a_chord_that_is_already_held() {
        let hyper = |shift| Chord {
            key_code: 45,
            modifiers: Modifiers {
                command: true,
                option: true,
                control: true,
                shift,
                function: false,
            },
        };
        let with_shift = |chord: Chord| Chord {
            modifiers: Modifiers {
                shift: true,
                ..chord.modifiers
            },
            ..chord
        };
        let mut hotkeys = AppHotkeys::default();
        hotkeys.set("com.example.notes", Some(hyper(false)));
        hotkeys.retarget(with_shift, |_| true);
        assert_eq!(hotkeys.chord("com.example.notes"), Some(hyper(false)));
        hotkeys.set("com.example.mail", Some(hyper(true)));
        hotkeys.retarget(with_shift, |_| false);
        assert_eq!(
            hotkeys.chord("com.example.notes"),
            Some(hyper(false)),
            "another application holds the retargeted chord"
        );
        hotkeys.set("com.example.mail", None);
        hotkeys.retarget(with_shift, |_| false);
        assert_eq!(hotkeys.chord("com.example.notes"), Some(hyper(true)));
    }

    #[test]
    fn a_stored_chord_the_recorder_would_refuse_is_dropped() {
        let bare = Chord {
            key_code: 0,
            modifiers: Modifiers::default(),
        };
        let stored = BTreeMap::from([
            ("com.example.notes".to_owned(), chord(45)),
            ("com.example.mail".to_owned(), bare),
        ]);
        let hotkeys = AppHotkeys::new(stored);
        assert_eq!(hotkeys.chord("com.example.notes"), Some(chord(45)));
        assert_eq!(hotkeys.chord("com.example.mail"), None);
    }
}
