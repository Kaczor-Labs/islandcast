// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/SystemActions/Model/SystemAction.swift and the confirmation rules of
// Tinycast/Features/SystemActions/UI/SystemActionCoordinator.swift, with the tests from
// Tests/SystemActionTests.swift. AGPL-3.0-or-later.

//! The system actions the launcher lists, and what each asks before it runs.

use crate::IconTint;

pub mod arguments;

/// One action on the Mac itself. [`ALL`] is the catalog's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemAction {
    LockScreen,
    Restart,
    ShutDown,
    ToggleMute,
    Volume0,
    Volume25,
    Volume50,
    Volume75,
    Volume100,
    OpenTrash,
    EmptyTrash,
    EjectAllDisks,
    QuitAllApps,
    DismissNotifications,
    SleepDisplays,
    PlayPause,
    NextTrack,
    PreviousTrack,
    VolumeUp,
    VolumeDown,
    SetVolume,
    Sleep,
    LogOut,
    ShowScreenSaver,
    ToggleMicrophoneMute,
    ShowDesktop,
    ToggleAppearance,
    ToggleStageManager,
    ToggleHiddenFiles,
    HideOtherApps,
    UnhideAllApps,
    ToggleBluetooth,
}

pub const ALL: [SystemAction; 32] = [
    SystemAction::LockScreen,
    SystemAction::Restart,
    SystemAction::ShutDown,
    SystemAction::ToggleMute,
    SystemAction::Volume0,
    SystemAction::Volume25,
    SystemAction::Volume50,
    SystemAction::Volume75,
    SystemAction::Volume100,
    SystemAction::OpenTrash,
    SystemAction::EmptyTrash,
    SystemAction::EjectAllDisks,
    SystemAction::QuitAllApps,
    SystemAction::DismissNotifications,
    SystemAction::SleepDisplays,
    SystemAction::PlayPause,
    SystemAction::NextTrack,
    SystemAction::PreviousTrack,
    SystemAction::VolumeUp,
    SystemAction::VolumeDown,
    SystemAction::SetVolume,
    SystemAction::Sleep,
    SystemAction::LogOut,
    SystemAction::ShowScreenSaver,
    SystemAction::ToggleMicrophoneMute,
    SystemAction::ShowDesktop,
    SystemAction::ToggleAppearance,
    SystemAction::ToggleStageManager,
    SystemAction::ToggleHiddenFiles,
    SystemAction::HideOtherApps,
    SystemAction::UnhideAllApps,
    SystemAction::ToggleBluetooth,
];

/// Whether an action confirms first, and the copy; every such action is destructive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Confirmation {
    None,
    Required {
        title: &'static str,
        message: &'static str,
    },
    /// Asks only while Finder's own "Show warning before emptying the Trash" is on.
    FollowsFinder {
        title: &'static str,
        message: &'static str,
    },
    /// Quit All alone counts its targets before asking, so its copy is built at call time.
    Computed,
}

/// The question put to the user before an action runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub title: String,
    pub message: String,
    pub symbol: &'static str,
    pub confirm_title: String,
}

/// What an action reports on success; only the ones whose effect is invisible do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feedback {
    pub title: String,
    /// Set when there was nothing to do, so it reads as information, not a change.
    pub is_no_op: bool,
}

const SESSION_ENDING_MESSAGE: &str = "Applications with unsaved changes may ask you to save.";

