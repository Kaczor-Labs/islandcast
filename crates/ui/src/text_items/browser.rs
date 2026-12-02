// Ported from Tinycast, Tinycast/Features/{Quicklinks/UI/QuicklinkListView,Snippets/UI/SnippetsListView}.swift
// and Tinycast/Features/Quicklinks/UI/QuicklinkArgumentsAccessory.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::BTreeMap;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::{
    Anchor, AnyElement, App, Context, DismissEvent, Entity, Focusable, Keystroke, MouseButton,
    ScrollHandle, Window, div, prelude::*, px,
};
use islandcast_core::fuzzy;
use islandcast_core::launcher::shortcut::{Modifiers, PaletteShortcut};
use islandcast_core::text_items::{
    placeholders::{Argument, Arguments, BlankArgument},
    quicklinks,
};

use super::{
    Dispatch, Item, ItemAction, Library, LibraryKind, Page, Request, TextItems, editor,
    shortcut_caps, shortcut_label,
};
use crate::form::{self, Row};
use crate::images::{Images, Weight};
use crate::launcher::{accessory_query_width, frosted, key_caps, page_search};
use crate::theme::{self, font, size, spacing};

const LIST_WIDTH: f32 = 290.0;
const LINK_PREVIEW_GLYPH: f32 = 64.0;

pub(super) struct Browser {
    kind: LibraryKind,
    query: Entity<InputState>,
    selected: usize,
    /// The selected row's key, so the highlight follows it when the library reorders.
    selected_key: Option<String>,
    arguments: Option<(String, Vec<editor::ArgumentField>)>,
    /// Values typed for other rows this session, given back when the row is selected again
    /// (Tinycast/Features/Quicklinks/UI/QuicklinkArgumentsAccessory.swift:52-67).
    typed: BTreeMap<String, Arguments>,
    actions: Option<Entity<PopupMenu>>,
}

impl Browser {
    pub fn kind(&self) -> LibraryKind {
        self.kind
    }

    pub fn new(
        kind: LibraryKind,
        query: Entity<InputState>,
        library: &Entity<Library>,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) -> Self {
        let mut browser = Self {
            kind,
            query,
            selected: 0,
            selected_key: None,
            arguments: None,
            typed: BTreeMap::new(),
            actions: None,
        };
        browser.select(0, library, window, cx);
        browser
    }

