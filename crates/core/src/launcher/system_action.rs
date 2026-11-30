//! The system actions the launcher lists.

/// One action on the Mac itself. `ALL` is the order the launcher and Settings list them in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemAction {
    LockScreen,
    Restart,
    ShutDown,
    ToggleMute,
    /// Sets the output volume to this percentage.
    Volume(u8),
    OpenTrash,
    EmptyTrash,
    EjectAllDisks,
    QuitAllApplications,
    DismissNotifications,
}

/// The colour of an action's icon tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Graphite,
    Orange,
    Red,
    Gray,
}

/// The question an action asks before it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Confirmation {
    pub title: &'static str,
    pub message: &'static str,
    /// The confirming button's label.
    pub confirm: &'static str,
}

const SESSION_ENDING: &str = "Applications with unsaved changes may ask you to save.";

impl SystemAction {
    pub const ALL: [Self; 14] = [
        Self::LockScreen,
        Self::Restart,
        Self::ShutDown,
        Self::ToggleMute,
        Self::Volume(0),
        Self::Volume(25),
        Self::Volume(50),
        Self::Volume(75),
        Self::Volume(100),
        Self::OpenTrash,
        Self::EmptyTrash,
        Self::EjectAllDisks,
        Self::QuitAllApplications,
        Self::DismissNotifications,
    ];

    /// The identity stored in favourites, usage and Settings.
    pub fn id(self) -> String {
        let name = match self {
            Self::LockScreen => "lock-screen",
            Self::Restart => "restart",
            Self::ShutDown => "shut-down",
            Self::ToggleMute => "toggle-mute",
            Self::Volume(percent) => return format!("system-action:volume-{percent}"),
            Self::OpenTrash => "open-trash",
            Self::EmptyTrash => "empty-trash",
            Self::EjectAllDisks => "eject-all-disks",
            Self::QuitAllApplications => "quit-all-apps",
            Self::DismissNotifications => "dismiss-notifications",
        };
        format!("system-action:{name}")
    }

    pub fn title(self) -> String {
        match self {
            Self::LockScreen => "Lock Screen",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut Down",
            Self::ToggleMute => "Toggle Mute",
            Self::Volume(percent) => return format!("Set Volume to {percent}%"),
            Self::OpenTrash => "Open Trash",
            Self::EmptyTrash => "Empty Trash",
            Self::EjectAllDisks => "Eject All Disks",
            Self::QuitAllApplications => "Quit All Applications",
            Self::DismissNotifications => "Dismiss Notifications",
        }
        .to_owned()
    }

    /// The system symbol drawn on the action's tile.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::LockScreen => "lock.fill",
            Self::Restart => "arrow.clockwise",
            Self::ShutDown => "power",
            Self::ToggleMute => "speaker.slash.fill",
            Self::Volume(0) => "speaker.fill",
            Self::Volume(1..=25) => "speaker.wave.1.fill",
            Self::Volume(26..=50) => "speaker.wave.2.fill",
            Self::Volume(_) => "speaker.wave.3.fill",
            Self::OpenTrash => "trash.fill",
            Self::EmptyTrash => "trash.slash.fill",
            Self::EjectAllDisks => "eject.fill",
            Self::QuitAllApplications => "xmark.circle.fill",
            Self::DismissNotifications => "bell.slash.fill",
        }
    }

    pub fn tint(self) -> Tint {
        match self {
            Self::LockScreen => Tint::Graphite,
            Self::Restart => Tint::Orange,
            Self::OpenTrash | Self::EjectAllDisks => Tint::Gray,
            Self::ShutDown
            | Self::ToggleMute
            | Self::Volume(_)
            | Self::EmptyTrash
            | Self::QuitAllApplications
            | Self::DismissNotifications => Tint::Red,
        }
    }

    /// What the launcher asks before running a destructive action; `None` runs at once.
    pub fn confirmation(self) -> Option<Confirmation> {
        let (title, message, confirm) = match self {
            Self::Restart => ("Restart your Mac?", SESSION_ENDING, "Restart"),
            Self::ShutDown => ("Shut down your Mac?", SESSION_ENDING, "Shut Down"),
            Self::EmptyTrash => (
                "Empty Trash?",
                "The items in the Trash will be permanently deleted.",
                "Empty Trash",
            ),
            Self::QuitAllApplications => ("Quit all applications?", SESSION_ENDING, "Quit All"),
            _ => return None,
        };
        Some(Confirmation {
            title,
            message,
            confirm,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_action_has_its_own_id_and_title() {
        let ids: HashSet<_> = SystemAction::ALL.iter().map(|action| action.id()).collect();
        let titles: HashSet<_> = SystemAction::ALL
            .iter()
            .map(|action| action.title())
            .collect();
        assert_eq!(ids.len(), SystemAction::ALL.len());
        assert_eq!(titles.len(), SystemAction::ALL.len());
        assert_eq!(SystemAction::Volume(50).id(), "system-action:volume-50");
    }

    #[test]
    fn only_destructive_actions_ask_first() {
        let asking: Vec<_> = SystemAction::ALL
            .into_iter()
            .filter(|action| action.confirmation().is_some())
            .collect();
        assert_eq!(
            asking,
            [
                SystemAction::Restart,
                SystemAction::ShutDown,
                SystemAction::EmptyTrash,
                SystemAction::QuitAllApplications
            ]
        );
    }
}
