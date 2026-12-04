// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5: the header, bottom bar and menu placement of
// Tinycast/Palette/RootPaletteView.swift, Tinycast/Features/Launcher/UI/LauncherList.swift,
// AppRow.swift and SectionHeader.swift, Tinycast/Palette/EmptyResults.swift and
// SlotChordReveal.swift, Tinycast/DesignSystem/PopoverMenu.swift, BarButton.swift,
// KeyCapChip.swift, MenuCircleButton.swift and IconTile.swift, and
// Tinycast/Features/Launcher/UI/LeadCard.swift and
// Tinycast/Features/Calculator/UI/CalculatorCardView.swift. AGPL-3.0-or-later.
//
// Changed in the port: SwiftUI views become one gpui view. The source's glass surfaces are
// AppKit materials; here the panel's blur is the window's own and the bar controls and menus
// are tinted fills. A menu is drawn inside the launcher's window instead of in a window of its
// own. The list is faded row by row where the source masks it with a gradient.

//! The launcher's view: the search field, the list, the floating bar and its menus.

use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Paste};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext, Context, Div, Entity, EventEmitter, Focusable,
    FontWeight, HighlightStyle, Hsla, KeystrokeEvent, MouseButton, ScrollHandle, SharedString,
    StyleRefinement, StyledText, Subscription, Task, TextRun, Window, div, point, prelude::*, px,
};
use islandcast_core::IconTint;
use islandcast_core::downloads_extras::{
    card_syntax as syntax,
    inline::{Answer as InlineAnswer, Calculation, Value},
};
use islandcast_core::hyper_key;
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::edge_dissolve::EdgeDissolve;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::launcher::menu::{self, MenuItem};
use islandcast_core::launcher::palette::{
    Effect, Environment, Key, ListItem, MenuView, Palette, Screen, ScrollKind,
};
use islandcast_core::launcher::reveal::{self, Edge};
use islandcast_core::launcher::shortcut::Modifiers;
use islandcast_core::launcher::system_action::SystemAction;
use islandcast_core::launcher::{PANEL_HEIGHT, PANEL_WIDTH};
use islandcast_core::text_items::launcher::ItemAction;

use crate::images::{Images, Weight};
use crate::island::COMPACT_HEIGHT;
use crate::theme::{self, font, radius, size, spacing};

mod arguments;
pub mod settings;

#[path = "../emoji/launcher.rs"]
mod emoji;

#[cfg(test)]
mod tests;

/// The launcher's retained state: the rules' own state plus what only a view has.
pub struct Launcher {
    palette: Palette,
    input: Entity<InputState>,
    menu_input: Entity<InputState>,
    root_arguments: arguments::RootArguments,
    scroll: ScrollHandle,
    applied_scroll: Option<u64>,
    menu_scroll: ScrollHandle,
    applied_menu_selection: Option<usize>,
    images: Images,
    file_icons: Option<Entity<crate::file_search::FileIcons>>,
    _file_icons_changed: Option<Subscription>,
    file_drag: crate::file_search::DragGesture,
    running: HashSet<String>,
    /// How the Hyper Key is set, which decides how a hot key held with it is spelled.
    hyper_key: hyper_key::Preferences,
    version: SharedString,
    clock: Box<dyn Fn() -> f64>,
    /// ⌘ has been held alone long enough, so favorites show their digit.
    command_held: bool,
    /// ⌘ was part of a chord since it went down, so this hold reveals nothing.
    command_chorded: bool,
    command_hold: Option<Task<()>>,
    sharing_file: bool,
    hovered_row: Option<usize>,
    dialog: Option<Dialog>,
    window: AnyWindowHandle,
    _subscriptions: [Subscription; 4],
    volume_picker: Option<Entity<crate::display_sound::VolumePicker>>,
    emoji: crate::emoji::Picker,
    /// A feature's own screen, shown in place of the launcher's until it is closed.
    page: Option<gpui_kit::AnyView>,
    /// Whether Escape puts the page away here, for a page that does not handle the key itself.
    page_closes_on_escape: bool,
    /// The page's focused field while the emoji picker is drawn over it, given back on return.
    page_focus: Option<gpui_kit::FocusHandle>,
}

/// What the app must do; the view itself never launches, quits or copies.
impl EventEmitter<Effect> for Launcher {}

/// A question or a failure shown over the list until it is answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub symbol: &'static str,
    pub title: String,
    pub message: String,
    /// The button that agrees; `None` leaves a single button that closes the dialog.
    pub confirm_title: Option<String>,
    pub answer: Answer,
}

/// What agreeing to a dialog asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Run(SystemAction),
    /// Open this System Settings page.
    OpenSettings(&'static str),
    Nothing,
    SetVolume(islandcast_core::display_sound::Fraction),
    CancelVolume,
}

/// The user agreed to a dialog.
impl EventEmitter<Answer> for Launcher {}

const HEADER_ZONE: f32 = size::HEADER_PADDING + size::HEADER_HEIGHT;
const LIST_TOP_PADDING: f32 = spacing::XS;
const LIST_BOTTOM_PADDING: f32 = 8.0;
const SECTION_TITLE_HEIGHT: f32 = 14.0;
const ROW_HEIGHT: f32 = size::RESULT_ROW_ICON + spacing::SM * 2.0;
const CARD_HEIGHT: f32 = 28.0 * 2.0 + 46.0;
const PANEL: (f32, f32) = (PANEL_WIDTH as f32, PANEL_HEIGHT as f32);
/// Long enough that ⌘↵ or ⌘K never flashes the favorites' digits.
const COMMAND_HOLD_DELAY: Duration = Duration::from_millis(400);
const EMPTY_FEATURE_SEARCH: &str = "IslandcastEmptyFeatureSearch";

