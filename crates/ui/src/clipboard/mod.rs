// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/UI/{ClipboardScreen,ClipboardView,ClipboardFilterButton,ColorPreview,
// ClipboardEditField,FilePreviewStage}.swift, Tinycast/Palette/{RootPaletteView,PaletteScreen,
// EmptyResults}.swift and Tinycast/DesignSystem/{PopoverMenu,BarButton}.swift.
//
// Changed in the port: the screen is one gpui view shown in the launcher's window. Its menus and
// dialogs are drawn inside that window. A file row shows its Finder icon where the source asks
// Quick Look for a thumbnail, and a movie or a sound shows a still where the source has a player.

//! The History screen: the search field, the list, the preview and the menus.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use gpui_kit::base::SelectableText;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::{
    AnyElement, AnyWindowHandle, AppContext, Context, Entity, EventEmitter, FontWeight, Hsla,
    Image, ImageFormat, KeystrokeEvent, MouseButton, ObjectFit, RenderImage, Rgba, ScrollHandle,
    SharedString, Subscription, SvgRenderer, Window, div, img, point, prelude::*, px,
};
use islandcast_core::IconTint;
use islandcast_core::clipboard::{
    Action, Calendar, Chord, Content, DELETE_ALL_CONFIRM, DELETE_ALL_MESSAGE, DELETE_ALL_TITLE,
    Details, Entry, EntryId, EscapeAction, FILTER_MENU_WIDTH, FileKind, Key, LIST_WIDTH, ListRow,
    MenuRow, Modifiers, PLACEHOLDER, PasteAction, ReturnKey, SWATCH, TypeFilter, actions,
    filter_rows, info_rows, list_rows, matching, menu_header, offers_copy_text, row_title,
};

use crate::images::{Images, Weight, release};
use crate::launcher::{back_button, page_header, page_search};
use crate::theme::{self, font, radius, size, spacing};

pub mod notice;

#[cfg(test)]
mod tests;

/// The launcher panel's size, which this screen fills.
const PANEL: (f32, f32) = (750.0, 475.0);
const HEADER_ZONE: f32 = size::HEADER_PADDING + size::HEADER_HEIGHT;
const BODY_HEIGHT: f32 = PANEL.1 - HEADER_ZONE - size::BOTTOM_BAR_HEIGHT;
const SECTION_TITLE_HEIGHT: f32 = 14.0;
const ROW_HEIGHT: f32 = size::RESULT_ROW_ICON + spacing::SM * 2.0;
const PREVIEW_PADDING: f32 = 12.0;
/// `Theme.Size.dialogTextHeight`.
const EDIT_HEIGHT: f32 = 180.0;
const PREVIEW_FONT: f32 = 11.0;
const INFO_FONT: f32 = 12.0;
const STAGE_GLYPH: f32 = 34.0;
/// The row pictures kept while the screen shows, `ImageThumbnail`'s row budget in the source.
const ROW_PICTURE_BYTES: usize = 8 * 1024 * 1024;

/// Decodes a picture for the screen. Run it off the main thread: the screen is handed pixels
/// it owns, so it can let go of them, which gpui's image cache never does by itself.
pub fn decode(png: Vec<u8>, renderer: SvgRenderer) -> Option<Arc<RenderImage>> {
    Image::from_bytes(ImageFormat::Png, png)
        .to_image_data(renderer)
        .ok()
}

/// What the screen asks of the app; the view itself never reads or writes the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// The query or the type filter changed: the entries that match are wanted.
    Search {
        query: String,
        filter: TypeFilter,
    },
    /// The selection landed on this entry: its details and its preview are wanted.
    Inspect(EntryId),
    /// These image rows came into view without a picture.
    Thumbnails(Vec<EntryId>),
    Run {
        id: EntryId,
        action: Action,
    },
    /// Delete All Entries was confirmed.
    DeleteAll,
    /// An edit was saved.
    Edit {
        id: EntryId,
        text: String,
    },
    /// Escape with nothing left to clear.
    Leave,
}

/// What the app tells the screen when it opens it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Presented {
    pub default_action: PasteAction,
    /// The application a paste goes into, for the titles that name it.
    pub target: Option<String>,
}