impl SystemAction {
    /// The identity stored with the entry.
    pub fn id(self) -> &'static str {
        match self {
            Self::LockScreen => "lock-screen",
            Self::Restart => "restart",
            Self::ShutDown => "shut-down",
            Self::ToggleMute => "toggle-mute",
            Self::Volume0 => "volume-0",
            Self::Volume25 => "volume-25",
            Self::Volume50 => "volume-50",
            Self::Volume75 => "volume-75",
            Self::Volume100 => "volume-100",
            Self::OpenTrash => "open-trash",
            Self::EmptyTrash => "empty-trash",
            Self::EjectAllDisks => "eject-all-disks",
            Self::QuitAllApps => "quit-all-apps",
            Self::DismissNotifications => "dismiss-notifications",
            Self::SleepDisplays => "sleep-displays",
            Self::PlayPause => "play-pause",
            Self::NextTrack => "next-track",
            Self::PreviousTrack => "previous-track",
            Self::VolumeUp => "volume-up",
            Self::VolumeDown => "volume-down",
            Self::SetVolume => "set-volume",
            Self::Sleep => "sleep",
            Self::LogOut => "log-out",
            Self::ShowScreenSaver => "show-screen-saver",
            Self::ToggleMicrophoneMute => "toggle-microphone-mute",
            Self::ShowDesktop => "show-desktop",
            Self::ToggleAppearance => "toggle-system-appearance",
            Self::ToggleStageManager => "toggle-stage-manager",
            Self::ToggleHiddenFiles => "toggle-hidden-files",
            Self::HideOtherApps => "hide-all-apps-except-frontmost",
            Self::UnhideAllApps => "unhide-all-hidden-apps",
            Self::ToggleBluetooth => "toggle-bluetooth",
        }
    }

    /// Stable identity for the entry, and with it every persisted key it owns.
    pub fn entry_id(self) -> String {
        format!("system-action:{}", self.id())
    }

    pub fn for_entry_id(entry_id: &str) -> Option<Self> {
        ALL.into_iter().find(|action| action.entry_id() == entry_id)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::LockScreen => "Lock Screen",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut Down",
            Self::ToggleMute => "Toggle Mute",
            Self::Volume0 => "Set Volume to 0%",
            Self::Volume25 => "Set Volume to 25%",
            Self::Volume50 => "Set Volume to 50%",
            Self::Volume75 => "Set Volume to 75%",
            Self::Volume100 => "Set Volume to 100%",
            Self::OpenTrash => "Open Trash",
            Self::EmptyTrash => "Empty Trash",
            Self::EjectAllDisks => "Eject All Disks",
            Self::QuitAllApps => "Quit All Applications",
            Self::DismissNotifications => "Dismiss Notifications",
            Self::SleepDisplays => "Sleep Displays",
            Self::PlayPause => "Play / Pause",
            Self::NextTrack => "Next Track",
            Self::PreviousTrack => "Previous Track",
            Self::VolumeUp => "Turn Volume Up",
            Self::VolumeDown => "Turn Volume Down",
            Self::SetVolume => "Set Volume…",
            Self::Sleep => "Sleep",
            Self::LogOut => "Log Out",
            Self::ShowScreenSaver => "Show Screen Saver",
            Self::ToggleMicrophoneMute => "Toggle Microphone Mute",
            Self::ShowDesktop => "Show Desktop",
            Self::ToggleAppearance => "Toggle System Appearance",
            Self::ToggleStageManager => "Toggle Stage Manager",
            Self::ToggleHiddenFiles => "Toggle Hidden Files",
            Self::HideOtherApps => "Hide All Apps Except Frontmost",
            Self::UnhideAllApps => "Unhide All Hidden Apps",
            Self::ToggleBluetooth => "Toggle Bluetooth",
        }
    }

    pub fn sf_symbol(self) -> &'static str {
        match self {
            Self::LockScreen => "lock.fill",
            Self::Restart => "arrow.clockwise",
            Self::ShutDown => "power",
            Self::ToggleMute => "speaker.slash.fill",
            Self::Volume0 => "speaker.fill",
            Self::Volume25 => "speaker.wave.1.fill",
            Self::Volume50 => "speaker.wave.2.fill",
            Self::Volume75 | Self::Volume100 => "speaker.wave.3.fill",
            Self::OpenTrash => "trash.fill",
            Self::EmptyTrash => "trash.slash.fill",
            Self::EjectAllDisks => "eject.fill",
            Self::QuitAllApps => "xmark.circle.fill",
            Self::DismissNotifications => "bell.slash.fill",
            Self::SleepDisplays => "display",
            Self::PlayPause => "playpause.fill",
            Self::NextTrack => "forward.end.fill",
            Self::PreviousTrack => "backward.end.fill",
            Self::VolumeUp => "speaker.plus.fill",
            Self::VolumeDown => "speaker.minus.fill",
            Self::SetVolume => "speaker.wave.2.fill",
            Self::Sleep => "moon.zzz.fill",
            Self::LogOut => "rectangle.portrait.and.arrow.right.fill",
            Self::ShowScreenSaver => "rectangle.inset.filled",
            Self::ToggleMicrophoneMute => "mic.slash.fill",
            Self::ShowDesktop => "macwindow.on.rectangle",
            Self::ToggleAppearance => "circle.lefthalf.filled",
            Self::ToggleStageManager => "squares.leading.rectangle.fill",
            Self::ToggleHiddenFiles => "eye.slash.fill",
            Self::HideOtherApps => "eye.slash.circle.fill",
            Self::UnhideAllApps => "eye.circle.fill",
            Self::ToggleBluetooth => "bluetooth",
        }
    }

    pub fn tint(self) -> IconTint {
        match self {
            Self::LockScreen | Self::ToggleAppearance => IconTint::Graphite,
            Self::Restart => IconTint::Orange,
            Self::LogOut | Self::OpenTrash | Self::EjectAllDisks => IconTint::Gray,
            Self::ShutDown
            | Self::ToggleMute
            | Self::ToggleMicrophoneMute
            | Self::Volume0
            | Self::Volume25
            | Self::Volume50
            | Self::Volume75
            | Self::Volume100
            | Self::VolumeUp
            | Self::VolumeDown
            | Self::SetVolume
            | Self::EmptyTrash
            | Self::QuitAllApps
            | Self::DismissNotifications => IconTint::Red,
            Self::Sleep | Self::SleepDisplays => IconTint::Indigo,
            Self::PlayPause | Self::NextTrack | Self::PreviousTrack => IconTint::Pink,
            Self::ShowScreenSaver => IconTint::Cyan,
            Self::ShowDesktop
            | Self::ToggleStageManager
            | Self::ToggleHiddenFiles
            | Self::HideOtherApps
            | Self::UnhideAllApps
            | Self::ToggleBluetooth => IconTint::Blue,
        }
    }

    pub fn confirmation(self) -> Confirmation {
        match self {
            Self::Restart => Confirmation::Required {
                title: "Restart your Mac?",
                message: SESSION_ENDING_MESSAGE,
            },
            Self::ShutDown => Confirmation::Required {
                title: "Shut down your Mac?",
                message: SESSION_ENDING_MESSAGE,
            },
            Self::LogOut => Confirmation::Required {
                title: "Log out now?",
                message: SESSION_ENDING_MESSAGE,
            },
            Self::EmptyTrash => Confirmation::FollowsFinder {
                title: "Empty Trash?",
                message: "The items in the Trash will be permanently deleted.",
            },
            Self::QuitAllApps => Confirmation::Computed,
            _ => Confirmation::None,
        }
    }

    /// The level a volume preset sets, from 0 to 1.
    pub fn volume(self) -> Option<f32> {
        match self {
            Self::Volume0 => Some(0.0),
            Self::Volume25 => Some(0.25),
            Self::Volume50 => Some(0.5),
            Self::Volume75 => Some(0.75),
            Self::Volume100 => Some(1.0),
            _ => None,
        }
    }

    /// Level and mute actions; macOS draws its own display only for real media keys.
    pub fn shows_volume_feedback(self) -> bool {
        matches!(
            self,
            Self::ToggleMute | Self::VolumeUp | Self::VolumeDown | Self::SetVolume
        ) || self.volume().is_some()
    }

    /// What to ask before running, or `None` to run at once. Quit All asks through
    /// [`quit_all_prompt`], once its targets are counted. Finder's Trash warning is read only
    /// for the action that follows it, as
    /// Tinycast/Features/SystemActions/UI/SystemActionCoordinator.swift:43 does.
    pub fn prompt(
        self,
        finder_warns_before_emptying_trash: impl FnOnce() -> bool,
    ) -> Option<Prompt> {
        let (title, message) = match self.confirmation() {
            Confirmation::None | Confirmation::Computed => return None,
            Confirmation::FollowsFinder { .. } if !finder_warns_before_emptying_trash() => {
                return None;
            }
            Confirmation::Required { title, message }
            | Confirmation::FollowsFinder { title, message } => (title, message),
        };
        Some(Prompt {
            title: title.to_owned(),
            message: message.to_owned(),
            symbol: self.sf_symbol(),
            confirm_title: self.name().to_owned(),
        })
    }
}