impl Launcher {
    /// `clock` gives the seconds since the Unix epoch.
    pub fn new(
        palette: Palette,
        images: Images,
        version: impl Into<SharedString>,
        clock: impl Fn() -> f64 + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search for apps and commands…"));
        let menu_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search for actions…"));
        let typed = cx.subscribe_in(&input, window, |view, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value();
                if view.emoji_query(&query) {
                    cx.notify();
                    return;
                }
                view.palette.set_query(&query);
                view.sync_root_arguments(window, cx);
                view.hovered_row = None;
                cx.notify();
            }
        });
        let menu_typed = cx.subscribe(&menu_input, |view, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value();
                if view.emoji_menu_query(&query) {
                    cx.notify();
                    return;
                }
                let now = (view.clock)();
                let environment = Environment {
                    now,
                    running: &view.running,
                    version: &view.version,
                };
                view.applied_menu_selection = None;
                view.menu_scroll.set_offset(point(px(0.0), px(0.0)));
                view.palette.set_menu_query(&query, environment);
                cx.notify();
            }
        });
        let this = cx.weak_entity();
        // Before the field's own bindings: the list owns the arrows, Return and Escape.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            this.update(cx, |view, cx| view.keystroke(event, window, cx))
                .ok();
        });
        let resigned = cx.observe_window_activation(window, |view, window, cx| {
            // A click or a shortcut that takes the keyboard elsewhere puts the launcher away.
            if !window.is_window_active() && !view.sharing_file {
                cx.emit(Effect::Hide);
            }
        });
        Self {
            palette,
            input,
            menu_input,
            root_arguments: Default::default(),
            scroll: ScrollHandle::new(),
            applied_scroll: None,
            menu_scroll: ScrollHandle::new(),
            applied_menu_selection: None,
            file_icons: None,
            _file_icons_changed: None,
            file_drag: crate::file_search::DragGesture::default(),
            images,
            running: HashSet::new(),
            hyper_key: hyper_key::Preferences::default(),
            version: version.into(),
            clock: Box::new(clock),
            command_held: false,
            command_chorded: false,
            command_hold: None,
            sharing_file: false,
            hovered_row: None,
            dialog: None,
            volume_picker: None,
            window: window.window_handle(),
            _subscriptions: [typed, menu_typed, keys, resigned],
            emoji: crate::emoji::Picker::default(),
            page: None,
            page_closes_on_escape: false,
            page_focus: None,
        }
    }

    /// Shows a feature's own screen in place of the launcher's. The screen owns the keyboard
    /// until `close_page` or the next `present`; a dialog asked for meanwhile is drawn over it.
    pub fn show_page(&mut self, page: gpui_kit::AnyView, cx: &mut Context<Self>) {
        self.page = Some(page);
        self.page_closes_on_escape = false;
        self.uncover_page();
        cx.notify();
    }

    /// `show_page` for a screen that leaves Escape to the launcher: the key puts it away.
    pub fn show_page_closed_by_escape(&mut self, page: gpui_kit::AnyView, cx: &mut Context<Self>) {
        self.page = Some(page);
        self.page_closes_on_escape = true;
        self.uncover_page();
        cx.notify();
    }

    /// Puts a feature's screen away and gives the caret back to the search field.
    pub fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.take().is_some() {
            self.sync(window, cx);
            cx.notify();
        }
    }

    /// The launcher was hidden: it lets go of the page and every picture until it is shown
    /// again. `present` would drop the page then anyway.
    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        self.page_focus = None;
        self.images.clear(cx);
        self.clear_file_images(cx);
    }

    pub fn has_page(&self) -> bool {
        self.page.is_some()
    }

    /// False while the emoji picker, opened after the page, is drawn over it.
    pub fn page_on_top(&self) -> bool {
        self.page.is_some()
            && !self
                .emoji
                .session
                .as_ref()
                .is_some_and(|session| session.covers_page)
    }

    /// A page shown after the picker opened is drawn over it.
    fn uncover_page(&mut self) {
        if let Some(session) = self.emoji.session.as_mut() {
            session.covers_page = false;
        }
        self.page_focus = None;
    }

    /// Whether the feature screen on show is this one.
    pub fn shows_page(&self, page: gpui_kit::EntityId) -> bool {
        self.page
            .as_ref()
            .is_some_and(|shown| shown.entity_id() == page)
    }

    fn shows_compact_bar(&self) -> bool {
        self.page.is_none()
            && !self.emoji_is_open()
            && self.dialog.is_none()
            && self.palette.is_compact()
    }

    /// Height in points of the current launcher surface.
    pub fn panel_height(&self) -> f32 {
        if self.shows_compact_bar() {
            COMPACT_HEIGHT
        } else {
            PANEL.1
        }
    }

    pub fn set_file_icons(
        &mut self,
        icons: Entity<crate::file_search::FileIcons>,
        cx: &mut Context<Self>,
    ) {
        self._file_icons_changed = Some(cx.observe(&icons, |_, _, cx| cx.notify()));
        self.file_icons = Some(icons);
    }

    pub fn set_sharing_file(&mut self, sharing: bool) {
        self.sharing_file = sharing;
    }

    /// Releases transient search resources when the launcher hides.
    pub fn clear_file_images(&mut self, cx: &mut Context<Self>) {
        self.root_arguments = Default::default();
        if let Some(icons) = &self.file_icons {
            icons.update(cx, |icons, cx| icons.clear(cx));
        }
    }

    pub fn file_icons(&self) -> Option<Entity<crate::file_search::FileIcons>> {
        self.file_icons.clone()
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// For the app to load stores into and to replace the index after a scan.
    pub fn palette_mut(&mut self) -> &mut Palette {
        &mut self.palette
    }

    /// What a Settings page lists for `kind`, as indices into the index's entries.
    pub fn settings_items(&self, kind: Kind, query: &str) -> Vec<usize> {
        self.palette.settings_items(kind, query, (self.clock)())
    }

    pub fn set_running(&mut self, running: HashSet<String>, cx: &mut Context<Self>) {
        self.running = running;
        cx.notify();
    }

    pub fn set_hyper_key(&mut self, preferences: hyper_key::Preferences, cx: &mut Context<Self>) {
        self.hyper_key = preferences;
        cx.notify();
    }

    /// The keys of the entry's hot key, one string per cap: an application's, or the one the
    /// entry's feature reported.
    pub fn hotkey_caps(&self, entry: &Entry) -> Option<Vec<String>> {
        match self.palette.app_hotkeys.chord_of(entry) {
            Some(chord) => Some(self.hyper_key.keycaps(chord)),
            None => self.palette.hotkey_caps(entry).map(<[String]>::to_vec),
        }
    }

    /// The launcher was summoned: an empty field with the caret in it.
    pub fn present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_search(false, window, cx);
    }

    /// Reopens the launcher with the search it held when it closed.
    pub fn present_preserving_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_search(true, window, cx);
    }

    fn prepare_search(&mut self, preserve: bool, window: &mut Window, cx: &mut Context<Self>) {
        if preserve {
            self.palette.reopened();
        } else {
            self.palette.opened();
        }
        if self.emoji.session.take().is_some() {
            self.restore_launcher_search(window, cx);
        }
        self.page = None;
        self.page_focus = None;
        self.dialog = None;
        self.volume_picker = None;
        self.note_command_held(false, cx);
        self.hovered_row = None;
        if !preserve {
            self.root_arguments = Default::default();
        }
        self.sync(window, cx);
        if preserve {
            // Typing replaces the kept search (Tinycast/Palette/PaletteWindowController.swift:245-258).
            self.input
                .update(cx, |input, cx| input.select_all(window, cx));
        }
    }

    /// Shows a question or a failure over the list.
    pub fn ask(&mut self, dialog: Dialog, cx: &mut Context<Self>) {
        self.dialog = Some(dialog);
        self.volume_picker = None;
        cx.notify();
    }

    pub fn ask_volume(
        &mut self,
        volume: islandcast_core::display_sound::Fraction,
        images: crate::images::Images,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            Dialog {
                symbol: "speaker.wave.2",
                title: "Set Volume".to_owned(),
                message: "Choose the output volume.".to_owned(),
                confirm_title: Some("Set Volume".to_owned()),
                answer: Answer::Nothing,
            },
            cx,
        );
        self.volume_picker =
            Some(cx.new(|cx| crate::display_sound::VolumePicker::new(volume, images, cx)));
    }

    fn answer(&mut self, agreed: bool, cx: &mut Context<Self>) {
        if let Some(picker) = self.volume_picker.take() {
            self.dialog = None;
            let answer = if agreed {
                Answer::SetVolume(picker.read(cx).volume(cx))
            } else {
                Answer::CancelVolume
            };
            cx.emit(answer);
            cx.notify();
            return;
        }
        if let Some(dialog) = self.dialog.take()
            && agreed
        {
            cx.emit(dialog.answer);
        }
        cx.notify();
    }

    /// Makes the two fields agree with the rules' state and puts the caret where typing goes.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.emoji.session.as_ref().map_or_else(
            || self.palette.query().to_owned(),
            |session| session.query.clone(),
        );
        self.input.update(cx, |input, cx| {
            if input.value() != query.as_str() {
                input.set_value(query, window, cx);
            }
        });
        let menu_query = self
            .emoji_menu_text()
            .or_else(|| self.palette.menu_query())
            .map(str::to_owned);
        if menu_query.is_none() {
            self.applied_menu_selection = None;
            self.menu_scroll.set_offset(point(px(0.0), px(0.0)));
        }
        self.menu_input.update(cx, |input, cx| {
            let wanted = menu_query.clone().unwrap_or_default();
            if input.value() != wanted.as_str() {
                input.set_value(wanted, window, cx);
            }
        });
        let field = if menu_query.is_some() {
            &self.menu_input
        } else {
            &self.input
        };
        field.update(cx, |input, cx| input.focus(window, cx));
        if self.page_on_top()
            && let Some(focus) = self.page_focus.take()
        {
            focus.focus(window, cx);
        }
        if !self.emoji_is_open() {
            self.sync_root_arguments(window, cx);
        }
        cx.notify();
    }

    fn finish(&mut self, effects: Vec<Effect>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, input)) = self.invalid_choice_for_open(&effects, cx) {
            self.sync(window, cx);
            if self.root_arguments.selected.as_deref() == Some(id) {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            return;
        }
        let save = effects.iter().find_map(|effect| match effect {
            Effect::TextItem(id, ItemAction::Open) => {
                self.palette.confirm_quicklink_open(id, (self.clock)())
            }
            _ => None,
        });
        self.sync(window, cx);
        for effect in save.into_iter().chain(effects) {
            cx.emit(effect);
        }
    }

    fn keystroke(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        if window.window_handle() != self.window {
            return;
        }
        let stroke = &event.keystroke;
        if stroke.modifiers.platform {
            self.note_command_chord(cx);
        }
        // A key disarms hover until the pointer moves again (Tinycast/Palette/PalettePanel.swift:184-193).
        self.disarm_hover(cx);
        let only_command = gpui_kit::Modifiers {
            platform: true,
            ..Default::default()
        };
        if stroke.modifiers == only_command
            && stroke.key == "escape"
            && self.return_to_root(window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.dialog.is_some() {
            if let Some(picker) = &self.volume_picker
                && picker.update(cx, |picker, cx| picker.step(&stroke.key, window, cx))
            {
                cx.stop_propagation();
                return;
            }
            // The dialog owns the keyboard: Return agrees, Escape declines, nothing is typed.
            cx.stop_propagation();
            match stroke.key.as_str() {
                "enter" => self.answer(true, cx),
                "escape" => self.answer(false, cx),
                _ => {}
            }
            return;
        }
        // ⌘W hides from every screen (Tinycast/Palette/PaletteWindowController.swift:456-458).
        if stroke.modifiers == only_command && stroke.key == "w" {
            cx.stop_propagation();
            self.finish(vec![Effect::Hide], window, cx);
            return;
        }
        // A feature's own screen owns the keyboard; only a dialog over it comes first.
        if self.page_on_top() {
            let empty_search = stroke.modifiers == Default::default()
                && stroke.key == "backspace"
                && event
                    .context_stack
                    .iter()
                    .any(|context| context.contains(EMPTY_FEATURE_SEARCH));
            if empty_search {
                self.back_from_empty_search(window, cx);
            } else if self.page_closes_on_escape && stroke.key == "escape" {
                cx.stop_propagation();
                self.close_page(window, cx);
            }
            return;
        }
        if self.emoji_keystroke(stroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.emoji_is_open() && !self.palette.is_menu_open() {
            return;
        }
        if !self.palette.is_menu_open()
            && let Some(handled) = self.root_argument_key(stroke, window, cx)
        {
            if handled {
                cx.stop_propagation();
            }
            return;
        }
        // Marked text owns the arrows, ⌃N/⌃P/⌃F/⌃B included: an IME drives its candidate window
        // with them (Tinycast/Palette/PalettePanel.swift:95-108, RootPaletteView.swift:548-549).
        let only_control = gpui_kit::Modifiers {
            control: true,
            ..Default::default()
        };
        let arrow = matches!(stroke.key.as_str(), "down" | "up" | "left" | "right")
            || (stroke.modifiers == only_control
                && matches!(stroke.key.as_str(), "n" | "p" | "f" | "b"));
        if !self.palette.is_menu_open() && arrow && self.input.read(cx).is_composing() {
            return;
        }
        let key = match stroke.key.as_str() {
            "down" => Key::Down,
            "up" => Key::Up,
            "left" => Key::Left,
            "right" => Key::Right,
            "enter" => Key::Return,
            "escape" => Key::Escape,
            "tab" => Key::Tab,
            other => {
                let mut characters = other.chars();
                match (characters.next(), characters.next()) {
                    (Some(character), None) => Key::Character(character),
                    _ => return,
                }
            }
        };
        let modifiers = Modifiers {
            command: stroke.modifiers.platform,
            shift: stroke.modifiers.shift,
            option: stroke.modifiers.alt,
            control: stroke.modifiers.control,
        };
        let now = (self.clock)();
        let environment = Environment {
            now,
            running: &self.running,
            version: &self.version,
        };
        let outcome = self.palette.key(key, modifiers, environment);
        if outcome.handled {
            cx.stop_propagation();
            self.finish(outcome.effects, window, cx);
        }
    }

    fn return_to_root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(page) = &self.page {
            if page
                .clone()
                .downcast::<crate::text_items::TextItems>()
                .is_ok()
            {
                return false;
            }
            if let Ok(search) = page.clone().downcast::<crate::file_search::Screen>() {
                search.update(cx, |_, cx| cx.emit(crate::file_search::Request::Close));
            }
        }
        self.prepare_search(false, window, cx);
        true
    }

    fn back_from_empty_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &self.page else { return };
        if self.page_closes_on_escape
            || page.clone().downcast::<crate::clipboard::History>().is_ok()
        {
            cx.stop_propagation();
            self.close_page(window, cx);
        }
    }

    /// The search field is one line, so pasted line breaks become spaces rather than vanish
    /// (Tinycast/Palette/PaletteState.swift:124-128).
    fn paste_one_line(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.clone();
        if !input.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if !text.contains(['\n', '\r']) {
            return;
        }
        let line = text
            .split(['\n', '\r'])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        cx.stop_propagation();
        input.update(cx, |input, cx| input.replace(line, window, cx));
    }

    /// The pointer left `row`, so its shade goes with it.
    fn leave_row(&mut self, row: usize, hovered: bool, cx: &mut Context<Self>) {
        if !hovered && self.hovered_row == Some(row) {
            self.disarm_hover(cx);
        }
    }

    fn disarm_hover(&mut self, cx: &mut Context<Self>) {
        if self.hovered_row.take().is_some() {
            cx.notify();
        }
    }

    /// ⌘ reveals the favorites' digits only once held alone for a moment, so a chord such as
    /// ⌘K never flashes them (Tinycast/Palette/PaletteState.swift:157-158,192-214).
    fn note_command_held(&mut self, held: bool, cx: &mut Context<Self>) {
        self.command_hold = None;
        if !held {
            self.command_chorded = false;
            if std::mem::take(&mut self.command_held) {
                cx.notify();
            }
            return;
        }
        if self.command_held || self.command_chorded {
            return;
        }
        self.command_hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COMMAND_HOLD_DELAY).await;
            this.update(cx, |view, cx| {
                view.command_held = true;
                cx.notify();
            })
            .ok();
        }));
    }

    fn note_command_chord(&mut self, cx: &mut Context<Self>) {
        self.command_hold = None;
        self.command_chorded = true;
        if std::mem::take(&mut self.command_held) {
            cx.notify();
        }
    }

    /// Runs `act` on the rules with the current environment and applies what comes back.
    fn act(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Palette, Environment<'_>) -> Vec<Effect>,
    ) {
        let now = (self.clock)();
        let environment = Environment {
            now,
            running: &self.running,
            version: &self.version,
        };
        let effects = act(&mut self.palette, environment);
        self.finish(effects, window, cx);
    }
}

