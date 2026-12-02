// Ported from Tinycast, Tinycast/Features/Quicklinks/UI/QuicklinkEditorView.swift and
// Tinycast/Features/Snippets/UI/{SnippetEditorView,SnippetArgumentFields}.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, Window, div, prelude::*,
    px,
};
use islandcast_core::text_items::{
    placeholders::{Argument, Arguments},
    quicklinks, snippets,
};

use super::{Library, Request, TextItems};
use crate::form;
use crate::theme::{self, font, spacing};

const LINK_TOKENS: &[(&str, &str)] = &[
    ("Argument", "{argument}"),
    ("Named Argument", "{argument name=\"Query\"}"),
    ("Clipboard", "{clipboard}"),
    ("Selected Text", "{selection}"),
    ("Date", "{date}"),
    ("Time", "{time}"),
    ("Date & Time", "{datetime}"),
    ("Custom Date Format", "{date format=\"yyyy-MM-dd\"}"),
    ("UUID", "{uuid}"),
];

const SNIPPET_TOKENS: &[(&str, &str)] = &[
    ("{cursor}", "{cursor}"),
    ("{clipboard}", "{clipboard}"),
    ("{selection}", "{selection}"),
    ("{uuid}", "{uuid}"),
    ("{date}", "{date}"),
    ("{time}", "{time}"),
    ("{datetime}", "{datetime}"),
    ("{day}", "{day}"),
    ("{argument name=\"Name\"}", "{argument name=\"Name\"}"),
    ("{snippet name=\"Name\"}", "{snippet name=\"Name\"}"),
];

const SYMBOLS: &[&str] = &[
    "globe",
    "folder",
    "doc.text",
    "link",
    "star",
    "bookmark",
    "magnifyingglass",
    "cart",
    "envelope",
    "message",
    "calendar",
    "clock",
    "checklist",
    "chart.bar",
    "hammer",
    "wrench",
    "ladybug",
    "terminal",
    "chevron.left.forwardslash.chevron.right",
    "cloud",
    "server.rack",
    "lock",
    "person.2",
    "building.2",
    "graduationcap",
    "book",
    "music.note",
    "play.rectangle",
    "photo",
    "paintbrush",
    "creditcard",
    "map",
];

#[derive(Clone)]
pub(super) enum Editor {
    Link {
        id: Option<quicklinks::Id>,
        draft: Rc<RefCell<quicklinks::Draft>>,
        name: Entity<InputState>,
        link: Entity<InputState>,
    },
    Snippet {
        original: Option<snippets::Snippet>,
        draft: Rc<RefCell<snippets::Draft>>,
        name: Entity<InputState>,
        keyword: Entity<InputState>,
        body: Entity<TextareaState>,
    },
}

pub(super) fn input<V: 'static>(
    value: &str,
    placeholder: &str,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder.to_owned())
            .default_value(value.to_owned())
    })
}

