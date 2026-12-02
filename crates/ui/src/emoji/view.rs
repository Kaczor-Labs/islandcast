// Ported from Tinycast, Tinycast/Features/Emoji/UI/EmojiGridView.swift and Tinycast/Palette/RootPaletteView.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{Disableable, Selectable, Sizable};
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, MouseButton, SharedString, Window, div, list,
    prelude::*, px,
};
use islandcast_core::emoji::{Action, Paste};

use super::super::{
    HEADER_ZONE, Input, Launcher, PANEL, back_button, frosted, key_caps, page_header, page_search,
    text,
};
use crate::emoji::{Choice, Row, Surface, filter_icon};
use crate::images::Weight;
use crate::theme::{self, font, radius, size, spacing};

const GRID_INSET: f32 = 16.0;
const SECTION_SPACING: f32 = 14.0;
const CATEGORY_MENU_WIDTH: f32 = 220.0;

impl Launcher {
    pub(in crate::launcher) fn emoji_header(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.emoji.session.as_ref()?;
        let filter = session.filter;
        let category_icon = self.images.symbol(
            filter_icon(filter),
            font::MENU_SYMBOL,
            Weight::Medium,
            theme::text_secondary(),
            size::MENU_ICON,
        );
        let chevron = self.images.symbol(
            "chevron.down",
            font::KEY_CAP,
            Weight::Medium,
            theme::text_secondary(),
            size::MENU_ICON,
        );
        let open = session
            .menu
            .as_ref()
            .is_some_and(|menu| menu.surface == Surface::Categories);
        Some(
            page_header()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .child(
                    back_button(&mut self.images, "emoji-back")
                        .on_click(cx.listener(|view, _, window, cx| view.leave_emoji(window, cx))),
                )
                .child(page_search(
                    &self.input,
                    "emoji-search",
                    "Search emoji and symbols",
                ))
                .child(
                    Button::new("emoji-categories")
                        .ghost()
                        .small()
                        .selected(open)
                        .tooltip("Filter by category  ⌘P")
                        .accessibility_label(filter.title())
                        .child(category_icon)
                        .child(filter.title())
                        .child(chevron)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.toggle_emoji_menu(Surface::Categories, window, cx)
                        })),
                )
                .into_any_element(),
        )
    }

    pub(in crate::launcher) fn emoji_primary(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.emoji.session.as_ref()?;
        session.grid.selected()?;
        let button = |id, label: SharedString, chord| {
            Button::new(id)
                .ghost()
                .compact()
                .h(px(size::BAR_BUTTON_HEIGHT))
                .child(
                    text(label, font::BAR, theme::text_primary()).font_weight(FontWeight::MEDIUM),
                )
                .child(key_caps(chord))
        };
        Some(
            frosted(div())
                .flex()
                .items_center()
                .gap(px(spacing::XXS))
                .p(px(spacing::XS))
                .rounded_full()
                .child(
                    button("emoji-paste", session.paste_title.clone(), "↵").on_click(cx.listener(
                        |view, _, window, cx| {
                            view.choose_emoji(
                                Choice::Deliver(Action::Paste(Paste::Close)),
                                window,
                                cx,
                            )
                        },
                    )),
                )
                .child(
                    button("emoji-actions", "Actions".into(), "⌘K").on_click(cx.listener(
                        |view, _, window, cx| view.toggle_emoji_menu(Surface::Actions, window, cx),
                    )),
                )
                .into_any_element(),
        )
    }

    pub(in crate::launcher) fn emoji_list(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let grid = &self.emoji.session.as_ref()?.grid;
        let body = if !grid.empty_message().is_empty() {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(text(
                    grid.empty_message(),
                    font::ROW_TITLE,
                    theme::text_secondary(),
                ))
                .into_any_element()
        } else {
            let rows = grid.rows();
            let this = cx.weak_entity();
            list(grid.list.clone(), move |index, _, cx| {
                let Some(view) = this.upgrade() else {
                    return div().into_any_element();
                };
                let launcher = view.read(cx);
                let Some(session) = &launcher.emoji.session else {
                    return div().into_any_element();
                };
                match rows.get(index) {
                    Some(Row::Heading(group, count)) => div()
                        .flex()
                        .items_center()
                        .gap(px(spacing::SM))
                        .pt(px(if index == 0 {
                            spacing::XS
                        } else {
                            SECTION_SPACING
                        }))
                        .pb(px(spacing::MD))
                        .child(
                            text(group.title(), font::SECTION_HEADER, theme::text_secondary())
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(text(
                            count.to_string(),
                            font::SECTION_HEADER,
                            theme::text_tertiary(),
                        ))
                        .into_any_element(),
                    Some(Row::Cells {
                        group,
                        entries,
                        last,
                    }) => {
                        let columns = session.grid.columns.count() as f32;
                        let side =
                            (PANEL.0 - 2.0 * GRID_INSET - (columns - 1.0) * spacing::MD) / columns;
                        let tone = launcher.emoji.preferences.tone;
                        div()
                            .flex()
                            .gap(px(spacing::MD))
                            .when(!last, |row| row.pb(px(spacing::MD)))
                            .children(
                                session
                                    .grid
                                    .entries(entries.clone())
                                    .iter()
                                    .enumerate()
                                    .map(|(column, entry)| {
                                        let index = entries.start + column;
                                        let glyph = entry.display(tone).into_owned();
                                        let id = SharedString::from(format!(
                                            "{}-{}",
                                            group.title(),
                                            entry.glyph()
                                        ));
                                        let selected = index == session.grid.selection();
                                        let (click, right) = (this.clone(), this.clone());
                                        div()
                                            .id(id)
                                            .flex_none()
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                move |_, window, cx| {
                                                    right
                                                        .update(cx, |view, cx| {
                                                            view.emoji_cell(
                                                                index,
                                                                CellClick::Actions,
                                                                window,
                                                                cx,
                                                            )
                                                        })
                                                        .ok();
                                                },
                                            )
                                            .child(
                                                Button::new("glyph")
                                                    .ghost()
                                                    .compact()
                                                    .selected(selected)
                                                    .w(px(side))
                                                    .h(px(side))
                                                    .bg(if selected {
                                                        theme::selection()
                                                    } else {
                                                        theme::row_hover()
                                                    })
                                                    .accessibility_label(entry.name())
                                                    .child(
                                                        div()
                                                            .text_size(px(
                                                                (side * 0.48).clamp(30.0, 52.0)
                                                            ))
                                                            .child(glyph),
                                                    )
                                                    .on_click(
                                                        move |event: &ClickEvent, window, cx| {
                                                            let action = if event.click_count() >= 2
                                                            {
                                                                CellClick::Paste
                                                            } else {
                                                                CellClick::Select
                                                            };
                                                            click
                                                                .update(cx, |view, cx| {
                                                                    view.emoji_cell(
                                                                        index, action, window, cx,
                                                                    )
                                                                })
                                                                .ok();
                                                        },
                                                    ),
                                            )
                                    }),
                            )
                            .into_any_element()
                    }
                    None => div().into_any_element(),
                }
            })
            .size_full()
            .into_any_element()
        };
        Some(
            div()
                .absolute()
                .top(px(HEADER_ZONE + spacing::XS))
                .bottom(px(size::BOTTOM_BAR_HEIGHT))
                .left(px(GRID_INSET))
                .right(px(GRID_INSET))
                .flex()
                .flex_col()
                .when_some(self.emoji.storage_warning, |view, warning| {
                    view.child(
                        div()
                            .id("emoji-storage-warning")
                            .test_support()
                            .role(gpui_kit::accesskit::Role::Status)
                            .aria_label(warning)
                            .flex_none()
                            .mb(px(spacing::SM))
                            .px(px(spacing::SM))
                            .py(px(spacing::XS))
                            .rounded(px(radius::ROW))
                            .bg(theme::control_surface())
                            .child(text(warning, font::ROW_TITLE, theme::text_primary())),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(body)
                        .when(grid.empty_message().is_empty(), |view| {
                            view.child(Scrollbar::vertical(&grid.list))
                        }),
                )
                .into_any_element(),
        )
    }

    fn emoji_cell(
        &mut self,
        index: usize,
        action: CellClick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.emoji.session.as_mut() else {
            return;
        };
        session.grid.select(index);
        match action {
            CellClick::Select => self.sync(window, cx),
            CellClick::Paste => {
                self.choose_emoji(Choice::Deliver(Action::Paste(Paste::Close)), window, cx)
            }
            CellClick::Actions => {
                self.close_emoji_menu();
                self.toggle_emoji_menu(Surface::Actions, window, cx);
            }
        }
    }

    pub(in crate::launcher) fn emoji_menu(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.emoji.session.as_ref()?;
        let menu = session.menu.as_ref()?;
        let categories = menu.surface == Surface::Categories;
        let search = Input::new(&self.menu_input)
            .id("emoji-menu-search")
            .aria_label(if categories {
                "Search categories"
            } else {
                "Search for actions"
            })
            .appearance(false)
            .h(px(size::MENU_ROW_HEIGHT))
            .px(px(18.0))
            .text_size(px(font::MENU_ROW));
        let menu_rows = menu.items(&self.emoji, session);
        let header = if categories {
            None
        } else {
            session.grid.selected().map(|entry| {
                entry
                    .name()
                    .split_whitespace()
                    .map(|word| {
                        let mut letters = word.chars();
                        letters
                            .next()
                            .into_iter()
                            .flat_map(char::to_uppercase)
                            .chain(letters)
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        };
        let icon_path = session.paste_icon_path.as_deref();
        let hairline = 1.0 / window.scale_factor();
        let mut rows = Vec::new();
        if menu_rows.is_empty() {
            rows.push(
                div()
                    .h(px(size::MENU_ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(text("No Results", font::MENU_ROW, theme::text_tertiary()))
                    .into_any_element(),
            );
        }
        for (row, item) in menu_rows.into_iter().enumerate() {
            let symbol = if matches!(item.choice, Choice::Deliver(Action::Paste(_)))
                && icon_path.is_some()
            {
                self.images
                    .file_icon(icon_path.unwrap_or_default(), size::MENU_ICON)
            } else {
                self.images.symbol(
                    item.icon,
                    font::MENU_SYMBOL,
                    Weight::Medium,
                    theme::menu_symbol(),
                    size::MENU_ICON,
                )
            };
            let button = Button::new(("emoji-menu-item", row))
                .ghost()
                .compact()
                .w_full()
                .h(px(size::MENU_ROW_HEIGHT))
                .selected(row == menu.selection)
                .disabled(!item.enabled)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(spacing::MD))
                        .w_full()
                        .child(symbol)
                        .child(text(item.title, font::MENU_ROW, theme::text_primary()))
                        .child(div().flex_1())
                        .when(!item.chord.is_empty(), |this| {
                            this.child(key_caps(item.chord))
                        }),
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.activate_emoji_menu_row(row, window, cx)
                }));
            rows.push(
                div()
                    .id(("emoji-menu-row", row))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .when(row > 0 && item.separator, |line| {
                        line.child(
                            div()
                                .mx(px(spacing::MD))
                                .my(px(spacing::MD))
                                .h(px(hairline))
                                .bg(theme::separator()),
                        )
                    })
                    .when(!item.enabled, |line| line.opacity(0.45))
                    .child(button)
                    .on_mouse_move(cx.listener(move |view, _, _, cx| {
                        if item.enabled
                            && let Some(menu) = view
                                .emoji
                                .session
                                .as_mut()
                                .and_then(|session| session.menu.as_mut())
                            && menu.selection != row
                        {
                            menu.selection = row;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            );
        }
        let list = div()
            .id("emoji-menu-rows")
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .max_h(px((size::MENU_ROW_HEIGHT + size::MENU_ROW_SPACING) * 5.5))
            .flex()
            .flex_col()
            .gap(px(size::MENU_ROW_SPACING))
            .children(rows);
        let surface = div()
            .id("emoji-menu")
            .occlude()
            .absolute()
            .flex()
            .flex_col()
            .rounded(px(radius::MENU_PANEL))
            .bg(theme::menu_surface())
            .border_1()
            .border_color(theme::white(0.12))
            .shadow_lg();
        let surface = if categories {
            surface
                .top(px(HEADER_ZONE))
                .right(px(size::HEADER_GUTTER))
                .w(px(CATEGORY_MENU_WIDTH))
                .child(search)
                .child(div().h(px(hairline)).bg(theme::separator()))
                .child(div().p(px(spacing::MD)).child(list))
        } else {
            surface
                .bottom(px((size::BOTTOM_BAR_HEIGHT - size::MENU_BUTTON) / 2.0))
                .right(px(spacing::MD))
                .rounded_br(px(size::MENU_BUTTON / 2.0))
                .w(px(size::ACTION_MENU_WIDTH))
                .child(
                    div()
                        .p(px(spacing::MD))
                        .children(header.map(|title| {
                            text(title, font::SECTION_HEADER, theme::text_secondary())
                                .font_weight(FontWeight::MEDIUM)
                                .px(px(spacing::LG))
                                .pb(px(spacing::XS))
                        }))
                        .child(list),
                )
                .child(div().h(px(hairline)).bg(theme::separator()))
                .child(search)
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("emoji-menu-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|view, _, window, cx| {
                                view.close_emoji_menu();
                                view.sync(window, cx);
                            }),
                        ),
                )
                .child(surface)
                .into_any_element(),
        )
    }
}

enum CellClick {
    Select,
    Paste,
    Actions,
}