/// What the preview shows about the selected entry beyond its content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inspection {
    pub details: Details,
    /// The source app's icon, from [`decode`]; the screen gives it back when it goes.
    pub source_icon: Option<Arc<RenderImage>>,
    /// A referenced file that is no longer where it was copied from.
    pub is_missing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuKind {
    Actions,
    Filter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialog {
    DeleteAll,
    Edit(EntryId),
}

/// The History screen's retained state. The app owns the history and pushes what is shown.
pub struct History {
    input: Entity<InputState>,
    menu_input: Entity<InputState>,
    edit_input: Entity<TextareaState>,
    entries: Vec<Entry>,
    rows: Vec<ListRow>,
    landing: Option<EntryId>,
    filter: TypeFilter,
    selected: Option<EntryId>,
    presented: Presented,
    inspection: Option<(EntryId, Inspection)>,
    preview: Option<(EntryId, Arc<RenderImage>)>,
    /// The selected text as the preview draws it, made once rather than on every frame.
    preview_text: Option<(EntryId, SharedString)>,
    thumbnails: HashMap<EntryId, Arc<RenderImage>>,
    asked: HashSet<EntryId>,
    /// The image rows the last frame drew, whose pictures stay when the budget is spent.
    drawn: HashSet<EntryId>,
    /// A new query or filter was asked for: its results land afresh instead of keeping the
    /// highlight where it was.
    relands: bool,
    /// The open menu's rows, scrolled to keep the keyboard's highlight in view.
    menu_scroll: ScrollHandle,
    menu: Option<(MenuKind, usize)>,
    dialog: Option<Dialog>,
    scroll: ScrollHandle,
    /// The next frame brings the selected row into view.
    follows: bool,
    /// ⌘ is down, so pins show their digit.
    command_held: bool,
    hovered: Option<EntryId>,
    /// Whether the screen is the one shown, so the keys are its own.
    is_shown: bool,
    images: Images,
    file_kind: Box<dyn Fn(&Path) -> FileKind>,
    window: AnyWindowHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<Request> for History {}

impl History {
    /// `file_kind` names what a referenced path is, by its extension.
    pub fn new(
        images: Images,
        file_kind: impl Fn(&Path) -> FileKind + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        let menu_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search for actions…"));
        let edit_input = cx.new(|cx| TextareaState::new(window, cx));
        let typed = cx.subscribe(&input, |view, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                view.search(cx);
            }
        });
        let menu_typed = cx.subscribe(&menu_input, |view, _, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some((kind, _)) = view.menu
            {
                // The highlight goes to the best match, wherever it sits in the menu.
                let (_, best) = view.menu_matches(kind, cx);
                view.menu = Some((kind, best));
                view.reveal_menu_row(kind, best);
                cx.notify();
            }
        });
        let this = cx.weak_entity();
        // Before the field's own bindings: the list owns the arrows, Return and Escape.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            this.update(cx, |view, cx| view.keystroke(event, window, cx))
                .ok();
        });
        Self {
            input,
            menu_input,
            edit_input,
            entries: Vec::new(),
            rows: Vec::new(),
            landing: None,
            filter: TypeFilter::All,
            selected: None,
            presented: Presented::default(),
            inspection: None,
            preview: None,
            preview_text: None,
            thumbnails: HashMap::new(),
            asked: HashSet::new(),
            drawn: HashSet::new(),
            relands: false,
            menu_scroll: ScrollHandle::new(),
            menu: None,
            dialog: None,
            scroll: ScrollHandle::new(),
            follows: false,
            command_held: false,
            hovered: None,
            is_shown: false,
            images,
            file_kind: Box::new(file_kind),
            window: window.window_handle(),
            _subscriptions: [typed, menu_typed, keys],
        }
    }

    /// The screen was opened: an empty field with the caret in it, and every type.
    pub fn present(&mut self, presented: Presented, window: &mut Window, cx: &mut Context<Self>) {
        self.presented = presented;
        self.is_shown = true;
        self.filter = TypeFilter::All;
        self.selected = None;
        self.landing = None;
        self.menu = None;
        self.dialog = None;
        self.command_held = false;
        self.hovered = None;
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.search(cx);
    }

    /// The screen was put away: its keys go back to whatever is shown now, and it lets go of the
    /// entries and pictures it held until it is opened again.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.is_shown = false;
        self.menu = None;
        self.dialog = None;
        self.entries = Vec::new();
        self.rows = Vec::new();
        self.landing = None;
        self.drop_inspection(cx);
        self.preview_text = None;
        self.asked = HashSet::new();
        self.drawn = HashSet::new();
        for (_, picture) in std::mem::take(&mut self.thumbnails) {
            release(picture, cx);
        }
        if let Some((_, picture)) = self.preview.take() {
            release(picture, cx);
        }
        self.images.clear(cx);
        cx.notify();
    }

    fn drop_inspection(&mut self, cx: &mut gpui_kit::App) {
        if let Some(icon) = self
            .inspection
            .take()
            .and_then(|(_, shown)| shown.source_icon)
        {
            release(icon, cx);
        }
    }

    /// Whether the screen is the one on show, and so takes the keys.
    pub fn is_shown(&self) -> bool {
        self.is_shown
    }

    pub fn query(&self, cx: &gpui_kit::App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn filter(&self) -> TypeFilter {
        self.filter
    }

    pub fn selected(&self) -> Option<EntryId> {
        self.selected
    }

    /// Shows the entries a search found. The highlight stays on its entry while that is still
    /// listed, follows the newest copy while nothing is typed, and otherwise keeps its place.
    pub fn set_results(
        &mut self,
        entries: Vec<Entry>,
        landing: Option<EntryId>,
        calendar: Calendar,
        cx: &mut Context<Self>,
    ) {
        let place = self.selected_index().filter(|_| !self.relands);
        if std::mem::take(&mut self.relands) {
            self.selected = None;
        }
        let moved = self.landing.is_some() && self.landing != landing;
        self.rows = list_rows(&entries, calendar);
        self.entries = entries;
        self.landing = landing;
        self.preview_text = None;
        let listed = |id: &EntryId| self.entries.iter().any(|entry| entry.id == *id);
        let follows_newest = moved && self.input.read(cx).value().trim().is_empty();
        let kept = self.selected.filter(|id| !follows_newest && listed(id));
        let wanted = kept
            .or_else(|| {
                // A deleted row hands the highlight to the one that took its place.
                place
                    .filter(|_| self.selected.is_some() && !follows_newest)
                    .and_then(|index| {
                        let last = self.entries.len().checked_sub(1)?;
                        Some(self.entries[index.min(last)].id)
                    })
            })
            .or(landing.filter(listed))
            .or_else(|| self.entries.first().map(|entry| entry.id));
        let live: HashSet<EntryId> = self.entries.iter().map(|entry| entry.id).collect();
        for id in self.thumbnails.keys().copied().collect::<Vec<_>>() {
            if !live.contains(&id)
                && let Some(picture) = self.thumbnails.remove(&id)
            {
                release(picture, cx);
            }
        }
        self.asked.retain(|id| live.contains(id));
        if wanted == self.selected {
            // The entry itself may have changed: an edit, a pin.
            if let Some(id) = wanted {
                cx.emit(Request::Inspect(id));
            }
            self.follows = true;
            cx.notify();
        } else {
            self.select(wanted, cx);
        }
    }

    /// Moves the highlight to an entry the app changed, as after an edit.
    pub fn reveal(&mut self, id: EntryId, cx: &mut Context<Self>) {
        if self.entries.iter().any(|entry| entry.id == id) {
            self.select(Some(id), cx);
        }
    }

    pub fn set_inspection(&mut self, id: EntryId, inspection: Inspection, cx: &mut Context<Self>) {
        if self.is_shown && self.selected == Some(id) {
            self.drop_inspection(cx);
            self.inspection = Some((id, inspection));
            cx.notify();
        } else if let Some(icon) = inspection.source_icon {
            release(icon, cx);
        }
    }

    /// The selected entry's picture, from [`decode`].
    pub fn set_preview(&mut self, id: EntryId, picture: Arc<RenderImage>, cx: &mut Context<Self>) {
        if self.is_shown && self.selected == Some(id) {
            if let Some((_, old)) = self.preview.replace((id, picture)) {
                release(old, cx);
            }
            cx.notify();
        }
    }

    /// An image row's picture, from [`decode`]. Past the budget, the pictures of rows out of
    /// view go, to be asked for again when their rows come back.
    pub fn set_thumbnail(
        &mut self,
        id: EntryId,
        picture: Arc<RenderImage>,
        cx: &mut Context<Self>,
    ) {
        if !self.entries.iter().any(|entry| entry.id == id) {
            return;
        }
        if let Some(old) = self.thumbnails.insert(id, picture) {
            release(old, cx);
        }
        let bytes = |picture: &RenderImage| picture.as_bytes(0).map_or(0, <[u8]>::len);
        let mut held: usize = self.thumbnails.values().map(|picture| bytes(picture)).sum();
        let unseen: Vec<EntryId> = self
            .thumbnails
            .keys()
            .filter(|shown| **shown != id && !self.drawn.contains(shown))
            .copied()
            .collect();
        for unseen in unseen {
            if held <= ROW_PICTURE_BYTES {
                break;
            }
            if let Some(picture) = self.thumbnails.remove(&unseen) {
                held -= bytes(&picture);
                self.asked.remove(&unseen);
                release(picture, cx);
            }
        }
        cx.notify();
    }

    /// Opens the editor on a text entry.
    pub fn edit(&mut self, id: EntryId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Content::Text(text)) = self.entry(id).map(|entry| entry.content.clone()) else {
            return;
        };
        self.menu = None;
        self.dialog = Some(Dialog::Edit(id));
        self.edit_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        self.hovered = None;
        self.relands = true;
        cx.emit(Request::Search {
            query,
            filter: self.filter,
        });
        cx.notify();
    }

    fn entry(&self, id: EntryId) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.entry(self.selected?)
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected?;
        self.entries.iter().position(|entry| entry.id == selected)
    }

    fn select(&mut self, id: Option<EntryId>, cx: &mut Context<Self>) {
        self.selected = id;
        self.follows = true;
        if self.inspection.as_ref().map(|(shown, _)| *shown) != id {
            self.drop_inspection(cx);
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|(shown, _)| Some(*shown) != id)
            && let Some((_, picture)) = self.preview.take()
        {
            release(picture, cx);
        }
        if let Some(id) = id {
            cx.emit(Request::Inspect(id));
        }
        cx.notify();
    }

    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(last) = self.entries.len().checked_sub(1) else {
            return;
        };
        let index = match self.selected_index() {
            Some(index) => index.saturating_add_signed(step).min(last),
            None => 0,
        };
        self.select(Some(self.entries[index].id), cx);
    }

    fn offers_text(&self, entry: &Entry) -> bool {
        offers_copy_text(entry, |path| (self.file_kind)(path))
    }

    fn action_rows(&self) -> Vec<MenuRow<Action>> {
        self.selected_entry().map_or_else(Vec::new, |entry| {
            actions(
                entry,
                self.presented.default_action,
                self.presented.target.as_deref(),
                self.offers_text(entry),
            )
        })
    }

    /// The open menu's rows that its query keeps, as indices into the menu's rows, and the
    /// place among them of the best match.
    fn menu_matches(&self, kind: MenuKind, cx: &gpui_kit::App) -> (Vec<usize>, usize) {
        let query = self.menu_input.read(cx).value();
        match kind {
            MenuKind::Actions => matching(&self.action_rows(), &query),
            MenuKind::Filter => matching(&filter_rows(), &query),
        }
    }

    fn toggle_menu(&mut self, kind: MenuKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some_and(|(open, _)| open == kind) {
            self.close_menu(window, cx);
            return;
        }
        if kind == MenuKind::Actions && self.selected_entry().is_none() {
            return;
        }
        let selection = match kind {
            MenuKind::Actions => 0,
            MenuKind::Filter => TypeFilter::ALL
                .iter()
                .position(|filter| *filter == self.filter)
                .unwrap_or_default(),
        };
        self.menu = Some((kind, selection));
        self.menu_scroll.set_offset(point(px(0.0), px(0.0)));
        self.reveal_menu_row(kind, selection);
        let placeholder = match kind {
            MenuKind::Actions => "Search for actions…",
            MenuKind::Filter => "Search…",
        };
        self.menu_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        // Setting the field reset the selection to the first row.
        self.menu = Some((kind, selection));
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn activate_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, selection)) = self.menu else {
            return;
        };
        let Some(&row) = self.menu_matches(kind, cx).0.get(selection) else {
            return;
        };
        self.close_menu(window, cx);
        match kind {
            MenuKind::Actions => {
                if let Some(action) = self.action_rows().get(row).map(|row| row.action) {
                    self.act(action, window, cx);
                }
            }
            MenuKind::Filter => {
                let next = TypeFilter::ALL[row];
                if self.filter != next {
                    self.filter = next;
                    self.search(cx);
                }
            }
        }
    }

    /// Carries out an action on the selected entry, or asks the app to.
    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if action == Action::DeleteAll {
            // History beyond the current query or filter is asked about too.
            self.menu = None;
            self.dialog = Some(Dialog::DeleteAll);
            cx.notify();
            return;
        }
        if self.relands {
            return;
        }
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let id = entry.id;
        let is_text = matches!(entry.content, Content::Text(_));
        let is_file = matches!(entry.content, Content::File(_));
        let offered = match action {
            Action::Edit => {
                if is_text {
                    self.edit(id, window, cx);
                }
                return;
            }
            Action::CopyText => self.offers_text(entry),
            Action::Reveal => !is_text,
            Action::Open | Action::CopyPath => is_file,
            _ => true,
        };
        if offered {
            cx.emit(Request::Run { id, action });
        }
    }

    fn answer(&mut self, agreed: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog.take() {
            Some(Dialog::DeleteAll) if agreed => cx.emit(Request::DeleteAll),
            Some(Dialog::Edit(id)) if agreed => {
                let text = self.edit_input.read(cx).value().to_string();
                cx.emit(Request::Edit { id, text });
            }
            _ => {}
        }
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu_query = self.menu.map(|_| self.menu_input.read(cx).value());
        let query = self.input.read(cx).value();
        match EscapeAction::resolve(menu_query.as_deref(), &query) {
            EscapeAction::ClearMenuQuery => {
                self.menu_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            EscapeAction::CloseMenu => self.close_menu(window, cx),
            EscapeAction::ClearQuery => {
                self.input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.search(cx);
            }
            EscapeAction::Leave => cx.emit(Request::Leave),
        }
        cx.notify();
    }

    fn keystroke(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_shown || window.window_handle() != self.window {
            return;
        }
        let stroke = &event.keystroke;
        let modifiers = Modifiers {
            command: stroke.modifiers.platform,
            shift: stroke.modifiers.shift,
            option: stroke.modifiers.alt,
            control: stroke.modifiers.control,
        };
        match self.dialog {
            Some(Dialog::DeleteAll) => {
                // The dialog owns the keyboard: Return agrees, Escape declines, nothing is typed.
                cx.stop_propagation();
                match stroke.key.as_str() {
                    "enter" => self.answer(true, window, cx),
                    "escape" => self.answer(false, window, cx),
                    _ => {}
                }
                return;
            }
            Some(Dialog::Edit(_)) => {
                // Every other key is the editor's own.
                match stroke.key.as_str() {
                    "enter" if modifiers.command => {
                        cx.stop_propagation();
                        self.answer(true, window, cx);
                    }
                    "escape" => {
                        cx.stop_propagation();
                        self.answer(false, window, cx);
                    }
                    _ => {}
                }
                return;
            }
            None => {}
        }
        let key = match stroke.key.as_str() {
            "down" => Key::Down,
            "up" => Key::Up,
            "enter" => Key::Return,
            "escape" => Key::Escape,
            "backspace" | "delete" => Key::Delete,
            other => {
                let mut characters = other.chars();
                match (characters.next(), characters.next()) {
                    (Some(character), None) => Key::Character(character),
                    _ => return,
                }
            }
        };
        let Some(chord) = Chord::resolve(key, modifiers) else {
            return;
        };
        cx.stop_propagation();
        if let Some((kind, selection)) = self.menu {
            match chord {
                Chord::Move(step) => {
                    let count = self.menu_matches(kind, cx).0.len();
                    if let Some(last) = count.checked_sub(1) {
                        let moved = selection.saturating_add_signed(step).min(last);
                        self.menu = Some((kind, moved));
                        self.reveal_menu_row(kind, moved);
                        cx.notify();
                    }
                    return;
                }
                Chord::Activate(ReturnKey::Default) => {
                    self.activate_menu(window, cx);
                    return;
                }
                // A modified Return is the clip's own, as with no menu up.
                Chord::Activate(_) | Chord::PasteKeepingOpen => self.close_menu(window, cx),
                Chord::Pinned(_) => return,
                chord if chord.closes_menu() => self.close_menu(window, cx),
                _ => {}
            }
        }
        match chord {
            Chord::Move(step) => self.move_selection(step, cx),
            Chord::Activate(key) => {
                if let Some(entry) = self.selected_entry() {
                    let action = self.presented.default_action.resolve(key, entry);
                    self.act(Action::Reuse(action), window, cx);
                }
            }
            Chord::PasteKeepingOpen => self.act(Action::PasteKeepingOpen, window, cx),
            Chord::Escape => self.escape(window, cx),
            Chord::ToggleActions => self.toggle_menu(MenuKind::Actions, window, cx),
            Chord::ToggleFilter => self.toggle_menu(MenuKind::Filter, window, cx),
            Chord::Act(action) => self.act(action, window, cx),
            Chord::Pinned(place) => {
                let pin = self
                    .entries
                    .iter()
                    .take_while(|entry| entry.pinned_at.is_some())
                    .nth(place)
                    .map(|entry| entry.id);
                if let Some(id) = pin {
                    self.select(Some(id), cx);
                    // The same activation as Return, so an image pastes under a plain-text default.
                    if let Some(entry) = self.selected_entry() {
                        let action = self
                            .presented
                            .default_action
                            .resolve(ReturnKey::Default, entry);
                        self.act(Action::Reuse(action), window, cx);
                    }
                }
            }
        }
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

/// A key drawn as an outlined cap.
fn key_cap(glyph: &str) -> gpui_kit::Div {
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
        .child(SharedString::from(glyph.to_owned()))
}

/// One cap per glyph, the way a menu row states its chord.
fn key_caps(chord: &str) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .gap(px(spacing::XXS))
        .children(chord.chars().map(|glyph| key_cap(&glyph.to_string())))
}

/// The control surface of the floating bar: glass in the source, a tinted fill here.
fn frosted(element: gpui_kit::Div) -> gpui_kit::Div {
    element
        .bg(theme::control_surface())
        .border_1()
        .border_color(theme::white(0.08))
}

fn swatch(color: [f32; 4]) -> Hsla {
    let [r, g, b, a] = color;
    Rgba { r, g, b, a }.into()
}

/// The list's fixed geometry: where each line starts and how tall the whole column is.
struct Layout {
    /// Each line's top and height, by its index in the rows.
    spans: Vec<(f32, f32)>,
    height: f32,
}

fn layout(rows: &[ListRow]) -> Layout {
    let mut spans = Vec::with_capacity(rows.len());
    let mut cursor = spacing::XS;
    for (index, row) in rows.iter().enumerate() {
        let (before, height, after) = match row {
            ListRow::Header(_) => (
                if index == 0 {
                    spacing::XS
                } else {
                    spacing::SECTION_SPACING
                },
                SECTION_TITLE_HEIGHT,
                spacing::SECTION_HEADER_BOTTOM,
            ),
            ListRow::Item { .. } => (0.0, ROW_HEIGHT, 0.0),
        };
        cursor += before;
        spans.push((cursor, height));
        cursor += height + after;
    }
    Layout {
        spans,
        height: cursor + spacing::MD,
    }
}

impl History {
    fn row_icon(&mut self, entry: &Entry) -> AnyElement {
        let side = size::RESULT_ROW_ICON;
        match &entry.content {
            Content::Text(_) => match entry.color() {
                // A colour states itself, so it takes the tile a glyph would otherwise fill.
                Some(color) => div()
                    .flex_none()
                    .size(px(side))
                    .rounded(px(side * 0.26))
                    .bg(swatch(color))
                    .border_1()
                    .border_color(theme::white(0.14))
                    .into_any_element(),
                None => self.images.tile("doc.text", IconTint::Gray, side),
            },
            Content::Image(_) => match self.thumbnails.get(&entry.id) {
                Some(image) => div()
                    .flex_none()
                    .size(px(side))
                    .rounded(px(spacing::XS))
                    .overflow_hidden()
                    .child(
                        img(image.clone())
                            .size(px(side))
                            .object_fit(ObjectFit::Cover),
                    )
                    .into_any_element(),
                None => self.images.tile("photo", IconTint::Gray, side),
            },
            Content::File(path) => self.images.file_icon(&path.to_string_lossy(), side),
        }
    }

    fn row(&mut self, entry: &Entry, slot: Option<char>, cx: &mut Context<Self>) -> AnyElement {
        let id = entry.id;
        let selected = self.selected == Some(id);
        let hovered = self.hovered == Some(id);
        let icon = self.row_icon(entry);
        let chord = slot
            .filter(|_| self.command_held)
            .map(|slot| key_caps(&format!("⌘{slot}")));
        div()
            .id(("clipboard-row", id.number() as u64))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::LG))
            .h(px(ROW_HEIGHT))
            .px(px(spacing::MD))
            .rounded(px(radius::ROW))
            .when(selected, |this| this.bg(theme::selection()))
            .when(!selected && hovered, |this| this.bg(theme::row_hover()))
            .child(icon)
            .child(
                text(row_title(entry), font::MENU_ROW, theme::text_primary())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .children(chord)
            .on_mouse_move(cx.listener(move |view, _, _, cx| {
                // Hover is armed by movement, so a row appearing under a still pointer stays calm.
                if view.hovered != Some(id) {
                    view.hovered = Some(id);
                    cx.notify();
                }
            }))
            .on_click(
                cx.listener(move |view, event: &gpui_kit::ClickEvent, window, cx| {
                    view.select(Some(id), cx);
                    view.follows = false;
                    if event.click_count() > 1 {
                        let action = view.selected_entry().map(|entry| {
                            view.presented
                                .default_action
                                .resolve(ReturnKey::Default, entry)
                        });
                        if let Some(action) = action {
                            view.act(Action::Reuse(action), window, cx);
                        }
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, _, window, cx| {
                    view.select(Some(id), cx);
                    view.follows = false;
                    if view.menu.is_none_or(|(kind, _)| kind != MenuKind::Actions) {
                        view.toggle_menu(MenuKind::Actions, window, cx);
                    }
                }),
            )
            .into_any_element()
    }

    fn list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected_index();
        // Lent out while the rows are drawn, so a frame never copies the history's text.
        let rows = std::mem::take(&mut self.rows);
        let entries = std::mem::take(&mut self.entries);
        let layout = layout(&rows);
        let max_scroll = (layout.height - BODY_HEIGHT).max(0.0);
        if std::mem::take(&mut self.follows) {
            let span = rows.iter().zip(&layout.spans).find_map(|(row, span)| {
                matches!(row, ListRow::Item { index, .. } if Some(*index) == selected)
                    .then_some(*span)
            });
            let current = -f32::from(self.scroll.offset().y);
            let target = match (selected, span) {
                // The first row brings its section header with it.
                (Some(0), _) | (_, None) => 0.0,
                (_, Some((top, _))) if top < current => top,
                (_, Some((top, height))) if top + height > current + BODY_HEIGHT => {
                    top + height - BODY_HEIGHT
                }
                _ => current,
            };
            self.scroll
                .set_offset(point(px(0.0), px(-target.clamp(0.0, max_scroll))));
        }
        let scrolled = (-f32::from(self.scroll.offset().y)).clamp(0.0, max_scroll);
        self.drawn.clear();
        let mut wanted = Vec::new();
        let mut children = Vec::with_capacity(rows.len());
        for (row, (top, height)) in rows.iter().zip(&layout.spans) {
            let placed = div()
                .absolute()
                .left(px(spacing::MD))
                .right(px(spacing::MD))
                .top(px(*top))
                .h(px(*height));
            // Far outside the column nothing is seen; skip the picture work for those rows.
            if !(scrolled - 80.0..=scrolled + BODY_HEIGHT + 80.0).contains(top) {
                continue;
            }
            children.push(match row {
                ListRow::Header(group) => placed
                    .flex()
                    .items_center()
                    .px(px(spacing::MD))
                    .child(
                        text(group.title(), font::SECTION_HEADER, theme::text_secondary())
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .into_any_element(),
                ListRow::Item { index: entry, slot } => {
                    let entry = &entries[*entry];
                    if matches!(entry.content, Content::Image(_)) {
                        self.drawn.insert(entry.id);
                        if !self.thumbnails.contains_key(&entry.id) && self.asked.insert(entry.id) {
                            wanted.push(entry.id);
                        }
                    }
                    placed.child(self.row(entry, *slot, cx)).into_any_element()
                }
            });
        }
        self.rows = rows;
        self.entries = entries;
        if !wanted.is_empty() {
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                this.update(cx, |_, cx| cx.emit(Request::Thumbnails(wanted)))
                    .ok();
            });
        }
        div()
            .id("clipboard-list")
            .flex_none()
            .w(px(LIST_WIDTH as f32))
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(div().relative().h(px(layout.height)).children(children))
            .into_any_element()
    }

    /// A glyph and a line under it, for a preview with nothing to draw.
    fn stage(&mut self, symbol: &str, message: Option<&'static str>) -> AnyElement {
        let glyph = self.images.symbol(
            symbol,
            STAGE_GLYPH,
            Weight::Regular,
            theme::text_tertiary(),
            STAGE_GLYPH + 14.0,
        );
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(spacing::SM))
            .w_full()
            .pt(px(spacing::XL * 2.0))
            .child(glyph)
            .children(
                message.map(|message| text(message, font::ROW_TRAILING, theme::text_tertiary())),
            )
            .into_any_element()
    }

    fn picture(image: Arc<RenderImage>) -> AnyElement {
        div()
            .flex()
            .size_full()
            .min_h_0()
            .items_start()
            .justify_center()
            .child(
                img(image)
                    .max_w_full()
                    .max_h_full()
                    .object_fit(ObjectFit::Contain)
                    .rounded(px(radius::CARD)),
            )
            .into_any_element()
    }

    fn preview_content(&mut self, entry: &Entry) -> AnyElement {
        let picture = self
            .preview
            .as_ref()
            .filter(|(id, _)| *id == entry.id)
            .map(|(_, image)| image.clone());
        let inspection = self
            .inspection
            .as_ref()
            .filter(|(id, _)| *id == entry.id)
            .map(|(_, inspection)| inspection.clone());
        match &entry.content {
            Content::Text(value) => match entry.color() {
                Some(color) => div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(spacing::LG))
                    .w_full()
                    .pt(px(16.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(SWATCH.0 as f32))
                            .h(px(SWATCH.1 as f32))
                            .rounded(px(radius::CARD))
                            .bg(swatch(color))
                            .border_1()
                            .border_color(theme::white(0.14)),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .overflow_hidden()
                            .text_size(px(PREVIEW_FONT))
                            .text_color(theme::text_primary())
                            .font_family("Menlo")
                            .text_ellipsis()
                            .child(SelectableText::new(
                                ("clipboard-color", entry.id.number() as u64),
                                value.trim().to_owned(),
                            )),
                    )
                    .into_any_element(),
                None => {
                    let shown = match &self.preview_text {
                        Some((id, shown)) if *id == entry.id => shown.clone(),
                        _ => {
                            let shown = SharedString::from(value.clone());
                            self.preview_text = Some((entry.id, shown.clone()));
                            shown
                        }
                    };
                    div()
                        .id("clipboard-preview-text")
                        .size_full()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .w_full()
                                .text_size(px(PREVIEW_FONT))
                                .line_height(px(15.0))
                                .text_color(theme::text_primary())
                                .font_family("Menlo")
                                .child(SelectableText::new(
                                    ("clipboard-preview-selection", entry.id.number() as u64),
                                    shown,
                                )),
                        )
                        .into_any_element()
                }
            },
            Content::Image(_) => match picture {
                Some(image) => Self::picture(image),
                None => self.stage("photo", None),
            },
            Content::File(_) => match (inspection, picture) {
                (Some(inspection), _) if inspection.is_missing => self.stage(
                    "doc.badge.exclamationmark",
                    Some("File is no longer available"),
                ),
                (_, Some(image)) => Self::picture(image),
                (inspection, None) => {
                    let kind = inspection.map(|inspection| inspection.details.file_kind);
                    self.stage(kind.unwrap_or_default().symbol(), None)
                }
            },
        }
    }

    fn information(&self, entry: &Entry) -> Option<AnyElement> {
        let (_, inspection) = self.inspection.as_ref().filter(|(id, _)| *id == entry.id)?;
        let rows = info_rows(entry, &inspection.details);
        let lines = rows.into_iter().enumerate().map(|(index, (label, value))| {
            div()
                .flex()
                .flex_col()
                .when(index > 0, |this| {
                    this.child(div().h(px(size::HAIRLINE)).bg(theme::separator()))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(spacing::LG))
                        .py(px(spacing::SM))
                        .child(text(label, INFO_FONT, theme::text_secondary()).flex_none())
                        .child(div().flex_1())
                        .children(
                            inspection
                                .source_icon
                                .clone()
                                .filter(|_| label == "Source")
                                .map(|icon| img(icon).size(px(16.0)).flex_none()),
                        )
                        .child(
                            text(value, INFO_FONT, theme::text_primary())
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis(),
                        ),
                )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(spacing::SM))
                .pt(px(spacing::XL))
                .child(
                    text("Information", font::SECTION_HEADER, theme::text_secondary())
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(div().flex().flex_col().children(lines))
                .into_any_element(),
        )
    }

    fn preview(&mut self) -> AnyElement {
        let Some(index) = self.selected_index() else {
            return div().flex_1().into_any_element();
        };
        // Lent out like the list's, so the selected text is not copied for each frame.
        let entries = std::mem::take(&mut self.entries);
        let content = self.preview_content(&entries[index]);
        let information = self.information(&entries[index]);
        self.entries = entries;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(PREVIEW_PADDING))
            .child(div().flex_1().min_h_0().w_full().child(content))
            .children(information)
            .into_any_element()
    }

    fn header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let glyph = self.images.symbol(
            self.filter.symbol(),
            font::MENU_SYMBOL - 2.0,
            Weight::Medium,
            theme::text_secondary(),
            16.0,
        );
        let chevron = self.images.symbol(
            "chevron.down",
            8.0,
            Weight::Semibold,
            theme::text_tertiary(),
            10.0,
        );
        let filter = div()
            .id("clipboard-filter")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::SM))
            .h(px(size::BAR_BUTTON_HEIGHT))
            .px(px(spacing::LG))
            .rounded(px(radius::ROW))
            .hover(|this| this.bg(theme::white(0.15)))
            .child(glyph)
            .child(
                text(self.filter.title(), font::BAR, theme::text_primary())
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(chevron)
            .on_click(cx.listener(|view, _, window, cx| {
                view.toggle_menu(MenuKind::Filter, window, cx);
            }));
        page_header()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .child(
                back_button(&mut self.images, "clipboard-back")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Request::Leave))),
            )
            .child(
                page_search(&self.input, "clipboard-search", "Type to filter entries")
                    .backspace_navigation(self.dialog.is_none() && self.menu.is_none()),
            )
            .child(filter)
            .into_any_element()
    }

    fn bottom_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let bar_button = |id: &'static str, label: String, color: Hsla, caps: gpui_kit::Div| {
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
        let group = self.selected_entry().map(|entry| {
            let action = self
                .presented
                .default_action
                .resolve(ReturnKey::Default, entry);
            let title = action.title_into(self.presented.target.as_deref());
            frosted(div())
                .flex()
                .items_center()
                .gap(px(spacing::XXS))
                .p(px(spacing::XS))
                .rounded_full()
                .child(
                    bar_button(
                        "clipboard-primary",
                        title,
                        theme::text_primary(),
                        key_caps("↵"),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.act(Action::Reuse(action), window, cx);
                    })),
                )
                .child(
                    bar_button(
                        "clipboard-actions",
                        "Actions".to_owned(),
                        theme::text_secondary(),
                        key_caps("⌘K"),
                    )
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.toggle_menu(MenuKind::Actions, window, cx);
                    })),
                )
        });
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

    fn menu_row<A>(
        &mut self,
        place: usize,
        row: &MenuRow<A>,
        selected: bool,
        kind: MenuKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (color, symbol_color) = if row.is_destructive {
            (theme::destructive(), theme::destructive())
        } else {
            (theme::text_primary(), theme::menu_symbol())
        };
        let symbol = self.images.symbol(
            row.symbol,
            font::MENU_SYMBOL,
            Weight::Medium,
            symbol_color,
            size::MENU_ICON,
        );
        div()
            .id(("clipboard-menu-row", place))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::MD))
            .h(px(size::MENU_ROW_HEIGHT))
            .px(px(spacing::MD))
            .rounded(px(radius::MENU_ROW))
            .when(selected, |this| this.bg(theme::menu_hover()))
            .child(symbol)
            .child(
                text(row.title.clone(), font::MENU_ROW, color)
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .child(div().flex_1().min_w(px(spacing::SM)))
            .children(row.shortcut.map(key_caps))
            .on_mouse_move(cx.listener(move |view, _, _, cx| {
                if view.menu != Some((kind, place)) {
                    view.menu = Some((kind, place));
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.menu = Some((kind, place));
                view.activate_menu(window, cx);
            }))
            .into_any_element()
    }

    fn menu_rows<A>(
        &mut self,
        rows: &[MenuRow<A>],
        kept: &[usize],
        selection: usize,
        kind: MenuKind,
        hairline: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut built = Vec::new();
        if kept.is_empty() {
            built.push(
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
        for (place, &index) in kept.iter().enumerate() {
            let row = &rows[index];
            if place > 0 {
                built.push(if row.starts_section {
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
            built.push(self.menu_row(place, row, place == selection, kind, cx));
        }
        built
    }

    /// Scrolls the menu to a row: past the Actions header, each row after the first has a gap
    /// or a rule before it.
    fn reveal_menu_row(&self, kind: MenuKind, place: usize) {
        let header = kind == MenuKind::Actions && self.selected_entry().is_some();
        self.menu_scroll
            .scroll_to_item(usize::from(header) + 2 * place);
    }

    /// The open menu: Actions grows up from the bar, the filter down from its button.
    fn menu(
        &mut self,
        kind: MenuKind,
        selection: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hairline = 1.0 / window.scale_factor();
        let (kept, _) = self.menu_matches(kind, cx);
        let (rows, header) = match kind {
            MenuKind::Actions => {
                let rows = self.action_rows();
                let header = self.selected_entry().map(menu_header);
                (
                    self.menu_rows(&rows, &kept, selection, kind, hairline, cx),
                    header,
                )
            }
            MenuKind::Filter => (
                self.menu_rows(&filter_rows(), &kept, selection, kind, hairline, cx),
                None,
            ),
        };
        let header = header.map(|header| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(size::MENU_SECTION_HEADER))
                .px(px(spacing::LG))
                .mt(px(spacing::XS))
                .mb(px(spacing::XXS + size::MENU_ROW_SPACING))
                .child(
                    text(header, font::SECTION_HEADER, theme::text_secondary())
                        .font_weight(FontWeight::MEDIUM)
                        .overflow_hidden()
                        .text_ellipsis(),
                )
        });
        let list = div()
            .id("clipboard-menu-rows")
            .flex()
            .flex_col()
            .max_h(px(300.0))
            .p(px(spacing::SM))
            .overflow_y_scroll()
            .track_scroll(&self.menu_scroll)
            .children(header)
            .children(rows);
        let field = Input::new(&self.menu_input)
            .id("clipboard-menu-search")
            .aria_label(match kind {
                MenuKind::Actions => "Search for actions",
                MenuKind::Filter => "Search",
            })
            .appearance(false)
            .h(px(size::MENU_ROW_HEIGHT))
            .px(px(18.0))
            .text_size(px(font::MENU_ROW));
        let rule = div().flex_none().h(px(hairline)).bg(theme::separator());
        let surface = div()
            .id("clipboard-menu")
            .occlude()
            .absolute()
            .right(px(spacing::MD))
            .flex()
            .flex_col()
            .rounded(px(radius::MENU_PANEL))
            .bg(theme::menu_surface())
            .border_1()
            .border_color(theme::white(0.12))
            .shadow_lg();
        match kind {
            // The search field sits at the edge the menu is attached to.
            MenuKind::Actions => surface
                .bottom(px((size::BOTTOM_BAR_HEIGHT - size::MENU_BUTTON) / 2.0))
                .w(px(size::ACTION_MENU_WIDTH))
                .child(list)
                .child(rule)
                .child(field),
            MenuKind::Filter => surface
                .top(px(HEADER_ZONE))
                .w(px(FILTER_MENU_WIDTH as f32))
                .child(field)
                .child(rule)
                .child(list),
        }
        .into_any_element()
    }

    fn dialog(&mut self, dialog: Dialog, cx: &mut Context<Self>) -> AnyElement {
        let card = div()
            .id("clipboard-dialog")
            .flex()
            .flex_col()
            .items_center()
            .gap(px(spacing::MD))
            .p(px(18.0))
            .rounded(px(20.0))
            .bg(theme::menu_surface())
            .border_1()
            .border_color(theme::white(0.12))
            .shadow_lg();
        let title = |title: &'static str| {
            text(title, font::ROW_TITLE, theme::text_primary())
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_normal()
                .text_center()
        };
        let buttons = |confirm: &'static str, is_destructive: bool, cx: &mut Context<Self>| {
            let agree = Button::new("clipboard-dialog-confirm").label(confirm);
            let agree = if is_destructive {
                agree.danger()
            } else {
                agree.primary()
            };
            div()
                .flex()
                .gap(px(spacing::MD))
                .pt(px(spacing::MD))
                .child(
                    Button::new("clipboard-dialog-cancel")
                        .label("Cancel")
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.answer(false, window, cx);
                        })),
                )
                .child(agree.on_click(cx.listener(|view, _, window, cx| {
                    view.answer(true, window, cx);
                })))
        };
        let card = match dialog {
            Dialog::DeleteAll => {
                let symbol = self.images.symbol(
                    "trash",
                    28.0,
                    Weight::Medium,
                    theme::text_secondary(),
                    40.0,
                );
                card.w(px(290.0))
                    .child(symbol)
                    .child(title(DELETE_ALL_TITLE))
                    .child(
                        text(
                            DELETE_ALL_MESSAGE,
                            font::ROW_TRAILING,
                            theme::text_secondary(),
                        )
                        .whitespace_normal()
                        .text_center(),
                    )
                    .child(buttons(DELETE_ALL_CONFIRM, true, cx))
            }
            Dialog::Edit(_) => card
                .w(px(420.0))
                .child(title("Edit Entry"))
                .child(
                    div()
                        .w_full()
                        .h(px(EDIT_HEIGHT))
                        .rounded(px(radius::ROW))
                        .bg(theme::control_surface())
                        .overflow_hidden()
                        .child(
                            Textarea::new(&self.edit_input)
                                .aria_label("Clipboard entry")
                                .appearance(false)
                                .h(px(EDIT_HEIGHT)),
                        ),
                )
                .child(buttons("Save", false, cx)),
        };
        div()
            .id("clipboard-dialog-dimming")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            // gpui cuts children off at a rectangle, so the dimming rounds its own corners.
            .rounded(px(radius::PANEL - size::HAIRLINE))
            .bg(theme::black(0.34))
            .child(card)
            .into_any_element()
    }

    /// One message across the panel, naming the filter so one that hides every entry does not
    /// read as an empty history.
    fn empty_state(&mut self) -> AnyElement {
        let glass = self.images.symbol(
            "magnifyingglass",
            font::EMPTY_ICON,
            Weight::Regular,
            theme::text_tertiary(),
            font::EMPTY_ICON + 10.0,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(spacing::LG))
            .child(glass)
            .child(text(
                self.filter.empty_message(),
                font::ROW_TITLE,
                theme::text_secondary(),
            ))
            .into_any_element()
    }
}