impl Editor {
    pub fn link(
        row: Option<quicklinks::Quicklink>,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) -> Self {
        let (id, draft) = row.map_or_else(
            || (None, quicklinks::Draft::default()),
            |row| (Some(row.id), row.draft),
        );
        let name = input(&draft.name, "Search GitHub", window, cx);
        let link = input(&draft.link, "", window, cx);
        link.update(cx, |input, cx| input.focus(window, cx));
        cx.subscribe(&link, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        Self::Link {
            id,
            draft: Rc::new(RefCell::new(draft)),
            name,
            link,
        }
    }

    pub fn snippet(
        original: Option<snippets::Snippet>,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) -> Self {
        let draft = original
            .as_ref()
            .map(|row| row.draft.clone())
            .unwrap_or_default();
        Self::snippet_draft(original, draft, window, cx)
    }

    pub fn new_snippet(body: String, window: &mut Window, cx: &mut Context<TextItems>) -> Self {
        let draft = snippets::Draft {
            body,
            ..snippets::Draft::default()
        };
        Self::snippet_draft(None, draft, window, cx)
    }

    fn snippet_draft(
        original: Option<snippets::Snippet>,
        draft: snippets::Draft,
        window: &mut Window,
        cx: &mut Context<TextItems>,
    ) -> Self {
        let name = input(&draft.name, "Snippet name", window, cx);
        let keyword = input(
            draft.keyword.as_deref().unwrap_or_default(),
            "Optional, for example !notes",
            window,
            cx,
        );
        let body = cx.new(|cx| TextareaState::new(window, cx).default_value(draft.body.clone()));
        body.update(cx, |body, cx| body.focus(window, cx));
        cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        Self::Snippet {
            original,
            draft: Rc::new(RefCell::new(draft)),
            name,
            keyword,
            body,
        }
    }

    pub fn request(&self, cx: &App) -> Request {
        match self {
            Self::Link {
                id,
                draft,
                name,
                link,
            } => {
                let mut draft = draft.borrow().clone();
                draft.name = name.read(cx).value().to_string();
                draft.link = link.read(cx).value().to_string();
                Request::SaveLink(id.clone(), draft)
            }
            Self::Snippet {
                original,
                draft,
                name,
                keyword,
                body,
            } => {
                let mut draft = draft.borrow().clone();
                draft.name = name.read(cx).value().to_string();
                let keyword = keyword.read(cx).value().to_string();
                draft.keyword = (!keyword.trim().is_empty()).then_some(keyword);
                draft.body = body.read(cx).value().to_string();
                Request::SaveSnippet(original.clone(), draft)
            }
        }
    }

    pub fn can_save(&self, cx: &App) -> bool {
        match self {
            Self::Link { name, link, .. } => {
                !name.read(cx).value().trim().is_empty() && !link.read(cx).value().trim().is_empty()
            }
            Self::Snippet { name, .. } => !name.read(cx).value().trim().is_empty(),
        }
    }

    pub fn render(&self, library: &Library, cx: &Context<TextItems>) -> AnyElement {
        let form = div().flex().flex_col().gap(px(spacing::SM));
        let content = match self {
            Self::Link {
                draft, name, link, ..
            } => {
                let owner = cx.entity();
                let draft_values = draft.borrow();
                let shown = draft_values.show_in_root;
                let pinned = draft_values.pinned;
                let icon = draft_values.icon.clone();
                let app = draft_values.bundle_id.clone();
                let current = link.read(cx).value();
                let preview = if current.trim().is_empty() {
                    String::new()
                } else if current.contains('{') && current.contains('}') {
                    "Resolved when you open it — placeholders are filled in first.".into()
                } else {
                    let home = std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_default();
                    if quicklinks::Destination::resolve(&current, &home).is_some() {
                        current.to_string()
                    } else {
                        "This doesn't look like a URL, file path, or deeplink.".into()
                    }
                };
                let insert = link.clone();
                let menu = token_menu(LINK_TOKENS, move |token, window, cx| {
                    insert.update(cx, |input, cx| {
                        input.replace(token, window, cx);
                        input.focus(window, cx);
                    });
                });
                let icons = std::iter::once(("Automatic".into(), None))
                    .chain(
                        SYMBOLS
                            .iter()
                            .map(|symbol| (symbol.to_string(), Some(symbol.to_string()))),
                    )
                    .collect();
                let app_name = library
                    .applications
                    .iter()
                    .find(|(_, id)| Some(id) == app.as_ref())
                    .map(|(name, _)| name.clone())
                    .or(app)
                    .unwrap_or_else(|| "Default app".into());
                let apps = std::iter::once(("Default app".into(), None))
                    .chain(
                        library
                            .applications
                            .iter()
                            .map(|(name, id)| (name.clone(), Some(id.clone()))),
                    )
                    .collect();
                form.mx_auto()
                    .w(px(480.0))
                    .pt(px(spacing::MD))
                    .gap(px(20.0))
                    .child(link_field(
                        "Link",
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(spacing::MD))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .h(px(90.0))
                                    .rounded(px(theme::radius::ROW))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::control_surface())
                                    .child(Input::new(link).appearance(false).small())
                                    .child(div().flex_1())
                                    .child(
                                        div()
                                            .flex()
                                            .justify_end()
                                            .px(px(spacing::SM))
                                            .pb(px(spacing::XS))
                                            .child(menu),
                                    ),
                            )
                            .when(!preview.is_empty(), |field| {
                                field.child(
                                    form::text(
                                        preview,
                                        font::ROW_TRAILING,
                                        theme::text_secondary(),
                                    )
                                    .text_ellipsis(),
                                )
                            }),
                    ))
                    .child(link_field(
                        "Name & Icon",
                        div()
                            .flex()
                            .gap(px(spacing::MD))
                            .child(div().flex_1().child(Input::new(name).small()))
                            .child(choice(
                                "quicklink-icon",
                                icon.unwrap_or_else(|| "Automatic".into()),
                                icons,
                                {
                                    let (owner, draft) = (owner.clone(), draft.clone());
                                    move |value, cx| {
                                        draft.borrow_mut().icon = value;
                                        owner.update(cx, |_, cx| cx.notify());
                                    }
                                },
                            )),
                    ))
                    .child(link_field(
                        "Open With",
                        choice("quicklink-app", app_name, apps, {
                            let (owner, draft) = (owner.clone(), draft.clone());
                            move |value, cx| {
                                draft.borrow_mut().bundle_id = value;
                                owner.update(cx, |_, cx| cx.notify());
                            }
                        }),
                    ))
                    .child(link_field(
                        "",
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(spacing::LG))
                            .child(toggle(
                                "quicklink-in-root",
                                "Show in root search",
                                "List this quicklink alongside apps and commands.",
                                shown,
                                {
                                    let (owner, draft) = (owner.clone(), draft.clone());
                                    move |value, _, cx| {
                                        draft.borrow_mut().show_in_root = value;
                                        owner.update(cx, |_, cx| cx.notify());
                                    }
                                },
                            ))
                            .child(toggle(
                                "quicklink-pin",
                                "Pin to top",
                                "Keep it above the other quicklinks.",
                                pinned,
                                {
                                    let draft = draft.clone();
                                    move |value, _, cx| {
                                        draft.borrow_mut().pinned = value;
                                        owner.update(cx, |_, cx| cx.notify());
                                    }
                                },
                            )),
                    ))
            }
            Self::Snippet {
                draft,
                name,
                keyword,
                body,
                ..
            } => {
                let (enabled, confirm) = {
                    let draft = draft.borrow();
                    (draft.enabled, draft.confirm)
                };
                let owner = cx.entity();
                let insert = body.clone();
                let template = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(spacing::MD))
                    .child(field(
                        "Snippet",
                        div()
                            .flex()
                            .flex_col()
                            .rounded(px(theme::radius::ROW))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::control_surface())
                            .child(Textarea::new(body).appearance(false).h(px(246.0)))
                            .child(div().px(px(spacing::SM)).pb(px(spacing::XS)).child(
                                token_menu(SNIPPET_TOKENS, move |token, window, cx| {
                                    insert.update(cx, |input, cx| {
                                        input.replace(token, window, cx);
                                        input.focus(window, cx);
                                    });
                                }),
                            )),
                    ))
                    .child(
                        form::text(
                            "Use placeholders for the clipboard, current date, arguments and more.",
                            font::ROW_TRAILING,
                            theme::text_secondary(),
                        )
                        .whitespace_normal(),
                    );
                let properties = form
                    .flex_1()
                    .min_w_0()
                    .gap(px(20.0))
                    .child(field("Name", Input::new(name).small()))
                    .child(field("Keyword", Input::new(keyword).small()))
                    .child(toggle(
                        "snippet-enabled",
                        "Enabled",
                        "Disabled snippets cannot be expanded.",
                        enabled,
                        {
                            let (owner, draft) = (owner.clone(), draft.clone());
                            move |value, _, cx| {
                                draft.borrow_mut().enabled = value;
                                owner.update(cx, |_, cx| cx.notify());
                            }
                        },
                    ))
                    .child(toggle(
                        "snippet-confirm",
                        "Show confirmation",
                        "Confirm on screen after this snippet is inserted.",
                        confirm,
                        {
                            let draft = draft.clone();
                            move |value, _, cx| {
                                draft.borrow_mut().confirm = value;
                                owner.update(cx, |_, cx| cx.notify());
                            }
                        },
                    ));
                div()
                    .flex()
                    .items_start()
                    .gap(px(20.0))
                    .px(px(48.0))
                    .pt(px(spacing::MD))
                    .child(template)
                    .child(properties)
            }
        };
        content.into_any_element()
    }
}

