// Ported from Tinycast, Tinycast/Features/{Quicklinks/UI/QuicklinkListView,Snippets/UI/SnippetsListView}.swift
// and Tinycast/Features/Quicklinks/UI/QuicklinkArgumentsAccessory.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::{
    Anchor, AnyElement, App, Context, DismissEvent, Entity, Focusable, Keystroke, ScrollHandle,
    Window, div, prelude::*, px,
};
use islandcast_core::fuzzy;
use islandcast_core::launcher::shortcut::{Modifiers, PaletteShortcut};
use islandcast_core::text_items::quicklinks;

use super::{
    Dispatch, Item, ItemAction, Library, LibraryKind, Page, Request, TextItems, editor,
    shortcut_caps, shortcut_label,
};
use crate::form::{self, Row};
use crate::images::{Images, Weight};
use crate::theme::{self, font, size, spacing};

const LIST_WIDTH: f32 = 290.0;
const LINK_PREVIEW_GLYPH: f32 = 64.0;

pub(super) struct Browser {
    kind: LibraryKind,
    query: Entity<InputState>,
    selected: usize,
    arguments: Option<(String, Vec<editor::ArgumentField>)>,
    actions: Option<Entity<PopupMenu>>,
}

impl Browser {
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
            arguments: None,
            actions: None,
        };
        browser.select(0, library, window, cx);
        browser
    }

    pub fn kind(&self) -> LibraryKind {
        self.kind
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
        let arguments = self
            .rows(library.read(cx), cx)
            .nth(index)
            .and_then(|row| match row {
                Item::Link(link) => Some((row.key(), link.template().arguments())),
                _ => None,
            });
        if let Some((key, fields)) = arguments {
            if self
                .arguments
                .as_ref()
                .is_some_and(|(previous, _)| *previous == key)
            {
                return;
            }
            self.arguments = Some((
                key,
                editor::argument_fields(fields, &Default::default(), window, cx),
            ));
        } else {
            self.arguments = None;
        }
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
        library: &Entity<Library>,
        images: &mut Images,
        scroll: &ScrollHandle,
        dispatch: &Dispatch,
        cx: &Context<TextItems>,
    ) -> (AnyElement, AnyElement) {
        let library = library.read(cx);
        let selected = self.rows(library, cx).nth(self.selected).cloned();
        let rows = self
            .rows(library, cx)
            .enumerate()
            .map(|(index, row)| {
                let key = row.key();
                let row_item = row.clone();
                let mut label = Row::new(row.name().to_owned())
                    .icon(row.icon(images, size::RESULT_ROW_ICON))
                    .height(form::metrics::ROW_MIN_HEIGHT);
                if let Some(detail) = row.detail() {
                    label = label.subtitle(detail.to_owned());
                }
                if let Some(shortcut) = library.shortcuts.get(&key) {
                    label = label.trailing(form::recorder_key_caps(&shortcut_caps(*shortcut)));
                }
                div()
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
                    .child(label.build())
            })
            .collect::<Vec<_>>();
        let search = div()
            .flex()
            .items_center()
            .gap(px(spacing::MD))
            .child(
                div()
                    .flex_1()
                    .min_w(px(LIST_WIDTH / 2.0))
                    .child(Input::new(&self.query).appearance(false)),
            )
            .children(
                self.arguments
                    .as_ref()
                    .filter(|(_, fields)| !fields.is_empty())
                    .map(|(_, fields)| editor::render_inline(fields)),
            );
        let mut result = div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(spacing::MD))
            .child(search);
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
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            .children(rows),
                    )
                    .child(div().w(px(size::HAIRLINE)).bg(theme::separator()))
                    .children(selected.as_ref().map(|row| preview(row, library, images))),
            );
        }
        let kind = self.kind;
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(spacing::MD))
            .child(super::button(
                "add-text-item",
                kind.add(),
                dispatch,
                move || Request::Create(kind),
            ));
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
                        .label("Actions"),
                )
                .on_open_change(move |open, window, cx| {
                    view.update(cx, |view, cx| view.set_browser_actions(*open, window, cx))
                        .ok();
                })
                .content(move |_, _, _| div().children(popup.clone()));
            bar = bar
                .child(
                    Button::new("open-text-item")
                        .label(menu.primary_title())
                        .small()
                        .primary()
                        .disabled(!row.enabled())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Page::Browse(browser) = &view.page {
                                (view.dispatch)(browser.request(&row, ItemAction::Open, cx), cx);
                            }
                        })),
                )
                .child(actions);
        }
        (result.into_any_element(), bar.into_any_element())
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
            ("Characters", snippet.draft.body.chars().count().to_string()),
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