impl Render for History {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.entries.is_empty() {
            self.empty_state()
        } else {
            let list = self.list(cx);
            let preview = self.preview();
            div()
                .size_full()
                .flex()
                .child(list)
                .child(
                    div()
                        .flex_none()
                        .w(px(size::HAIRLINE))
                        .h_full()
                        .bg(theme::separator()),
                )
                .child(preview)
                .into_any_element()
        };
        let header = self.header(cx);
        let bar = self.bottom_bar(cx);
        let menu = self
            .menu
            .map(|(kind, selection)| self.menu(kind, selection, window, cx));
        let dialog = self.dialog.map(|dialog| self.dialog(dialog, cx));
        div()
            .id("clipboard-history")
            .relative()
            .w(px(PANEL.0))
            .h(px(PANEL.1))
            .text_color(theme::text_primary())
            .on_modifiers_changed(cx.listener(
                |view, event: &gpui_kit::ModifiersChangedEvent, _, cx| {
                    if view.command_held != event.modifiers.platform {
                        view.command_held = event.modifiers.platform;
                        cx.notify();
                    }
                },
            ))
            .child(
                div()
                    .absolute()
                    .top(px(HEADER_ZONE))
                    .left_0()
                    .right_0()
                    .h(px(BODY_HEIGHT))
                    .child(body),
            )
            .child(header)
            .child(bar)
            .children(menu)
            .children(dialog)
    }
}
