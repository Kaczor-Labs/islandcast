// Ported from Tinycast, Tinycast/Features/Emoji/UI/EmojiScreen.swift, Tinycast/Features/Emoji/UI/EmojiGridView.swift and Tinycast/Palette/RootPaletteView.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use gpui_kit::{Context, EventEmitter, Keystroke, SharedString, Window};
use islandcast_core::chord::Chord;
use islandcast_core::emoji::{
    self, Action, Catalog, Direction, Library, Paste, PinMove, Preferences, Zoom,
};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::menu::SearchQuery;

use super::{Effect, Launcher};
use crate::emoji::{Choice, LibraryChange, Origin, PickerMenu, Request, Session, Surface};

#[path = "view.rs"]
mod view;

const SEARCH: &str = "Search emoji and symbols…";

impl EventEmitter<Request> for Launcher {}

impl Launcher {
    /// Opens a fresh picker in the current panel.
    pub fn open_emoji(
        &mut self,
        origin: Origin,
        target_name: Option<&str>,
        icon_path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette.close_menu();
        let mut session = Session::new(
            &self.emoji,
            target_name,
            icon_path,
            origin == Origin::Launcher,
        );
        if self.page.is_some() {
            session.covers_page = true;
            self.page_focus = window.focused(cx);
        }
        self.emoji.session = Some(session);
        self.input
            .update(cx, |input, cx| input.set_placeholder(SEARCH, window, cx));
        self.sync(window, cx);
    }

    /// Whether the launcher currently displays the picker.
    pub fn emoji_is_open(&self) -> bool {
        self.emoji.session.is_some()
    }

    /// Keeps the catalog owned by the launcher after background indexing completes.
    pub fn set_emoji_catalog(&mut self, catalog: Catalog, cx: &mut Context<Self>) {
        self.emoji.catalog = Some(catalog);
        self.refresh_emoji(None);
        cx.notify();
    }

    /// Catalog used to validate visible pin neighbors.
    pub fn emoji_catalog(&self) -> Option<&Catalog> {
        self.emoji.catalog.as_ref()
    }

    /// Shows the preferences and stored library loaded at startup.
    pub fn init_emoji(
        &mut self,
        preferences: Preferences,
        library: Library,
        cx: &mut Context<Self>,
    ) {
        self.emoji.preferences = preferences;
        self.emoji.library = library;
        self.refresh_emoji(None);
        cx.notify();
    }

    /// Shows a persistent notice while emoji changes cannot be saved to disk.
    pub fn set_emoji_storage_warning(
        &mut self,
        warning: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.emoji.storage_warning = warning;
        cx.notify();
    }

    /// Refreshes the section affected by a copy, paste, or pin change.
    pub fn update_emoji_library(
        &mut self,
        library: Library,
        change: LibraryChange,
        cx: &mut Context<Self>,
    ) {
        self.emoji.library = library;
        self.refresh_emoji(Some(change));
        cx.notify();
    }

    /// Values displayed on the Settings page.
    pub fn emoji_preferences(&self) -> Preferences {
        self.emoji.preferences
    }

    /// Shows a successfully saved preference.
    pub fn set_emoji_preferences(&mut self, preferences: Preferences, cx: &mut Context<Self>) {
        let was_default = self
            .emoji
            .session
            .as_ref()
            .is_some_and(|session| session.grid.columns == self.emoji.preferences.columns);
        self.emoji.preferences = preferences;
        if was_default {
            self.zoom_emoji(Zoom::ActualSize);
        }
        cx.notify();
    }

    /// The saved shortcut and its registration status.
    pub fn emoji_shortcut(&self) -> (Option<Chord>, Option<&SharedString>) {
        (self.emoji.shortcut, self.emoji.shortcut_note.as_ref())
    }

    /// Shows the chord and any registration error alongside it.
    pub fn set_emoji_shortcut(
        &mut self,
        chord: Option<Chord>,
        note: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.emoji.shortcut = chord;
        self.emoji.shortcut_note = note;
        let id = Command::SearchEmoji.id();
        self.palette_mut().replace_hotkey_caps(
            |entry| entry == id,
            chord.map(|chord| (id.to_owned(), chord.keycaps())),
        );
        cx.notify();
    }

