// Ported from Tinycast, Tinycast/Features/{Quicklinks/UI/QuicklinkListScreen,Snippets/UI/SnippetsScreen}.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use crate::launcher::shortcut::PaletteShortcut;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemAction {
    Open,
    DefaultHandler,
    Copy,
    Paste,
    Edit,
    Create,
    Duplicate,
    Pin,
    Reveal,
    Delete,
    Toggle,
    HideFromRoot,
    Shortcut,
    Settings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextItemMenu {
    Quicklink {
        alternate_app: bool,
        pinned: bool,
        revealable: bool,
    },
    Snippet {
        copy_by_default: bool,
        pinned: bool,
    },
}

#[derive(Clone, Copy)]
pub struct ActionRow {
    pub title: &'static str,
    pub symbol: &'static str,
    pub chord: &'static str,
    pub action: ItemAction,
}

impl TextItemMenu {
    pub fn secondary(self) -> Option<ItemAction> {
        match self {
            Self::Quicklink { alternate_app, .. } => {
                alternate_app.then_some(ItemAction::DefaultHandler)
            }
            Self::Snippet {
                copy_by_default, ..
            } => Some(if copy_by_default {
                ItemAction::Paste
            } else {
                ItemAction::Copy
            }),
        }
    }

    pub fn primary_title(self) -> &'static str {
        match self {
            Self::Quicklink { .. } => "Open Quicklink",
            Self::Snippet {
                copy_by_default: true,
                ..
            } => "Copy Snippet",
            Self::Snippet { .. } => "Paste Snippet",
        }
    }

    pub fn shortcut(self, shortcut: PaletteShortcut) -> Option<ItemAction> {
        let link = matches!(self, Self::Quicklink { .. });
        Some(match shortcut {
            PaletteShortcut::Edit => ItemAction::Edit,
            PaletteShortcut::NewItem => ItemAction::Create,
            PaletteShortcut::Pin => ItemAction::Pin,
            PaletteShortcut::Delete => ItemAction::Delete,
            PaletteShortcut::Settings => ItemAction::Settings,
            PaletteShortcut::ShowInFinder
                if !matches!(
                    self,
                    Self::Quicklink {
                        revealable: false,
                        ..
                    }
                ) =>
            {
                ItemAction::Reveal
            }
            PaletteShortcut::Duplicate if link => ItemAction::Duplicate,
            PaletteShortcut::CopyPath if link => ItemAction::Copy,
            _ => return None,
        })
    }

    pub fn actions(self) -> Vec<ActionRow> {
        let row = |title, symbol, chord, action| ActionRow {
            title,
            symbol,
            chord,
            action,
        };
        let mut rows = vec![];
        let (pinned, revealable, delete_title) = match self {
            Self::Quicklink {
                alternate_app,
                pinned,
                revealable,
            } => {
                rows.push(row("Open Quicklink", "link", "↵", ItemAction::Open));
                if alternate_app {
                    rows.push(row(
                        "Open With Default App",
                        "arrow.up.forward.app",
                        "⌘↵",
                        ItemAction::DefaultHandler,
                    ));
                }
                rows.extend([
                    row("Copy Link", "doc.on.clipboard", "⌃⌘C", ItemAction::Copy),
                    row("Edit Quicklink", "pencil", "⌘E", ItemAction::Edit),
                    row("Create Quicklink", "plus", "⌘N", ItemAction::Create),
                    row(
                        "Duplicate Quicklink",
                        "plus.square.on.square",
                        "⌘D",
                        ItemAction::Duplicate,
                    ),
                    row(
                        if pinned {
                            "Unpin Quicklink"
                        } else {
                            "Pin Quicklink"
                        },
                        "pin",
                        "⌘.",
                        ItemAction::Pin,
                    ),
                ]);
                (pinned, revealable, "Delete Quicklink")
            }
            Self::Snippet {
                copy_by_default,
                pinned,
            } => {
                let (copy, paste) = ("Copy Snippet", "Paste Snippet");
                let (primary, secondary) = if copy_by_default {
                    (
                        (copy, "doc.on.doc", ItemAction::Copy),
                        (paste, "text.quote", ItemAction::Paste),
                    )
                } else {
                    (
                        (paste, "text.quote", ItemAction::Paste),
                        (copy, "doc.on.doc", ItemAction::Copy),
                    )
                };
                rows.extend([
                    row(primary.0, primary.1, "↵", primary.2),
                    row(secondary.0, secondary.1, "⌘↵", secondary.2),
                    row("Edit Snippet", "pencil", "⌘E", ItemAction::Edit),
                    row("Create Snippet", "plus", "⌘N", ItemAction::Create),
                    row(
                        if pinned {
                            "Unpin Snippet"
                        } else {
                            "Pin Snippet"
                        },
                        "pin",
                        "⌘.",
                        ItemAction::Pin,
                    ),
                ]);
                (pinned, true, "Delete Snippet")
            }
        };
        if pinned && let Some(pin) = rows.last_mut() {
            pin.symbol = "pin.slash";
        }
        if revealable {
            rows.push(row("Show in Finder", "folder", "⌘F", ItemAction::Reveal));
        }
        rows.push(row(delete_title, "trash", "⌃X", ItemAction::Delete));
        rows
    }
}