    fn rows<'a>(
        &self,
        library: &'a Library,
        cx: &App,
    ) -> impl Iterator<Item = &'a Item> + Clone + use<'a> {
        let query = fuzzy::normalized(self.query.read(cx).value().trim());
        library.items(self.kind).iter().filter(move |row| {
            row.enabled()
                && (fuzzy::normalized(row.name()).contains(&query)
                    || matches!(row, Item::Snippet(_))
                        && row
                            .detail()
                            .is_some_and(|keyword| fuzzy::normalized(keyword).contains(&query)))
        })
    }

    pub fn select(
        &mut self,
        index: usize,
        library: &Entity<Library>,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) {
        self.selected = index;
        let row = self.rows(library.read(cx), cx).nth(index);
        self.selected_key = row.map(Item::key);
        let arguments = row.and_then(|row| match row {
            Item::Link(link) => Some((row.key(), link.template().arguments())),
            _ => None,
        });
        if self
            .arguments
            .as_ref()
            .zip(arguments.as_ref())
            .is_some_and(|((previous, _), (key, _))| previous == key)
        {
            return;
        }
        if let Some((previous, fields)) = self.arguments.take() {
            self.typed.insert(previous, editor::values(&fields, cx));
        }
        if let Some((key, fields)) = arguments {
            // Fields start blank and a blank one takes each occurrence's own default, as on the
            // root strip (Tinycast/Features/Quicklinks/UI/QuicklinkArgumentsAccessory.swift:52-67).
            let fields = fields
                .into_iter()
                .map(|field| Argument {
                    default: None,
                    ..field
                })
                .collect();
            let typed = self.typed.get(&key).cloned().unwrap_or_default();
            self.arguments = Some((
                key,
                editor::argument_fields(fields, &typed, false, window, cx),
            ));
        }
    }

    /// Keeps the highlight on the same item after the library changes, such as a pin moving it
    /// (Tinycast/Features/Snippets/UI/SnippetCoordinator.swift:237-240).
    pub fn follow(
        &mut self,
        library: &Entity<Library>,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) {
        let key = self.selected_key.clone();
        let index = key
            .and_then(|key| {
                self.rows(library.read(cx), cx)
                    .position(|row| row.key() == key)
            })
            .unwrap_or(self.selected);
        self.select(index, library, window, cx);
    }

    /// The selected Quicklink's first required field that is still blank, which Return fills in
    /// place rather than opening a separate prompt (Tinycast/Palette/RootPaletteView.swift:1591).
    pub fn blank_required_field(&self, library: &Library, cx: &App) -> Option<Entity<InputState>> {
        let Item::Link(link) = self.rows(library, cx).nth(self.selected)? else {
            return None;
        };
        let (_, fields) = self.arguments.as_ref()?;
        let missing = link
            .template()
            .missing_arguments(&editor::values(fields, cx), BlankArgument::UseDefault);
        editor::first_field_of(fields, &missing)
    }

    /// Whether an input method is still composing in the search or an argument field.
    pub fn composing(&self, cx: &App) -> bool {
        self.query.read(cx).is_composing()
            || self
                .arguments
                .as_ref()
                .is_some_and(|(_, fields)| editor::composing(fields, cx))
    }

    /// Escape in an argument field goes back to the search field
    /// (Tinycast/Palette/RootPaletteView.swift:636).
    pub fn leave_argument(&self, window: &mut Window, cx: &mut Context<TextItems>) -> bool {
        let Some((_, fields)) = &self.arguments else {
            return false;
        };
        if !editor::argument_focused(fields, window, cx) {
            return false;
        }
        self.query.update(cx, |input, cx| input.focus(window, cx));
        true
    }

    pub fn cycle_argument_focus(
        &self,
        backward: bool,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) -> bool {
        let Some((_, fields)) = self
            .arguments
            .as_ref()
            .filter(|(_, fields)| !fields.is_empty())
        else {
            return false;
        };
        let stops: Vec<_> = std::iter::once(self.query.read(cx).focus_handle(cx))
            .chain(fields.iter().flat_map(|field| {
                std::iter::once(field.input.read(cx).focus_handle(cx))
                    .chain(field.options_focus.clone())
            }))
            .collect();
        let Some(current) = stops.iter().position(|stop| stop.is_focused(window)) else {
            return false;
        };
        let offset = if backward { stops.len() - 1 } else { 1 };
        stops[(current + offset) % stops.len()].focus(window, cx);
        true
    }

    pub fn argument_option_focused(&self, window: &Window) -> bool {
        self.arguments
            .as_ref()
            .is_some_and(|(_, fields)| editor::option_focused(fields, window))
    }

    /// Escape clears the text before leaving the library.
    pub fn clear_query(&mut self, window: &mut Window, cx: &mut Context<TextItems>) -> bool {
        if self.query.read(cx).value().is_empty() {
            return false;
        }
        self.query
            .update(cx, |input, cx| input.set_value("", window, cx));
        true
    }

    pub fn navigate(
        &mut self,
        stroke: &Keystroke,
        library: &Entity<Library>,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) -> Option<usize> {
        if self
            .arguments
            .as_ref()
            .is_some_and(|(_, fields)| editor::argument_focused(fields, window, cx))
        {
            return None;
        }
        let count = self.rows(library.read(cx), cx).count();
        let index = match stroke.key.as_str() {
            "up" => self.selected.saturating_sub(1),
            "down" => (self.selected + 1).min(count.saturating_sub(1)),
            _ => return None,
        };
        self.select(index, library, window, cx);
        Some(index)
    }

    pub fn request_for_key(
        &self,
        stroke: &Keystroke,
        library: &Library,
        cx: &App,
    ) -> Option<Request> {
        let modifiers = Modifiers {
            command: stroke.modifiers.platform,
            control: stroke.modifiers.control,
            option: stroke.modifiers.alt,
            shift: stroke.modifiers.shift,
        };
        let row = self.rows(library, cx).nth(self.selected);
        if modifiers.command && stroke.key == "n" {
            return Some(Request::Create(self.kind));
        }
        let row = row?;
        let menu = row.menu(library.copy_by_default);
        let action = if stroke.key == "enter" {
            if modifiers.command {
                menu.secondary()?
            } else {
                ItemAction::Open
            }
        } else {
            menu.shortcut(PaletteShortcut::resolve(modifiers, false, |key| {
                stroke.key.starts_with(key)
            })?)?
        };
        Some(self.request(row, action, cx))
    }

    fn request(&self, row: &Item, action: ItemAction, cx: &App) -> Request {
        if let (Item::Link(link), ItemAction::Open | ItemAction::DefaultHandler) = (row, action) {
            let handler = if action == ItemAction::Open {
                quicklinks::Handler::Configured
            } else {
                quicklinks::Handler::SystemDefault
            };
            let values = self
                .arguments
                .as_ref()
                .filter(|(key, _)| *key == row.key())
                .map_or_else(Default::default, |(_, fields)| editor::values(fields, cx));
            Request::OpenBrowserLink(link.id.clone(), handler, values)
        } else {
            Request::Item(row.clone(), action)
        }
    }

    pub fn actions_open(&self) -> bool {
        self.actions.is_some()
    }

    pub fn set_actions(
        &mut self,
        open: bool,
        library: &Entity<Library>,
        dispatch: &Dispatch,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) {
        if open == self.actions_open() {
            return;
        }
        if !open {
            self.actions = None;
            self.query.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
        let Some(row) = self.rows(library.read(cx), cx).nth(self.selected).cloned() else {
            return;
        };
        let menu = row.menu(library.read(cx).copy_by_default);
        let owner = cx.weak_entity();
        let dispatch = dispatch.clone();
        let actions = PopupMenu::build(window, cx, move |popup, _, _| {
            menu.actions().into_iter().fold(popup, |popup, action| {
                let (owner, row, dispatch) = (owner.clone(), row.clone(), dispatch.clone());
                let item = PopupMenuItem::new(format!("{}   {}", action.title, action.chord))
                    .on_click(move |_, _, cx| {
                        let request = owner.upgrade().and_then(|view| match &view.read(cx).page {
                            Page::Browse(browser) => Some(browser.request(&row, action.action, cx)),
                            _ => None,
                        });
                        if let Some(request) = request {
                            dispatch(request, cx);
                        }
                    });
                popup.item(if action.action == ItemAction::Delete {
                    item.danger()
                } else {
                    item
                })
            })
        });
        cx.subscribe_in(&actions, window, |view, _, _: &DismissEvent, window, cx| {
            if let Page::Browse(browser) = &mut view.page {
                browser.actions = None;
                browser
                    .query
                    .update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }
        })
        .detach();
        actions.read(cx).focus_handle(cx).focus(window, cx);
        self.actions = Some(actions);
        cx.notify();
    }

    pub fn render(
        &self,
        header: gpui_kit::Div,
        library: &Entity<Library>,
        images: &mut Images,
        scroll: &ScrollHandle,
        window: &Window,
        cx: &Context<TextItems>,
    ) -> (AnyElement, AnyElement, AnyElement) {
        let library = library.read(cx);
        let selected = self.rows(library, cx).nth(self.selected).cloned();
        let mut previous_group = None;
        let rows = self
            .rows(library, cx)
            .enumerate()
            .map(|(index, row)| {
                let pinned = match row {
                    Item::Link(row) => row.draft.pinned,
                    Item::Snippet(row) => row.draft.pinned,
                };
                let heading = (previous_group != Some(pinned)).then(|| {
                    let title = if pinned { "Pinned" } else { self.kind.title() };
                    form::text(title, font::SECTION_HEADER, theme::text_secondary())
                        .px(px(spacing::MD))
                        .mt(px(if index == 0 {
                            spacing::XS
                        } else {
                            spacing::SECTION_SPACING
                        }))
                        .mb(px(spacing::SECTION_HEADER_BOTTOM))
                });
                previous_group = Some(pinned);
                let key = row.key();
                let row_item = row.clone();
                let mut label = Row::new(row.name().to_owned())
                    .icon(row.icon(images, size::RESULT_ROW_ICON))
                    .height(form::metrics::ROW_MIN_HEIGHT);
                if let Some(detail) = row.detail() {
                    label = match row {
                        Item::Link(_) => label.subtitle(detail.to_owned()),
                        Item::Snippet(_) => label.trailing(form::text(
                            detail.to_owned(),
                            font::KEY_CAP,
                            theme::text_tertiary(),
                        )),
                    };
                }
                if let Some(shortcut) = library.shortcuts.get(&key) {
                    label = label.trailing(form::recorder_key_caps(&shortcut_caps(*shortcut)));
                }
                let row = div()
                    .id(key)
                    .rounded(px(theme::radius::ROW))
                    .when(index == self.selected, |row| row.bg(theme::selection()))
                    .hover(|row| row.bg(theme::row_hover()))
                    .on_click(
                        cx.listener(move |view, event: &gpui_kit::ClickEvent, window, cx| {
                            if let Page::Browse(browser) = &mut view.page {
                                browser.select(index, &view.library, window, cx);
                                if event.click_count() > 1 {
                                    (view.dispatch)(
                                        browser.request(&row_item, ItemAction::Open, cx),
                                        cx,
                                    );
                                }
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, _, window, cx| {
                            if let Page::Browse(browser) = &mut view.page {
                                browser.select(index, &view.library, window, cx);
                                view.set_browser_actions(true, window, cx);
                            }
                        }),
                    )
                    .child(label.build());
                div().flex().flex_col().children(heading).child(row)
            })
            .collect::<Vec<_>>();
        let label = match self.kind {
            LibraryKind::Quicklinks => "Search quicklinks…",
            LibraryKind::Snippets => "Search snippets…",
        };
        let arguments = self
            .arguments
            .as_ref()
            .filter(|(_, fields)| !fields.is_empty());
        let header = header
            .child(page_search(&self.query, "text-items-search", label).when(
                arguments.is_some(),
                |field| {
                    let query = self.query.read(cx).value();
                    let value = if query.is_empty() {
                        label
                    } else {
                        query.as_ref()
                    };
                    field.flex_none().w(accessory_query_width(value, window))
                },
            ))
            .children(arguments.map(|(_, fields)| editor::render_inline(fields)));
        let mut result = div().flex().flex_col().size_full();
        if rows.is_empty() {
            let empty = !library.items(self.kind).iter().any(Item::enabled);
            let message = match (self.kind, empty) {
                (LibraryKind::Quicklinks, true) => "No quicklinks yet",
                (LibraryKind::Quicklinks, false) => "No matching quicklinks",
                (LibraryKind::Snippets, true) => "No snippets yet",
                (LibraryKind::Snippets, false) => "No matching snippets",
            };
            result = result.child(div().flex_1().flex().items_center().justify_center().child(
                form::text(message, font::ROW_TITLE, theme::text_secondary()),
            ));
        } else {
            result = result.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("text-item-rows")
                            .w(px(LIST_WIDTH))
                            .h_full()
                            .flex_none()
                            .px(px(spacing::MD))
                            .pt(px(spacing::XS))
                            .pb(px(spacing::MD))
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            .children(rows),
                    )
                    .child(div().w(px(size::HAIRLINE)).bg(theme::separator()))
                    .children(selected.as_ref().map(|row| preview(row, library, images))),
            );
        }
        let mut bar = div().flex().items_center();
        if let Some(row) = selected {
            let menu = row.menu(library.copy_by_default);
            let view = cx.weak_entity();
            let popup = self.actions.clone();
            let actions = Popover::new("text-item-actions-popover")
                .anchor(Anchor::BottomRight)
                .open(self.actions_open())
                .appearance(false)
                .trigger(
                    Button::new("text-item-actions")
                        .small()
                        .ghost()
                        .label("Actions")
                        .child(key_caps("⌘K")),
                )
                .on_open_change(move |open, window, cx| {
                    view.update(cx, |view, cx| view.set_browser_actions(*open, window, cx))
                        .ok();
                })
                .content(move |_, _, _| div().children(popup.clone()));
            bar = frosted(bar)
                .p(px(spacing::XS))
                .rounded_full()
                .child(
                    Button::new("open-text-item")
                        .label(menu.primary_title())
                        .small()
                        .ghost()
                        .child(key_caps("↵"))
                        .disabled(!row.enabled())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Page::Browse(browser) = &view.page {
                                (view.dispatch)(browser.request(&row, ItemAction::Open, cx), cx);
                            }
                        })),
                )
                .child(actions);
        }
        (
            header.into_any_element(),
            result.into_any_element(),
            bar.into_any_element(),
        )
    }
}

