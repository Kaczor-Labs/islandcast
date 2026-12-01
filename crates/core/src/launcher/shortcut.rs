// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Palette/PaletteShortcut.swift, with the tests from Tests/PaletteShortcutTests.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: `requiresExpanded` is left out, because the compact bar has no shortcut slots.

//! A chord aimed at the selected row. The palette recognises it; the screen decides what it does.

/// The modifier keys held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteShortcut {
    /// ⌘⌫ or ⌘⌦.
    CommandDelete,
    /// ⌃X.
    Delete,
    /// ⌃⇧X.
    DeleteAll,
    /// ⇧⌘C.
    CopyFile,
    /// ⌥⌘C.
    CopyName,
    /// ⌃⌘C.
    CopyPath,
    /// ⇧⌘T.
    CopyText,
    /// ⇧⌘↵, matched by the Return handler rather than `resolve`.
    CopyCalculation,
    /// ⇧⌘V.
    PasteFile,
    /// ⌘Y.
    QuickLook,
    /// ⌘O, the row handed to the app that owns it.
    OpenInApp,
    /// ⌘I.
    ShowDetails,
    /// ⇧⌘F.
    ToggleFavorite,
    /// ⇧⌘H.
    HideFromSearch,
    /// ⌃⇧Q.
    Quit,
    /// ⌃⌥⇧Q.
    ForceQuit,
    /// ⌃⇧M; ⌘M stays the app menu's Minimize.
    MinimizeWindow,
    /// ⌃⇧H; ⌘H stays the app menu's Hide.
    HideApp,
    /// ⌘R.
    Restart,
    /// ⌘N, a new one of whatever the screen holds.
    NewItem,
    /// ⌘E, the row opened in its editor.
    Edit,
    /// ⌘D.
    Duplicate,
    /// ⌘F, for a screen whose ⌘↵ already does something else.
    ShowInFinder,
    /// ⌥⌘,, the screen's own settings; ⌘, alone stays the app's.
    Settings,
    /// ⌘J.
    ContinueInChat,
    /// ⌘.
    Pin,
    /// ⌘1…⌘0, handed over as a slot.
    FavoriteSlot(usize),
}

impl PaletteShortcut {
    /// `matches` says whether the pressed key is the given letter.
    pub fn resolve(
        modifiers: Modifiers,
        is_delete_key: bool,
        matches: impl Fn(char) -> bool,
    ) -> Option<Self> {
        let Modifiers {
            command,
            shift,
            option,
            control,
        } = modifiers;
        if is_delete_key {
            return command.then_some(Self::CommandDelete);
        }
        if command && matches('c') {
            if shift {
                return Some(Self::CopyFile);
            }
            if option {
                return Some(Self::CopyName);
            }
            return control.then_some(Self::CopyPath);
        }
        if command && shift && matches('v') {
            return Some(Self::PasteFile);
        }
        if command && shift && matches('t') {
            return Some(Self::CopyText);
        }
        if command && matches('y') {
            return Some(Self::QuickLook);
        }
        if command && !shift && matches('o') {
            return Some(Self::OpenInApp);
        }
        if command && !shift && matches('i') {
            return Some(Self::ShowDetails);
        }
        if control && matches('x') {
            return Some(if shift { Self::DeleteAll } else { Self::Delete });
        }
        if command && matches('f') {
            return Some(if shift {
                Self::ToggleFavorite
            } else {
                Self::ShowInFinder
            });
        }
        if command && shift && matches('h') {
            return Some(Self::HideFromSearch);
        }
        if control && shift && matches('q') {
            return Some(if option { Self::ForceQuit } else { Self::Quit });
        }
        if control && shift && matches('m') {
            return Some(Self::MinimizeWindow);
        }
        if control && shift && matches('h') {
            return Some(Self::HideApp);
        }
        if command && matches('r') {
            return Some(Self::Restart);
        }
        if command && !shift && matches('n') {
            return Some(Self::NewItem);
        }
        if command && !shift && !option && !control && matches('e') {
            return Some(Self::Edit);
        }
        if command && !shift && matches('d') {
            return Some(Self::Duplicate);
        }
        if command && option && matches(',') {
            return Some(Self::Settings);
        }
        if command && matches('j') {
            return Some(Self::ContinueInChat);
        }
        None
    }