fn field(label: impl Into<gpui_kit::SharedString>, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(spacing::MD))
        .child(form::text(
            label,
            font::SECTION_HEADER,
            theme::text_secondary(),
        ))
        .child(control)
        .into_any_element()
}

fn link_field(label: &'static str, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(20.0))
        .child(
            form::text(label, font::SECTION_HEADER, theme::text_secondary())
                .w(px(100.0))
                .flex_none()
                .text_right()
                .pt(px(spacing::MD)),
        )
        .child(div().flex_1().min_w_0().child(control))
        .into_any_element()
}

fn toggle(
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    checked: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(spacing::XS))
        .child(form::checkbox(id, title, checked, on_change))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(spacing::XXS))
                .child(form::text(title, font::ROW_TITLE, theme::text_primary()))
                .child(
                    form::text(detail, font::ROW_TRAILING, theme::text_secondary())
                        .whitespace_normal(),
                ),
        )
        .into_any_element()
}

fn token_menu(
    tokens: &'static [(&'static str, &'static str)],
    insert: impl Fn(&'static str, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let insert = Rc::new(insert);
    Button::new("placeholders")
        .small()
        .ghost()
        .label("Insert Placeholder")
        .dropdown_menu(move |menu, _, _| {
            tokens.iter().fold(menu, |menu, &(label, token)| {
                let insert = insert.clone();
                menu.item(
                    PopupMenuItem::new(label)
                        .on_click(move |_, window, cx| insert(token, window, cx)),
                )
            })
        })
}

fn choice(
    id: impl Into<gpui_kit::ElementId>,
    label: String,
    options: Vec<(String, Option<String>)>,
    choose: impl Fn(Option<String>, &mut App) + 'static,
) -> impl IntoElement {
    let choose = Rc::new(choose);
    Button::new(id)
        .small()
        .outline()
        .label(label)
        .dropdown_menu(move |menu, _, _| {
            options.iter().fold(menu, |menu, (label, value)| {
                let (choose, value) = (choose.clone(), value.clone());
                menu.item(
                    PopupMenuItem::new(label.clone())
                        .on_click(move |_, _, cx| choose(value.clone(), cx)),
                )
            })
        })
}

#[derive(Clone)]
pub(super) struct ArgumentField {
    argument: Argument,
    pub(super) input: Entity<InputState>,
    pub(super) options_focus: Option<FocusHandle>,
    choice_only: bool,
}

pub(super) fn arguments(
    fields: Vec<Argument>,
    values: &Arguments,
    first_option: bool,
    window: &mut Window,
    cx: &mut Context<TextItems>,
) -> Vec<ArgumentField> {
    let fields = argument_fields(fields, values, first_option, window, cx);
    if let Some(first) = fields.first() {
        first.input.update(cx, |input, cx| input.focus(window, cx));
    }
    fields
}

/// `first_option`: a snippet choice starts on its first option; a Quicklink field starts blank
/// and a blank one takes its occurrence's default
/// (Tinycast/Features/Quicklinks/UI/QuicklinkArgumentsAccessory.swift:52-67).
pub(super) fn argument_fields(
    fields: Vec<Argument>,
    values: &Arguments,
    first_option: bool,
    window: &mut Window,
    cx: &mut Context<TextItems>,
) -> Vec<ArgumentField> {
    fields
        .into_iter()
        .map(|argument| {
            // An options list has no empty state, so it starts on its first choice
            // (Tinycast/Features/Snippets/UI/SnippetArgumentsState.swift:17-18).
            let preferred = values
                .get(&argument.name)
                .map(String::as_str)
                .or(argument.default.as_deref());
            let first_choice = argument.options.first().filter(|_| first_option);
            let value = match first_choice {
                Some(first) => preferred
                    .filter(|value| argument.options.iter().any(|option| option == *value))
                    .unwrap_or(first),
                None => preferred.unwrap_or_default(),
            };
            let input = input(value, &argument.name, window, cx);
            let options_focus =
                (!argument.options.is_empty()).then(|| cx.focus_handle().tab_stop(true));
            let choice_only = first_choice.is_some();
            ArgumentField {
                argument,
                input,
                options_focus,
                choice_only,
            }
        })
        .collect::<Vec<_>>()
}

/// The input of the first field asking for one of `arguments`.
pub(super) fn first_field_of(
    fields: &[ArgumentField],
    arguments: &[Argument],
) -> Option<Entity<InputState>> {
    fields
        .iter()
        .find(|field| {
            arguments
                .iter()
                .any(|argument| argument.name == field.argument.name)
        })
        .map(|field| field.input.clone())
}

/// Whether an input method is still composing text in one of the fields.
pub(super) fn composing(fields: &[ArgumentField], cx: &App) -> bool {
    fields
        .iter()
        .any(|field| field.input.read(cx).is_composing())
}

pub(super) fn argument_focused(fields: &[ArgumentField], window: &Window, cx: &App) -> bool {
    option_focused(fields, window)
        || fields
            .iter()
            .any(|field| field.input.read(cx).focus_handle(cx).is_focused(window))
}

pub(super) fn option_focused(fields: &[ArgumentField], window: &Window) -> bool {
    fields
        .iter()
        .filter_map(|field| field.options_focus.as_ref())
        .any(|focus| focus.is_focused(window))
}

pub(super) fn values(fields: &[ArgumentField], cx: &App) -> Arguments {
    fields
        .iter()
        .map(|field| {
            (
                field.argument.name.clone(),
                field.input.read(cx).value().to_string(),
            )
        })
        .collect()
}

pub(super) fn render_inline(fields: &[ArgumentField]) -> AnyElement {
    div()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .gap(px(spacing::SM))
        .children(fields.iter().map(|field| {
            div()
                .flex_none()
                .w(px(106.0))
                .child(argument_control(field))
        }))
        .into_any_element()
}

pub(super) fn render_arguments(fields: &[ArgumentField]) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(spacing::LG))
        .children(
            fields
                .iter()
                .map(|state| field(state.argument.name.clone(), argument_control(state))),
        )
        .into_any_element()
}

fn argument_control(state: &ArgumentField) -> impl IntoElement {
    let input = &state.input;
    let options = &state.argument.options;
    let label = state.argument.name.clone();
    div()
        .flex()
        .items_center()
        .gap(px(spacing::MD))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(input)
                    .small()
                    .readonly(state.choice_only)
                    .aria_label(label.clone()),
            ),
        )
        .when_some(state.options_focus.as_ref(), |control, focus| {
            let input = input.clone();
            control.child(
                Button::new(format!("argument-options-{label}"))
                    .track_focus(focus)
                    .small()
                    .ghost()
                    .label("Options")
                    .dropdown_menu({
                        let options = options.clone();
                        move |menu, _, _| {
                            options.iter().fold(menu, |menu, value| {
                                let (input, value) = (input.clone(), value.clone());
                                menu.item(PopupMenuItem::new(value.clone()).on_click(
                                    move |_, window, cx| {
                                        input.update(cx, |input, cx| {
                                            input.set_value(value.clone(), window, cx)
                                        });
                                    },
                                ))
                            })
                        }
                    }),
            )
        })
}