    pub(super) fn restore_launcher_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.set_placeholder("Search for apps and commands…", window, cx)
        });
    }

    fn leave_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.emoji.session = None;
        self.restore_launcher_search(window, cx);
        self.sync(window, cx);
    }

    pub(super) fn emoji_query(&mut self, query: &str) -> bool {
        let Some(session) = self.emoji.session.as_mut() else {
            return false;
        };
        if session.query != query {
            session.query = query.to_owned();
            self.refresh_emoji(None);
        }
        true
    }

    fn refresh_emoji(&mut self, change: Option<LibraryChange>) {
        let Some(session) = self.emoji.session.as_mut() else {
            return;
        };
        let results = emoji::results(
            self.emoji.catalog.as_ref(),
            &session.query,
            session.filter,
            session.grid.columns,
            &self.emoji.library,
        );
        session.grid.refresh(results, change);
    }

    fn zoom_emoji(&mut self, zoom: Zoom) {
        let Some(session) = self.emoji.session.as_mut() else {
            return;
        };
        let columns = session
            .grid
            .columns
            .zoom(zoom, self.emoji.preferences.columns);
        if columns != session.grid.columns {
            let results = emoji::results(
                self.emoji.catalog.as_ref(),
                &session.query,
                session.filter,
                columns,
                &self.emoji.library,
            );
            session.grid.zoom(columns, results);
        }
    }

    pub(super) fn emoji_menu_text(&self) -> Option<&str> {
        Some(&self.emoji.session.as_ref()?.menu.as_ref()?.query)
    }

    pub(super) fn emoji_menu_query(&mut self, query: &str) -> bool {
        let Some(session) = self.emoji.session.as_mut() else {
            return false;
        };
        let Some(menu) = session.menu.as_mut() else {
            return false;
        };
        if menu.query == query {
            return true;
        }
        menu.query = query.to_owned();
        let scroll = menu.scroll.clone();
        let query = SearchQuery::new(query);
        let selected = self
            .emoji
            .session
            .as_ref()
            .and_then(|session| {
                let menu = session.menu.as_ref()?;
                menu.items(&self.emoji, session)
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.enabled)
                    .filter_map(|(index, item)| {
                        query.score(&item.title).map(|score| (index, score))
                    })
                    .max_by_key(|&(index, score)| (score, std::cmp::Reverse(index)))
                    .map(|(index, _)| index)
            })
            .unwrap_or_default();
        if let Some(menu) = self
            .emoji
            .session
            .as_mut()
            .and_then(|session| session.menu.as_mut())
        {
            menu.selection = selected;
        }
        scroll.scroll_to_item(selected);
        true
    }

    pub(super) fn close_emoji_menu(&mut self) {
        if let Some(session) = &mut self.emoji.session {
            session.menu = None;
        }
    }

    fn toggle_emoji_menu(&mut self, surface: Surface, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.emoji.session.as_mut() else {
            return;
        };
        if session
            .menu
            .as_ref()
            .is_some_and(|menu| menu.surface == surface)
        {
            session.menu = None;
        } else if surface == Surface::Categories || session.grid.selected().is_some() {
            self.palette.close_menu();
            let menu = PickerMenu::new(surface, session.filter);
            menu.scroll.scroll_to_item(menu.selection);
            session.menu = Some(menu);
        }
        self.menu_input.update(cx, |input, cx| {
            input.set_placeholder(
                if surface == Surface::Categories && self.emoji_menu_text().is_some() {
                    "Search…"
                } else {
                    "Search for actions…"
                },
                window,
                cx,
            );
        });
        self.sync(window, cx);
    }

    fn choose_emoji(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        self.close_emoji_menu();
        self.palette.close_menu();
        let Some(session) = self.emoji.session.as_mut() else {
            return;
        };
        let entry = session.grid.selected();
        match choice {
            Choice::Filter(filter) => {
                session.filter = filter;
                self.refresh_emoji(None);
            }
            Choice::Zoom(zoom) => self.zoom_emoji(zoom),
            Choice::Deliver(action) => {
                if let Some(entry) = entry {
                    cx.emit(Request::Deliver(entry, action));
                }
            }
            Choice::TogglePin => {
                if let Some(entry) = entry {
                    cx.emit(Request::TogglePin(entry));
                }
            }
            Choice::MovePin(direction) => {
                if let Some(entry) = entry {
                    cx.emit(Request::MovePin(entry, direction));
                }
            }
        }
        self.sync(window, cx);
    }

    fn activate_emoji_menu_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let choice = self.emoji.session.as_ref().and_then(|session| {
            let menu = session.menu.as_ref()?;
            menu.items(&self.emoji, session)
                .get(row)
                .filter(|item| item.enabled)
                .map(|item| item.choice)
        });
        if let Some(choice) = choice {
            self.choose_emoji(choice, window, cx);
        }
    }

    fn move_emoji_menu(&mut self, delta: isize) {
        let Some(session) = self.emoji.session.as_ref() else {
            return;
        };
        let Some(menu) = &session.menu else { return };
        let items = menu.items(&self.emoji, session);
        let mut next = menu.selection;
        while let Some(row) = next
            .checked_add_signed(delta)
            .filter(|&row| row < items.len())
        {
            if items[row].enabled {
                if let Some(menu) = self
                    .emoji
                    .session
                    .as_mut()
                    .and_then(|session| session.menu.as_mut())
                {
                    menu.selection = row;
                    menu.scroll.scroll_to_item(row);
                }
                return;
            }
            next = row;
        }
    }

    pub(super) fn emoji_keystroke(
        &mut self,
        stroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.emoji.session.as_mut() else {
            return false;
        };
        let editing = if session.menu.is_some() {
            &self.menu_input
        } else {
            &self.input
        };
        if !self.palette.is_menu_open() && editing.read(cx).is_composing() {
            return false;
        }
        let modifiers = stroke.modifiers;
        let command = modifiers.platform && !modifiers.control;
        let command_only = command && !modifiers.alt && !modifiers.shift;
        let key = stroke.key.as_str();
        if command_only {
            match key {
                "p" => {
                    self.toggle_emoji_menu(Surface::Categories, window, cx);
                    return true;
                }
                "k" => {
                    self.toggle_emoji_menu(Surface::Actions, window, cx);
                    return true;
                }
                "," => {
                    self.close_emoji_menu();
                    self.palette.close_menu();
                    cx.emit(Effect::RunCommand(Command::Settings.id().into()));
                    return true;
                }
                _ => {}
            }
        }
        if self.palette.is_menu_open() {
            return false;
        }
        let choice = match key {
            "enter" if command => Some(Choice::Deliver(Action::Copy)),
            "enter" if modifiers.alt => Some(Choice::Deliver(Action::Paste(Paste::KeepOpen))),
            "up" if command && modifiers.alt => Some(Choice::MovePin(PinMove::Up)),
            "down" if command && modifiers.alt => Some(Choice::MovePin(PinMove::Down)),
            "." if command_only => Some(Choice::TogglePin),
            "0" if command_only => Some(Choice::Zoom(Zoom::ActualSize)),
            "=" | "+" if command && !modifiers.alt => Some(Choice::Zoom(Zoom::In)),
            "-" if command_only => Some(Choice::Zoom(Zoom::Out)),
            _ => None,
        };
        if let Some(choice) = choice {
            self.choose_emoji(choice, window, cx);
            return true;
        }

        let bare = !command && !modifiers.shift && !modifiers.alt && !modifiers.control;
        let control_move =
            modifiers.control && !modifiers.platform && !modifiers.shift && !modifiers.alt;
        match key {
            "escape" => {
                if let Some(menu) = session.menu.as_mut() {
                    if menu.query.is_empty() {
                        session.menu = None;
                    } else {
                        menu.query.clear();
                        // Sync the field and the best unfiltered row together.
                        let surface = menu.surface;
                        session.menu = Some(PickerMenu::new(surface, session.filter));
                    }
                } else if !session.query.is_empty() {
                    self.emoji_query("");
                } else if session.can_go_back {
                    self.emoji.session = None;
                    self.restore_launcher_search(window, cx);
                } else {
                    cx.emit(Effect::Hide);
                }
                self.sync(window, cx);
                true
            }
            "enter" if bare => {
                if let Some(row) = session.menu.as_ref().map(|menu| menu.selection) {
                    self.activate_emoji_menu_row(row, window, cx);
                } else {
                    self.choose_emoji(Choice::Deliver(Action::Paste(Paste::Close)), window, cx);
                }
                true
            }
            "tab" => {
                if session.menu.is_none() {
                    let query = std::mem::take(&mut session.query);
                    self.emoji.session = None;
                    self.palette.set_query(&query);
                    self.restore_launcher_search(window, cx);
                    self.sync(window, cx);
                }
                true
            }
            "backspace" if bare && session.menu.is_none() && session.query.is_empty() => {
                if !session.can_go_back {
                    self.palette.opened();
                }
                self.emoji.session = None;
                self.restore_launcher_search(window, cx);
                self.sync(window, cx);
                true
            }
            key if bare || control_move => {
                let direction = match key {
                    "left" if bare && session.menu.is_none() => Direction::Left,
                    "right" if bare && session.menu.is_none() => Direction::Right,
                    "up" if bare => Direction::Up,
                    "down" if bare => Direction::Down,
                    "p" if control_move => Direction::Up,
                    "n" if control_move => Direction::Down,
                    _ => return false,
                };
                if session.menu.is_some() {
                    self.move_emoji_menu(if direction == Direction::Up { -1 } else { 1 });
                } else if !session.grid.step(direction) {
                    return false;
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }
}