fn text(value: impl Into<SharedString>, size: f32, color: Hsla) -> gpui_kit::Div {
    div()
        .text_size(px(size))
        .line_height(px((size * 1.3).round()))
        .text_color(color)
        .whitespace_nowrap()
        .child(value.into())
}

/// One header layout for the screens inside the launcher.
pub(crate) fn page_header() -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(HEADER_ZONE))
        .pt(px(size::HEADER_PADDING))
        .px(px(size::HEADER_GUTTER))
        .gap(px(spacing::XL))
}

pub(crate) fn back_button(images: &mut Images, id: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .flex_none()
        .w(px(size::HEADER_ICON_SLOT))
        .h(px(size::HEADER_HEIGHT))
        .p_0()
        .tooltip("Back")
        .accessibility_label("Back")
        .child(images.symbol(
            "chevron.left",
            font::HEADER_ICON,
            Weight::Medium,
            theme::text_secondary(),
            size::HEADER_ICON_SLOT,
        ))
}

#[derive(gpui_kit::IntoElement)]
pub(crate) struct PageSearch {
    frame: Div,
    input: Entity<InputState>,
    field: Input,
    backspace_navigation: bool,
}

impl PageSearch {
    pub(crate) fn backspace_navigation(mut self, enabled: bool) -> Self {
        self.backspace_navigation = enabled;
        self
    }
}