    pub fn closes_menu(self) -> bool {
        match self {
            Self::Delete
            | Self::DeleteAll
            | Self::CopyFile
            | Self::CopyName
            | Self::CopyPath
            | Self::CopyText
            | Self::CopyCalculation
            | Self::QuickLook
            | Self::OpenInApp
            | Self::ShowDetails
            | Self::ToggleFavorite
            | Self::HideFromSearch
            | Self::MinimizeWindow
            | Self::NewItem
            | Self::Settings
            | Self::Edit
            | Self::Duplicate
            | Self::ShowInFinder => true,
            Self::CommandDelete
            | Self::PasteFile
            | Self::Quit
            | Self::ForceQuit
            | Self::HideApp
            | Self::Restart
            | Self::Pin
            | Self::FavoriteSlot(_)
            | Self::ContinueInChat => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PaletteShortcut::*;
    use super::*;

    const COMMAND: u8 = 1;
    const SHIFT: u8 = 2;
    const OPTION: u8 = 4;
    const CONTROL: u8 = 8;
    const DELETE: u8 = 16;

    fn resolve(key: Option<char>, held: u8) -> Option<PaletteShortcut> {
        let modifiers = Modifiers {
            command: held & COMMAND != 0,
            shift: held & SHIFT != 0,
            option: held & OPTION != 0,
            control: held & CONTROL != 0,
        };
        PaletteShortcut::resolve(modifiers, held & DELETE != 0, |letter| Some(letter) == key)
    }

    #[test]
    fn chords_resolve_like_the_source() {
        assert_eq!(resolve(None, COMMAND | DELETE), Some(CommandDelete));
        assert_eq!(resolve(None, DELETE), None);
        assert_eq!(resolve(None, CONTROL | DELETE), None);

        assert_eq!(resolve(Some('c'), COMMAND | SHIFT), Some(CopyFile));
        assert_eq!(resolve(Some('c'), COMMAND | OPTION), Some(CopyName));
        assert_eq!(resolve(Some('c'), COMMAND | CONTROL), Some(CopyPath));
        assert_eq!(resolve(Some('c'), COMMAND), None);
        assert_eq!(
            resolve(Some('c'), COMMAND | SHIFT | OPTION | CONTROL),
            Some(CopyFile)
        );
        assert_eq!(
            resolve(Some('c'), COMMAND | OPTION | CONTROL),
            Some(CopyName)
        );

        assert_eq!(resolve(Some('v'), COMMAND | SHIFT), Some(PasteFile));
        assert_eq!(resolve(Some('v'), COMMAND), None);
        assert_eq!(resolve(Some('t'), COMMAND | SHIFT), Some(CopyText));
        assert_eq!(resolve(Some('t'), COMMAND), None);
        assert_eq!(resolve(Some('t'), COMMAND | SHIFT | OPTION), Some(CopyText));
        assert_eq!(resolve(Some('y'), COMMAND), Some(QuickLook));
        assert_eq!(resolve(Some('y'), COMMAND | SHIFT), Some(QuickLook));
        assert_eq!(resolve(Some('o'), COMMAND), Some(OpenInApp));
        assert_eq!(resolve(Some('o'), COMMAND | SHIFT), None);
        assert_eq!(resolve(Some('i'), COMMAND), Some(ShowDetails));
        assert_eq!(resolve(Some('i'), COMMAND | SHIFT), None);

        assert_eq!(resolve(Some('x'), CONTROL), Some(Delete));
        assert_eq!(resolve(Some('x'), SHIFT | CONTROL), Some(DeleteAll));
        assert_eq!(resolve(Some('x'), COMMAND | CONTROL), Some(Delete));
        assert_eq!(resolve(Some('x'), COMMAND), None);

        assert_eq!(resolve(Some('f'), COMMAND | SHIFT), Some(ToggleFavorite));
        assert_eq!(
            resolve(Some('f'), COMMAND | SHIFT | CONTROL),
            Some(ToggleFavorite)
        );
        assert_eq!(resolve(Some('f'), COMMAND), Some(ShowInFinder));
        assert_eq!(resolve(Some('h'), COMMAND | SHIFT), Some(HideFromSearch));
        assert_eq!(resolve(Some('h'), COMMAND), None);
        assert_eq!(resolve(Some('q'), SHIFT | CONTROL), Some(Quit));
        assert_eq!(resolve(Some('q'), CONTROL), None);
        assert_eq!(
            resolve(Some('q'), SHIFT | OPTION | CONTROL),
            Some(ForceQuit)
        );
        assert_eq!(resolve(Some('m'), SHIFT | CONTROL), Some(MinimizeWindow));
        assert_eq!(resolve(Some('m'), COMMAND), None);
        assert_eq!(resolve(Some('h'), SHIFT | CONTROL), Some(HideApp));
        assert_eq!(resolve(Some('r'), COMMAND), Some(Restart));
        assert_eq!(resolve(Some('r'), COMMAND | SHIFT), Some(Restart));

        assert_eq!(resolve(Some('j'), COMMAND), Some(ContinueInChat));
        assert_eq!(resolve(Some('n'), COMMAND), Some(NewItem));
        assert_eq!(resolve(Some('n'), COMMAND | SHIFT), None);
        assert_eq!(resolve(Some('e'), COMMAND), Some(Edit));
        assert_eq!(resolve(Some('e'), 0), None);
        assert_eq!(resolve(Some('e'), COMMAND | SHIFT), None);
        assert_eq!(resolve(Some('e'), COMMAND | OPTION), None);
        assert_eq!(resolve(Some('e'), COMMAND | CONTROL), None);
        assert_eq!(resolve(Some('d'), COMMAND), Some(Duplicate));
        assert_eq!(resolve(Some('d'), COMMAND | SHIFT), None);
        assert_eq!(resolve(Some(','), COMMAND | OPTION), Some(Settings));
        assert_eq!(resolve(Some(','), COMMAND), None);

        assert_eq!(resolve(Some('k'), COMMAND), None);
        assert_eq!(resolve(Some('p'), COMMAND), None);
        assert_eq!(resolve(Some('a'), 0), None);
    }

    #[test]
    fn some_chords_close_an_open_menu() {
        let closing = [
            Delete,
            DeleteAll,
            CopyFile,
            CopyName,
            CopyPath,
            CopyText,
            CopyCalculation,
            QuickLook,
            OpenInApp,
            ShowDetails,
            ToggleFavorite,
            HideFromSearch,
            MinimizeWindow,
            NewItem,
            Settings,
            Edit,
            Duplicate,
            ShowInFinder,
        ];
        let leaving = [
            CommandDelete,
            PasteFile,
            Quit,
            ForceQuit,
            HideApp,
            Restart,
            Pin,
            FavoriteSlot(0),
            ContinueInChat,
        ];
        assert!(closing.iter().all(|shortcut| shortcut.closes_menu()));
        assert!(!leaving.iter().any(|shortcut| shortcut.closes_menu()));
    }
}