fn preview(row: &Item, library: &Library, images: &mut Images) -> AnyElement {
    let key = row.key();
    let mut info = vec![("Name", row.name().to_owned())];
    let mut view = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .px(px(spacing::XL));
    match row {
        Item::Link(link) => {
            info.push(("Link", link.draft.link.clone()));
            if let Some(bundle) = &link.draft.bundle_id {
                let app = library
                    .applications
                    .iter()
                    .find(|(_, id)| id == bundle)
                    .map_or_else(|| bundle.clone(), |(name, _)| name.clone());
                info.push(("Open With", app));
            }
            let glyph = images.symbol(
                link.icon(),
                LINK_PREVIEW_GLYPH,
                Weight::Regular,
                theme::text_secondary(),
                LINK_PREVIEW_GLYPH,
            );
            view = view.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph),
            );
        }
        Item::Snippet(snippet) => {
            if let Some(keyword) = &snippet.draft.keyword {
                info.push(("Keyword", keyword.clone()));
            }
            view = view.child(
                div()
                    .id("snippet-preview")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .font_family("Menlo")
                    .text_size(px(font::ROW_TITLE))
                    .child(snippet.draft.body.clone()),
            );
        }
    }
    if let Some(shortcut) = library.shortcuts.get(&key) {
        info.push(("Shortcut", shortcut_label(*shortcut)));
    }
    if let Some(date) = library.link_dates.get(&key) {
        info.push(("Created", date.clone()));
    }
    if let Item::Snippet(snippet) = row {
        let name = snippet
            .id
            .path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        info.extend([
            ("File", name),
            ("Characters", snippet.draft.characters().to_string()),
        ]);
    }
    view.child(
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(spacing::XS))
            .child(form::text(
                "Information",
                font::SECTION_HEADER,
                theme::text_secondary(),
            ))
            .children(info.into_iter().map(|(label, value)| {
                div()
                    .flex()
                    .justify_between()
                    .gap(px(spacing::LG))
                    .border_t_1()
                    .border_color(theme::separator())
                    .py(px(spacing::XS))
                    .child(form::text(label, font::KEY_CAP, theme::text_secondary()))
                    .child(
                        form::text(value, font::KEY_CAP, theme::text_primary())
                            .min_w_0()
                            .text_ellipsis()
                            .overflow_hidden(),
                    )
            })),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt;

    use super::*;
    use crate::text_items::{Page, Screen, tests::open};

    #[gpui_kit::test]
    fn quicklink_arguments_keep_focus_during_keyboard_navigation(cx: &mut TestAppContext) {
        let (window, view, _) = open(Screen::Browse(LibraryKind::Quicklinks), cx);
        cx.update_window(window, |_, window, cx| {
            let stops = view.update(cx, |page, cx| {
                let Page::Browse(browser) = &mut page.page else {
                    panic!("open the Quicklinks browser");
                };
                let arguments = vec![
                    Argument {
                        name: "First".into(),
                        options: vec!["Choice".into()],
                        default: None,
                        required: true,
                    },
                    Argument {
                        name: "Second".into(),
                        options: vec![],
                        default: None,
                        required: true,
                    },
                ];
                let fields =
                    editor::argument_fields(arguments, &Arguments::new(), false, window, cx);
                let stops = [
                    browser.query.read(cx).focus_handle(cx),
                    fields[0].input.read(cx).focus_handle(cx),
                    fields[0].options_focus.clone().unwrap(),
                    fields[1].input.read(cx).focus_handle(cx),
                ];
                browser.arguments = Some(("quicklink:test".into(), fields));
                cx.notify();
                stops
            });
            window.render_frame(cx);
            for (key, expected) in [
                ("tab", 1),
                ("tab", 2),
                ("tab", 3),
                ("tab", 0),
                ("shift-tab", 3),
                ("shift-tab", 2),
                ("shift-tab", 1),
                ("shift-tab", 0),
            ] {
                window.press(key, cx);
                assert!(
                    stops[expected].is_focused(window),
                    "{key} should focus stop {expected}"
                );
            }

            stops[2].focus(window, cx);
            window.press("escape", cx);
            let escape_returns_to_search = stops[0].is_focused(window);

            stops[2].focus(window, cx);
            window.press("down", cx);
            window.press("up", cx);
            let arrows_keep_arguments = matches!(
                &view.read(cx).page,
                Page::Browse(browser) if browser.arguments.is_some()
            );
            assert_eq!(
                (escape_returns_to_search, arrows_keep_arguments),
                (true, true)
            );
        })
        .unwrap();
    }
}