impl Styled for PageSearch {
    fn style(&mut self) -> &mut StyleRefinement {
        self.frame.style()
    }
}

impl RenderOnce for PageSearch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let input = self.input.read(cx);
        self.frame
            .when(
                self.backspace_navigation && input.value().is_empty() && !input.is_composing(),
                |frame| frame.key_context(EMPTY_FEATURE_SEARCH),
            )
            .child(self.field)
    }
}

pub(crate) fn page_search(
    input: &Entity<InputState>,
    id: &'static str,
    label: &'static str,
) -> PageSearch {
    PageSearch {
        frame: div().flex().flex_1().min_w_0(),
        input: input.clone(),
        backspace_navigation: true,
        field: Input::new(input)
            .id(id)
            .aria_label(label)
            .appearance(false)
            .flex_1()
            .min_w_0()
            .h(px(size::HEADER_HEIGHT))
            .px(px(0.0))
            .text_size(px(font::SEARCH_FIELD)),
    }
}

/// Leave enough space for the text and caret before an inline header accessory.
pub(crate) fn accessory_query_width(value: &str, window: &Window) -> gpui_kit::Pixels {
    let style = window.text_style();
    let run = TextRun {
        len: value.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let width = window
        .text_system()
        .shape_line(
            value.to_owned().into(),
            px(font::SEARCH_FIELD),
            &[run],
            None,
        )
        .width;
    (width + px(10.0)).clamp(px(18.0), px(320.0))
}

/// A key drawn as an outlined cap.
pub(crate) fn key_cap(glyph: &str) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(size::KEY_CAP))
        .h(px(size::KEY_CAP))
        .px(px(spacing::XS))
        .rounded(px(radius::KEY_CAP))
        .border_1()
        .border_color(theme::border())
        .text_size(px(font::KEY_CAP))
        .text_color(theme::text_secondary())
        .child(
            div()
                .relative()
                .when(glyph == "↵", |glyph| glyph.top(px(1.0)))
                .child(SharedString::from(glyph.to_owned())),
        )
}

/// One cap per glyph, the way a menu row states its chord.
pub(crate) fn key_caps(chord: &str) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .gap(px(spacing::XXS))
        .children(chord.chars().map(|glyph| key_cap(&glyph.to_string())))
}

/// The control surface of the floating bar: glass in the source, a tinted fill here.
pub(crate) fn frosted(element: gpui_kit::Div) -> gpui_kit::Div {
    element
        .bg(theme::control_surface())
        .border_1()
        .border_color(theme::white(0.08))
}

/// An entry's icon, `side` points wide: an application's own, or a symbol on a tinted tile.
fn icon(images: &mut Images, entry: &Entry, side: f32) -> AnyElement {
    let (symbol, tint) = match entry.kind {
        Kind::Application => return images.file_icon(&entry.id, side),
        Kind::SystemAction => SystemAction::for_entry_id(&entry.id)
            .map_or(("questionmark", IconTint::Gray), |action| {
                (action.sf_symbol(), action.tint())
            }),
        Kind::Quicklink => (
            entry.symbol.as_deref().unwrap_or("link"),
            islandcast_core::IconTint::Blue,
        ),
        Kind::Snippet => ("text.quote", islandcast_core::IconTint::Brown),
        Kind::Command => Command::for_entry_id(if entry.id == "fallback:search-files" {
            Command::SearchFiles.id()
        } else {
            &entry.id
        })
        .map(|command| (command.sf_symbol(), command.tint()))
        .or_else(|| {
            islandcast_core::capture::Command::from_id(&entry.id).map(|command| command.icon())
        })
        .or_else(|| {
            islandcast_core::downloads_extras::commands::Builtin::for_entry(&entry.id)
                .map(|command| (command.symbol(), command.tint()))
        })
        .or_else(|| {
            // A script command is Tinycast's custom command, in the Commands page's tint.
            let tint = if entry.id.starts_with("downloads-extras:script:") {
                islandcast_core::settings::tab::Tab::ScriptCommands.tint()
            } else {
                IconTint::Cyan
            };
            entry.symbol.as_deref().map(|symbol| (symbol, tint))
        })
        .unwrap_or(("command", IconTint::Graphite)),
        Kind::WindowCommand => crate::window_management::launcher_icon(&entry.id),
    };
    images.row_tile(symbol, tint, side)
}