/// Quit All confirms first, and the resolved list is both counted and terminated.
pub fn quit_all_prompt(targets: usize) -> Option<Prompt> {
    (targets > 0).then(|| Prompt {
        title: format!("Quit {targets} applications?"),
        message: "Applications with unsaved changes will ask you to save.".to_owned(),
        symbol: SystemAction::QuitAllApps.sf_symbol(),
        confirm_title: "Quit All".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_catalog_names_every_action_once() {
        assert_eq!(ALL.len(), 32);
        let names: HashSet<String> = ALL
            .iter()
            .map(|action| action.name().to_lowercase())
            .collect();
        assert_eq!(names.len(), ALL.len(), "names are unique");
        for action in ALL {
            assert!(!action.name().is_empty() && !action.sf_symbol().is_empty());
            assert_eq!(SystemAction::for_entry_id(&action.entry_id()), Some(action));
            assert_eq!(action.entry_id(), format!("system-action:{}", action.id()));
        }
        assert_eq!(SystemAction::for_entry_id("system-action:unknown"), None);
    }

    #[test]
    fn only_the_disruptive_actions_confirm() {
        let confirmed: Vec<SystemAction> = ALL
            .into_iter()
            .filter(|action| action.confirmation() != Confirmation::None)
            .collect();
        assert_eq!(
            confirmed,
            [
                SystemAction::Restart,
                SystemAction::ShutDown,
                SystemAction::EmptyTrash,
                SystemAction::QuitAllApps,
                SystemAction::LogOut,
            ]
        );
        for action in ALL {
            if let Confirmation::Required { title, message }
            | Confirmation::FollowsFinder { title, message } = action.confirmation()
            {
                assert!(!title.is_empty() && !message.is_empty());
            }
        }
        let follows_finder: Vec<SystemAction> = ALL
            .into_iter()
            .filter(|action| matches!(action.confirmation(), Confirmation::FollowsFinder { .. }))
            .collect();
        assert_eq!(follows_finder, [SystemAction::EmptyTrash]);
        assert_eq!(
            SystemAction::QuitAllApps.confirmation(),
            Confirmation::Computed
        );
    }

    #[test]
    fn a_prompt_follows_finder_and_the_target_count() {
        let unread = || panic!("only Empty Trash reads Finder's warning");
        assert_eq!(SystemAction::LockScreen.prompt(unread), None);
        let restart = SystemAction::Restart
            .prompt(unread)
            .expect("restart always asks");
        assert_eq!(restart.title, "Restart your Mac?");
        assert_eq!(restart.confirm_title, "Restart");
        let log_out = SystemAction::LogOut
            .prompt(|| false)
            .expect("log out always asks");
        assert_eq!(log_out.title, "Log out now?");
        assert_eq!(log_out.confirm_title, "Log Out");
        assert_eq!(log_out.message, SESSION_ENDING_MESSAGE);
        assert!(SystemAction::EmptyTrash.prompt(|| true).is_some());
        assert_eq!(SystemAction::EmptyTrash.prompt(|| false), None);
        assert_eq!(SystemAction::QuitAllApps.prompt(|| true), None);
        assert_eq!(quit_all_prompt(0), None);
        assert_eq!(
            quit_all_prompt(3).map(|prompt| prompt.title).as_deref(),
            Some("Quit 3 applications?")
        );
    }
}