impl Launcher {
    fn entry_icon(&mut self, entry: &Entry, is_running: bool) -> AnyElement {
        let icon = icon(&mut self.images, entry, size::RESULT_ROW_ICON);
        div()
            .relative()
            .flex_none()
            .size(px(size::RESULT_ROW_ICON))
            .child(icon)
            .when(is_running, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(px(size::RESULT_ROW_ICON))
                        .left(px((size::RESULT_ROW_ICON - 3.0) / 2.0))
                        .size(px(3.0))
                        .rounded_full()
                        .bg(theme::text_secondary()),
                )
            })
            .into_any_element()
    }

    fn section_header(title: impl Into<SharedString>, is_first: bool, opacity: f32) -> AnyElement {
        let top = if is_first {
            spacing::XS
        } else {
            spacing::SECTION_SPACING
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(SECTION_TITLE_HEIGHT))
            .mt(px(top))
            .mb(px(spacing::SECTION_HEADER_BOTTOM))
            .px(px(spacing::MD))
            .opacity(opacity)
            .child(
                text(title, font::SECTION_HEADER, theme::text_secondary())
                    .font_weight(FontWeight::MEDIUM),
            )
            .into_any_element()
    }

    fn entry_row(
        &mut self,
        row: usize,
        entry: &Entry,
        slot: Option<char>,
        selected: bool,
        opacity: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_running = entry.kind == Kind::Application
            && entry.bundle_id.is_some()
            && self.running.contains(&entry.id);
        let icon = self.entry_icon(entry, is_running);
        let alias = self
            .palette
            .aliases
            .alias(entry.preference_key())
            .map(str::to_owned);
        let hovered = self.hovered_row == Some(row);
        let shortcut_caps = self
            .hotkey_caps(entry)
            .unwrap_or_else(|| entry.shortcut_keycaps.clone());
        let trailing = match slot.filter(|_| self.command_held) {
            Some(slot) => key_caps(&format!("⌘{slot}")).into_any_element(),
            None => text(
                entry.kind_label(),
                font::ROW_TRAILING,
                theme::text_secondary(),
            )
            .into_any_element(),
        };
        div()
            .id(SharedString::from(entry.id.clone()))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::LG))
            .h(px(ROW_HEIGHT))
            .px(px(spacing::MD))
            .rounded(px(radius::ROW))
            .opacity(opacity)
            .when(selected, |this| this.bg(theme::selection()))
            .when(!selected && hovered, |this| this.bg(theme::row_hover()))
            .child(icon)
            .child(
                text(entry.name.clone(), font::ROW_TITLE, theme::text_primary())
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .children(entry.subtitle.clone().map(|subtitle| {
                text(subtitle, font::ROW_TRAILING, theme::text_secondary())
                    .min_w_0()
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .text_ellipsis()
            }))
            .children(alias.map(|alias| {
                text(alias, font::ROW_TRAILING, theme::text_secondary())
                    .px(px(spacing::SM))
                    .py(px(spacing::XXS))
                    .rounded(px(radius::KEY_CAP))
                    .bg(theme::control_surface())
            }))
            .when(!shortcut_caps.is_empty(), |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(spacing::XXS))
                        .children(shortcut_caps.iter().map(|glyph| key_cap(glyph))),
                )
            })
            .child(div().flex_1().min_w(px(spacing::SM)))
            .child(div().flex_none().child(trailing))
            .on_mouse_move(cx.listener(move |view, _, _, cx| {
                // Hover is armed by movement, so a row appearing under a still pointer stays calm.
                if view.hovered_row != Some(row) {
                    view.hovered_row = Some(row);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                view.leave_row(row, *hovered, cx);
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.act(window, cx, |palette, environment| {
                    palette.click_row(row, environment)
                });
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, _, window, cx| {
                    view.act(window, cx, |palette, environment| {
                        palette.open_row_actions(row, environment);
                        Vec::new()
                    });
                }),
            )
            .into_any_element()
    }

    fn calc_card(
        &mut self,
        row: usize,
        result: &InlineAnswer,
        selected: bool,
        opacity: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let column = |value: String, weight: FontWeight, badge: Option<String>| {
            let dimmed = syntax::dimmed(&value).into_iter().map(|range| {
                let style = HighlightStyle {
                    color: Some(theme::text_tertiary()),
                    ..HighlightStyle::default()
                };
                (range, style)
            });
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(spacing::MD))
                .px(px(spacing::MD))
                .child(
                    div()
                        .max_w_full()
                        .overflow_hidden()
                        .text_size(px(font::CALC_RESULT))
                        .line_height(px((font::CALC_RESULT * 1.3).round()))
                        .text_color(theme::text_primary())
                        .font_weight(weight)
                        .whitespace_nowrap()
                        .child(StyledText::new(value).with_highlights(dimmed)),
                )
                .children(badge.map(|badge| {
                    text(badge, font::KEY_CAP, theme::text_secondary())
                        .px(px(spacing::SM))
                        .py(px(spacing::XXS))
                        .rounded(px(radius::KEY_CAP))
                        .bg(theme::control_surface())
                }))
        };
        let arrow = |images: &mut Images| {
            images.symbol(
                "arrow.right",
                font::CALC_ARROW,
                Weight::Semibold,
                theme::text_tertiary(),
                24.0,
            )
        };
        let content = match result {
            InlineAnswer::Swatch(swatch) => {
                let rgba = swatch.rgba();
                let badge = if rgba[3] == u8::MAX {
                    "Hex"
                } else {
                    "Hex with Alpha"
                };
                div()
                    .flex()
                    .items_center()
                    .child(column(
                        swatch.primary(),
                        FontWeight::MEDIUM,
                        Some(badge.to_owned()),
                    ))
                    .child(arrow(&mut self.images))
                    .child(
                        div().flex().flex_1().justify_center().child(
                            div()
                                .w(px(108.0))
                                .h(px(50.0))
                                .rounded(px(radius::CARD))
                                .bg(gpui_kit::rgba(u32::from_be_bytes(rgba))),
                        ),
                    )
            }
            InlineAnswer::Calculator(Calculation {
                value: Value::Answer { display, .. },
                expression,
                source_badge,
                target_badge,
                ..
            }) => div()
                .flex()
                .items_center()
                .child(column(
                    expression.clone(),
                    FontWeight::MEDIUM,
                    source_badge.clone(),
                ))
                .child(arrow(&mut self.images))
                .child(column(
                    display.clone(),
                    FontWeight::SEMIBOLD,
                    target_badge.clone(),
                )),
            InlineAnswer::Calculator(Calculation {
                value: Value::Error(message),
                ..
            }) => {
                let warning = self.images.symbol(
                    "exclamationmark.triangle",
                    font::ROW_TITLE,
                    Weight::Regular,
                    theme::text_secondary(),
                    20.0,
                );
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(spacing::MD))
                    .child(warning)
                    .child(text(
                        message.clone(),
                        font::ROW_TITLE,
                        theme::text_secondary(),
                    ))
            }
        };
        let hovered = self.hovered_row == Some(row);
        div()
            .id("calc-card")
            .flex_none()
            .h(px(CARD_HEIGHT))
            .mb(px(spacing::XS))
            .rounded(px(radius::CARD))
            .opacity(opacity)
            .bg(theme::card_fill())
            .child(
                content
                    .size_full()
                    .px(px(spacing::XL))
                    .rounded(px(radius::CARD))
                    .when(selected, |this| this.bg(theme::selection()))
                    .when(!selected && hovered, |this| this.bg(theme::row_hover())),
            )
            .on_mouse_move(cx.listener(move |view, _, _, cx| {
                if view.hovered_row != Some(row) {
                    view.hovered_row = Some(row);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                view.leave_row(row, *hovered, cx);
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.act(window, cx, |palette, environment| {
                    palette.click_row(row, environment)
                });
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, _, window, cx| {
                    view.act(window, cx, |palette, environment| {
                        palette.open_row_actions(row, environment);
                        Vec::new()
                    });
                }),
            )
            .into_any_element()
    }

    fn empty_state(&mut self) -> AnyElement {
        let glass = self.images.symbol(
            "magnifyingglass",
            font::EMPTY_ICON,
            Weight::Regular,
            theme::text_tertiary(),
            34.0,
        );
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(HEADER_ZONE))
            .bottom(px(size::BOTTOM_BAR_HEIGHT))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(spacing::MD))
            .child(glass)
            .child(text(
                "No apps found",
                font::ROW_TITLE,
                theme::text_secondary(),
            ))
            .into_any_element()
    }

    /// Lays the list out by hand: every height is known, so the fade and the scroll need no
    /// measuring.
    fn list(&mut self, screen: &Screen, selection: usize, cx: &mut Context<Self>) -> AnyElement {
        let items = screen.list();
        if items.is_empty() {
            return self.empty_state();
        }
        // Where each item starts, and the selected row's span, for the scroll and the fade.
        let mut tops = Vec::with_capacity(items.len());
        let mut cursor = HEADER_ZONE + LIST_TOP_PADDING;
        let mut selected_span = None;
        for item in items {
            let (before, height, after, row) = match item {
                ListItem::Header { is_first, .. } => {
                    let top = if *is_first {
                        spacing::XS
                    } else {
                        spacing::SECTION_SPACING
                    };
                    (
                        top,
                        SECTION_TITLE_HEIGHT,
                        spacing::SECTION_HEADER_BOTTOM,
                        None,
                    )
                }
                ListItem::Card { row } => (0.0, CARD_HEIGHT, spacing::XS, Some(*row)),
                ListItem::Entry { row, .. }
                | ListItem::File { row, .. }
                | ListItem::FileFallback { row } => (0.0, ROW_HEIGHT, 0.0, Some(*row)),
            };
            cursor += before;
            tops.push((cursor, height));
            if row == Some(selection) {
                selected_span = Some((cursor, cursor + height));
            }
            cursor += height + after;
        }
        let content_height = cursor + LIST_BOTTOM_PADDING + size::BOTTOM_BAR_HEIGHT;
        let max_scroll = (content_height - PANEL.1).max(0.0);

        let intent = self.palette.scroll();
        if self.applied_scroll != Some(intent.token) {
            self.applied_scroll = Some(intent.token);
            let current = -f32::from(self.scroll.offset().y);
            let band = PANEL.1 - HEADER_ZONE - size::BOTTOM_BAR_HEIGHT;
            let target = match (intent.kind, selected_span) {
                (ScrollKind::Top, _) | (_, None) => 0.0,
                // The first row brings its section header with it.
                (ScrollKind::Follow, Some(_)) if selection == 0 => 0.0,
                (ScrollKind::Follow, Some((top, bottom))) => {
                    let row_top = f64::from(top - current - HEADER_ZONE);
                    let row_bottom = f64::from(bottom - current - HEADER_ZONE);
                    match reveal::edge(row_top, row_bottom, f64::from(band)) {
                        Some(Edge::Top) => top - HEADER_ZONE,
                        Some(Edge::Bottom) => bottom - HEADER_ZONE - band,
                        None => current,
                    }
                }
                (ScrollKind::Center, Some((top, bottom))) => {
                    (top + bottom) / 2.0 - HEADER_ZONE - band / 2.0
                }
            };
            self.scroll
                .set_offset(point(px(0.0), px(-target.clamp(0.0, max_scroll))));
        }

        let scrolled = (-f32::from(self.scroll.offset().y)).clamp(0.0, max_scroll);
        let dissolve = EdgeDissolve {
            height: f64::from(PANEL.1),
            top_fade: f64::from(HEADER_ZONE + size::TOP_FADE_OVERSHOOT),
            bottom_fade: f64::from(size::BOTTOM_BAR_HEIGHT + size::BOTTOM_FADE_OVERSHOOT),
            top_distance: f64::from(scrolled),
            bottom_distance: f64::from(max_scroll - scrolled),
            can_scroll: max_scroll > 0.0,
        };
        let mut children = Vec::with_capacity(items.len());
        for (item, (top, height)) in items.iter().zip(tops) {
            let middle = f64::from(top + height / 2.0 - scrolled);
            // Far outside the window nothing is seen; skip the picture work for those rows.
            if !(-60.0..=f64::from(PANEL.1) + 60.0).contains(&middle) {
                let (before, after) = match item {
                    ListItem::Header { is_first, .. } => (
                        if *is_first {
                            spacing::XS
                        } else {
                            spacing::SECTION_SPACING
                        },
                        spacing::SECTION_HEADER_BOTTOM,
                    ),
                    ListItem::Card { .. } => (0.0, spacing::XS),
                    ListItem::Entry { .. }
                    | ListItem::File { .. }
                    | ListItem::FileFallback { .. } => (0.0, 0.0),
                };
                children.push(
                    div()
                        .flex_none()
                        .h(px(before + height + after))
                        .into_any_element(),
                );
                continue;
            }
            let opacity = dissolve.opacity(middle) as f32;
            children.push(match item {
                ListItem::Header { title, is_first } => {
                    let title = if *title == "Use with…" {
                        let query: Vec<_> = self.palette.query().chars().collect();
                        let shown: String = if query.len() > 72 {
                            query[..36]
                                .iter()
                                .chain(std::iter::once(&'…'))
                                .chain(&query[query.len() - 35..])
                                .collect()
                        } else {
                            query.into_iter().collect()
                        };
                        format!("Use “{shown}” with…")
                    } else {
                        (*title).to_owned()
                    };
                    Self::section_header(title, *is_first, opacity)
                }
                ListItem::Card { row } => match screen.answer() {
                    Some(result) => {
                        let localized;
                        let result = match result {
                            InlineAnswer::Calculator(calculation) => {
                                localized = InlineAnswer::Calculator(
                                    calculation.localized(self.palette.number_format()),
                                );
                                &localized
                            }
                            InlineAnswer::Swatch(_) => result,
                        };
                        self.calc_card(*row, result, *row == selection, opacity, cx)
                    }
                    None => div().into_any_element(),
                },
                ListItem::File { row, file, slot } => {
                    let hit = screen.file(*file);
                    let press_hit = hit.clone();
                    let drag_hit = hit.clone();
                    let row = *row;
                    crate::file_search::file_row(
                        crate::file_search::file_icon(self.file_icons.as_ref(), &hit.path, cx),
                        hit,
                        crate::file_search::RowStyle::Launcher(slot.filter(|_| self.command_held)),
                        row == selection,
                    )
                    .opacity(opacity)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, event: &gpui_kit::MouseDownEvent, _, _| {
                            view.file_drag.press(&press_hit, event.position);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |view, event, _, cx| {
                        if view.file_drag.moved(&drag_hit, event) {
                            cx.emit(Effect::DragFile(drag_hit.clone()));
                        }
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.act(window, cx, |palette, environment| {
                            palette.click_row(row, environment)
                        });
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, _, window, cx| {
                            view.act(window, cx, |palette, environment| {
                                palette.open_row_actions(row, environment);
                                Vec::new()
                            });
                        }),
                    )
                    .into_any_element()
                }
                ListItem::FileFallback { row } => {
                    let command = Command::SearchFiles;
                    let fallback =
                        Entry::new("fallback:search-files", command.name(), Kind::Command);
                    self.entry_row(*row, &fallback, None, *row == selection, opacity, cx)
                }
                ListItem::Entry { row, entry, slot } => {
                    // Only the rows in view are copied, not the whole index.
                    let entry = self.palette.index.entries()[*entry].clone();
                    self.entry_row(*row, &entry, *slot, *row == selection, opacity, cx)
                }
            });
        }
        div()
            .id("launcher-list")
            .absolute()
            .left_0()
            .right_0()
            .top(px(HEADER_ZONE))
            .bottom(px(size::BOTTOM_BAR_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|view, _, _, cx| {
                view.disarm_hover(cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(spacing::MD))
                    .pt(px(LIST_TOP_PADDING))
                    .pb(px(LIST_BOTTOM_PADDING))
                    .children(children),
            )
            .into_any_element()
    }

    fn header(&mut self, compact: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let glass = self.images.symbol(
            "magnifyingglass",
            font::HEADER_ICON,
            Weight::Medium,
            theme::text_secondary(),
            size::HEADER_ICON_SLOT,
        );
        let arguments = (!compact).then(|| self.argument_strip()).flatten();
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(if compact { COMPACT_HEIGHT } else { HEADER_ZONE }))
            .when(!compact, |bar| bar.pt(px(size::HEADER_PADDING)))
            .flex()
            .items_center()
            .px(px(size::HEADER_GUTTER))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(spacing::XL))
                    .capture_action(cx.listener(Self::paste_one_line))
                    .child(glass)
                    .child(
                        page_search(
                            &self.input,
                            "launcher-search",
                            "Search for apps and commands",
                        )
                        .when(arguments.is_some(), |field| {
                            field
                                .flex_none()
                                .w(accessory_query_width(self.palette.query(), window))
                        }),
                    )
                    .children(arguments),
            )
            .into_any_element()
    }

    fn bottom_bar(
        &mut self,
        screen: &Screen,
        selection: usize,
        has_actions: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bar_button =
            |id: &'static str, label: &'static str, color: Hsla, caps: gpui_kit::Div| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(spacing::SM))
                    .h(px(size::BAR_BUTTON_HEIGHT))
                    .px(px(spacing::MD))
                    .rounded_full()
                    .hover(|this| this.bg(theme::row_hover()))
                    .child(text(label, font::BAR, color).font_weight(FontWeight::MEDIUM))
                    .child(caps)
            };
        let shows_group = !screen.rows().is_empty() && screen.has_primary_action(selection);
        let group = shows_group.then(|| {
            let title = screen.primary_action_title(&self.palette.index, selection);
            frosted(div())
                .flex()
                .items_center()
                .gap(px(spacing::XXS))
                .p(px(spacing::XS))
                .rounded_full()
                .child(
                    bar_button(
                        "launcher-primary",
                        title,
                        theme::text_primary(),
                        key_caps("↵"),
                    )
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.activate_or_focus_missing(window, cx);
                    })),
                )
                .when(has_actions, |this| {
                    this.child(
                        bar_button(
                            "launcher-actions",
                            "Actions",
                            theme::text_secondary(),
                            key_caps("⌘K"),
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.act(window, cx, |palette, environment| {
                                palette.toggle_actions(environment);
                                Vec::new()
                            });
                        })),
                    )
                })
        });
        let group = if self.emoji_is_open() {
            self.emoji_primary(cx)
        } else {
            group.map(IntoElement::into_any_element)
        };
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(size::BOTTOM_BAR_HEIGHT))
            .flex()
            .items_center()
            .justify_end()
            .px(px(spacing::MD))
            .children(group)
            .into_any_element()
    }

    fn menu_row(
        &mut self,
        row: usize,
        item: &MenuItem,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let color = if item.is_destructive {
            theme::destructive()
        } else {
            theme::text_primary()
        };
        let symbol_color = if item.is_destructive {
            theme::destructive()
        } else {
            theme::menu_symbol()
        };
        let symbol = self.images.symbol(
            item.symbol,
            font::MENU_SYMBOL,
            Weight::Medium,
            symbol_color,
            size::MENU_ICON,
        );
        div()
            .id(("launcher-menu-row", row))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::MD))
            .h(px(size::MENU_ROW_HEIGHT))
            .px(px(spacing::MD))
            .rounded(px(radius::MENU_ROW))
            .when(selected, |this| this.bg(theme::menu_hover()))
            .when(!item.is_selectable(), |this| this.opacity(0.45))
            .child(symbol)
            .child(text(item.title.clone(), font::MENU_ROW, color))
            .child(div().flex_1().min_w(px(spacing::SM)))
            .children(item.shortcut.map(key_caps))
            .on_mouse_move(cx.listener(move |view, _, _, cx| {
                view.palette.hover_menu_row(row);
                cx.notify();
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.act(window, cx, |palette, environment| {
                    palette.activate_menu_item(row, environment)
                });
            }))
            .into_any_element()
    }

    /// The open menu, attached to the corner of the bar it opened from.
    fn menu(&mut self, menu: &MenuView, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let inset = menu::LIST_INSET as f32;
        let hairline = 1.0 / window.scale_factor();
        let (content_height, viewport) = menu.content.list_extent(f64::from(hairline));
        let mut row_top = menu.content.header_extent() as f32;
        let mut selected_top = 0.0;
        let mut rows = Vec::new();
        if let Some(header) = &menu.content.header {
            rows.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(size::MENU_SECTION_HEADER))
                    .px(px(spacing::LG))
                    .mt(px(spacing::XS))
                    .mb(px(spacing::XXS + size::MENU_ROW_SPACING))
                    .child(
                        text(
                            header.clone(),
                            font::SECTION_HEADER,
                            theme::text_secondary(),
                        )
                        .font_weight(FontWeight::MEDIUM),
                    )
                    .into_any_element(),
            );
        }
        if menu.content.items.is_empty() {
            rows.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .h(px(size::MENU_ROW_HEIGHT))
                    .child(text("No Results", font::MENU_ROW, theme::text_tertiary()))
                    .into_any_element(),
            );
        }
        for (row, item) in menu.content.items.iter().enumerate() {
            if row > 0 {
                row_top += if item.starts_section {
                    2.0 * inset + hairline
                } else {
                    size::MENU_ROW_SPACING
                };
                rows.push(if item.starts_section {
                    div()
                        .flex_none()
                        .h(px(hairline))
                        .mx(px(spacing::MD))
                        .my(px(spacing::MD))
                        .bg(theme::separator())
                        .into_any_element()
                } else {
                    div()
                        .flex_none()
                        .h(px(size::MENU_ROW_SPACING))
                        .into_any_element()
                });
            }
            if row == menu.selection && row > 0 {
                selected_top = row_top;
            }
            row_top += size::MENU_ROW_HEIGHT;
            rows.push(self.menu_row(row, item, row == menu.selection, cx));
        }
        if self.applied_menu_selection != Some(menu.selection) {
            self.applied_menu_selection = Some(menu.selection);
            let current = -f32::from(self.menu_scroll.offset().y);
            let bottom = row_top.min(selected_top + size::MENU_ROW_HEIGHT);
            let viewport = viewport as f32;
            let target = current.max(bottom - viewport).min(selected_top);
            let max_scroll = (content_height as f32 - viewport).max(0.0);
            self.menu_scroll
                .set_offset(point(px(0.0), px(-target.clamp(0.0, max_scroll))));
        }
        let list_height = if menu.content.items.is_empty() {
            menu.content.header_extent() as f32 + size::MENU_ROW_HEIGHT
        } else {
            viewport as f32
        };
        let attached = px(size::MENU_BUTTON / 2.0);
        let free = px(radius::MENU_PANEL);
        let surface = div()
            .id("launcher-menu")
            .occlude()
            .absolute()
            .bottom(px((size::BOTTOM_BAR_HEIGHT - size::MENU_BUTTON) / 2.0))
            .w(px(size::ACTION_MENU_WIDTH))
            .flex()
            .flex_col()
            .rounded(free)
            .bg(theme::menu_surface())
            .border_1()
            .border_color(theme::white(0.12))
            .shadow_lg()
            .right(px(spacing::MD))
            .rounded_br(attached);
        surface
            .child(
                div()
                    .id("launcher-menu-rows")
                    .flex()
                    .flex_col()
                    .h(px(list_height + inset * 2.0))
                    .px(px(inset))
                    .py(px(inset))
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
                    .children(rows),
            )
            .child(div().flex_none().h(px(hairline)).bg(theme::separator()))
            .child(
                Input::new(&self.menu_input)
                    .id("launcher-menu-search")
                    .aria_label("Search for actions")
                    .appearance(false)
                    .h(px(size::MENU_ROW_HEIGHT + spacing::XXS))
                    .px(px(18.0))
                    .text_size(px(font::MENU_ROW)),
            )
            .into_any_element()
    }
}

impl Launcher {
    fn dialog(&mut self, dialog: &Dialog, cx: &mut Context<Self>) -> AnyElement {
        let symbol = self.images.symbol(
            dialog.symbol,
            28.0,
            Weight::Medium,
            theme::text_secondary(),
            40.0,
        );
        let cancel_title = if dialog.confirm_title.is_some() {
            "Cancel"
        } else {
            "OK"
        };
        div()
            .id("launcher-dialog-dimming")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            // gpui cuts children off at a rectangle, so the dimming rounds its own corners.
            .rounded(px(radius::PANEL - size::HAIRLINE))
            .bg(theme::black(0.34))
            .child(
                div()
                    .id("launcher-dialog")
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(spacing::MD))
                    .w(px(290.0))
                    .p(px(18.0))
                    .rounded(px(20.0))
                    .bg(theme::menu_surface())
                    .border_1()
                    .border_color(theme::white(0.12))
                    .shadow_lg()
                    .child(symbol)
                    .child(
                        text(dialog.title.clone(), font::ROW_TITLE, theme::text_primary())
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_normal()
                            .text_center(),
                    )
                    .child(
                        text(
                            dialog.message.clone(),
                            font::ROW_TRAILING,
                            theme::text_secondary(),
                        )
                        .whitespace_normal()
                        .text_center(),
                    )
                    .children(
                        self.volume_picker
                            .clone()
                            .map(|picker| div().w_full().child(picker)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(spacing::MD))
                            .pt(px(spacing::MD))
                            .child(
                                Button::new("launcher-dialog-cancel")
                                    .label(cancel_title)
                                    .on_click(cx.listener(|view, _, _, cx| view.answer(false, cx))),
                            )
                            .children(dialog.confirm_title.clone().map(|title| {
                                Button::new("launcher-dialog-confirm")
                                    .primary()
                                    .label(title)
                                    .on_click(cx.listener(|view, _, _, cx| view.answer(true, cx)))
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(page) = self.page.clone().filter(|_| self.page_on_top()) {
            return div()
                .id("launcher")
                .relative()
                .w(px(PANEL.0))
                .h(px(PANEL.1))
                .text_color(theme::text_primary())
                .child(page)
                .children(self.dialog.clone().map(|dialog| self.dialog(&dialog, cx)))
                .into_any_element();
        }
        if self.shows_compact_bar() {
            return div()
                .id("launcher")
                .relative()
                .w(px(PANEL.0))
                .h(px(COMPACT_HEIGHT))
                .text_color(theme::text_primary())
                .child(self.header(true, window, cx))
                .into_any_element();
        }
        let environment = Environment {
            now: (self.clock)(),
            running: &self.running,
            version: &self.version,
        };
        let screen = self.palette.screen(environment);
        let selection = self.palette.selection(&screen);
        let has_actions = self.palette.has_actions(&screen);
        let menu = self.palette.menu(environment);
        if menu.is_none() && self.palette.is_menu_open() {
            self.palette.close_menu();
            self.sync(window, cx);
        }

        let list = self
            .emoji_list(cx)
            .unwrap_or_else(|| self.list(&screen, selection, cx));
        let header = self
            .emoji_header(cx)
            .unwrap_or_else(|| self.header(false, window, cx));
        let bar = self.bottom_bar(&screen, selection, has_actions, cx);
        let menu = self
            .emoji_menu(window, cx)
            .or_else(|| menu.map(|menu| self.menu(&menu, window, cx)));
        let dismissal = menu.is_some().then(|| menu_dismissal(cx));
        let dialog = self.dialog.clone().map(|dialog| self.dialog(&dialog, cx));
        div()
            .id("launcher")
            .relative()
            .w(px(PANEL.0))
            .h(px(PANEL.1))
            .text_color(theme::text_primary())
            .on_modifiers_changed(cx.listener(
                |view, event: &gpui_kit::ModifiersChangedEvent, _, cx| {
                    view.note_command_held(event.modifiers.platform, cx);
                },
            ))
            .child(list)
            .child(header)
            .child(bar)
            .children(dismissal)
            .children(menu)
            .children(dialog)
            .into_any_element()
    }
}

/// Covers the launcher under an open menu: a click outside the menu only closes it, as
/// Tinycast's panel consumes that whole gesture (Tinycast/Palette/PalettePanel.swift:240-256).
fn menu_dismissal(cx: &mut Context<Launcher>) -> AnyElement {
    let dismiss = |view: &mut Launcher,
                   _: &gpui_kit::MouseDownEvent,
                   window: &mut Window,
                   cx: &mut Context<Launcher>| {
        view.palette.close_menu();
        view.close_emoji_menu();
        view.sync(window, cx);
    };
    div()
        .id("launcher-menu-dismissal")
        .occlude()
        .absolute()
        .inset_0()
        .on_mouse_down(MouseButton::Left, cx.listener(dismiss))
        .on_mouse_down(MouseButton::Right, cx.listener(dismiss))
        .into_any_element()
}
