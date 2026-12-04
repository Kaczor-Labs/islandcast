// Ported from Tinycast, Tinycast/Features/Calculator/UI/CalculatorHistoryView.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// Script form and output follow CustomCommandEditorView.swift and CommandOutputView.swift.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Entity, EventEmitter, FontWeight, ScrollHandle,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::downloads_extras::{
    inline::HistoryEntry,
    scripts::{self, Draft},
};

use super::{Intent, Snapshot};
use crate::form::{self, Row, text};
use crate::images::Images;
use crate::launcher::{back_button, frosted, key_caps, page_header, page_search};
use crate::theme::{self, font, radius, size, spacing};

/// A surface that replaces root search within the launcher panel.
#[derive(Clone, Debug)]
pub enum Screen {
    History,
    Editor(Option<scripts::Row>),
    Arguments(scripts::Row),
    Output(scripts::Id, String),
}

type DraftOption = (&'static str, bool, fn(&mut Draft) -> &mut bool);

struct Editor {
    id: Option<scripts::Id>,
    draft: Draft,
    error: Option<&'static str>,
    arguments: Vec<(Entity<InputState>, bool)>,
    name: Entity<InputState>,
    command: Entity<TextareaState>,
    folder: Entity<InputState>,
    timeout: Entity<InputState>,
}

/// A launcher child with its own inputs and scroll position.
pub struct Panel {
    screen: Screen,
    images: Images,
    scroll: ScrollHandle,
    search: Option<Entity<InputState>>,
    history_selection: usize,
    _history_keys: Option<Subscription>,
    editor: Option<Editor>,
    arguments: Vec<Entity<InputState>>,
    _state: Subscription,
    _search: Option<Subscription>,
    _argument_changes: Vec<Subscription>,
}

impl EventEmitter<Intent> for Panel {}

impl Panel {
    /// Creates controls once per presentation.
    pub fn new(
        screen: Screen,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = match &screen {
            Screen::Editor(row) => {
                let draft = row
                    .as_ref()
                    .map(|row| row.draft.clone())
                    .unwrap_or_default();
                let id = row.as_ref().map(|row| row.id);
                let name = input(&draft.name, window, cx);
                let folder = input(&draft.folder, window, cx);
                let timeout = input(&draft.timeout_minutes.to_string(), window, cx);
                let command = cx.new(|cx| {
                    let mut area = TextareaState::new(window, cx).rows(5);
                    area.set_value(draft.script.clone(), window, cx);
                    area
                });
                let arguments = draft
                    .arguments
                    .iter()
                    .map(|arg| (input(&arg.name, window, cx), arg.optional))
                    .collect();
                name.update(cx, |field, cx| field.focus(window, cx));
                Some(Editor {
                    id,
                    draft,
                    error: None,
                    name,
                    command,
                    folder,
                    timeout,
                    arguments,
                })
            }
            _ => None,
        };
        let arguments: Vec<_> = match &screen {
            Screen::Arguments(row) => row
                .draft
                .arguments
                .iter()
                .map(|_| input("", window, cx))
                .collect(),
            _ => Vec::new(),
        };
        if let Some(first) = arguments.first() {
            first.update(cx, |field, cx| field.focus(window, cx));
        }
        let search = matches!(screen, Screen::History).then(|| {
            let search = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Do math, convert units, or search your past calculations…")
            });
            search.update(cx, |field, cx| field.focus(window, cx));
            search
        });
        let changed = search.as_ref().map(|search| {
            cx.subscribe(search, |view, _, event, cx| match event {
                InputEvent::Change => {
                    view.history_selection = 0;
                    view.scroll.scroll_to_item(0);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let Some(state) = cx.try_global::<Snapshot>() else {
                        return;
                    };
                    let query = view.search.as_ref().map(|field| field.read(cx).value());
                    let value = history_rows(state, query.as_deref().unwrap_or_default())
                        .nth(view.history_selection)
                        .map(|row| state.number_format.localized(&row.copy_text()));
                    if let Some(value) = value {
                        copy_history_answer(value, cx);
                    }
                }
                _ => {}
            })
        });
        let history_keys = search.as_ref().map(|search| {
            let this = cx.weak_entity();
            let search = search.clone();
            let panel = window.window_handle();
            cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() != panel
                    || event.keystroke.modifiers != Default::default()
                    || search.read(cx).is_composing()
                {
                    return;
                }
                let delta = match event.keystroke.key.as_str() {
                    "up" => -1,
                    "down" => 1,
                    _ => return,
                };
                let _ = this.update(cx, |view, cx| {
                    let Some(state) = cx.try_global::<Snapshot>() else {
                        return;
                    };
                    let count = history_rows(state, &search.read(cx).value()).count();
                    view.history_selection = view
                        .history_selection
                        .saturating_add_signed(delta)
                        .min(count.saturating_sub(1));
                    view.scroll.scroll_to_item(view.history_selection);
                    cx.stop_propagation();
                    cx.notify();
                });
            })
        });
        let argument_changes = arguments
            .iter()
            .map(|field| {
                cx.subscribe(field, |_, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            screen,
            images,
            scroll: ScrollHandle::new(),
            editor,
            arguments,
            search,
            history_selection: 0,
            _history_keys: history_keys,
            _state: cx.observe_global::<Snapshot>(|_, cx| cx.notify()),
            _search: changed,
            _argument_changes: argument_changes,
        }
    }

    fn header(&mut self, title: &str, cx: &Context<Self>) -> AnyElement {
        if let Some(search) = &self.search {
            return page_header()
                .child(
                    back_button(&mut self.images, "extras-back")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::ClosePanel))),
                )
                .child(page_search(
                    search,
                    "calculator-history-search",
                    "Search past calculations",
                ))
                .into_any_element();
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing::MD))
            .p(px(spacing::XL))
            .border_b_1()
            .border_color(theme::separator())
            .child(
                Button::new("extras-back")
                    .label("Back")
                    .small()
                    .outline()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::ClosePanel))),
            )
            .child(text(
                title.to_owned(),
                font::ROW_TITLE,
                theme::text_primary(),
            ))
            .into_any_element()
    }

    fn history(&mut self, state: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let query = self
            .search
            .as_ref()
            .map(|field| field.read(cx).value())
            .unwrap_or_default();
        let format = state.number_format;
        let mut selected_answer = None;
        let rows: Vec<_> = history_rows(state, &query)
            .enumerate()
            .map(|(index, row)| {
                let expression = format.localized_expression(&row.expression);
                let result = format.localized(&row.result);
                let copy = format.localized(&row.copy_text());
                let selected = self.history_selection == index;
                if selected {
                    selected_answer = Some(copy.clone());
                }
                div()
                    .id(("calculation", index))
                    .flex()
                    .items_center()
                    .h(px(38.0))
                    .px(px(spacing::MD))
                    .gap(px(spacing::LG))
                    .rounded(px(radius::ROW))
                    .when(selected, |row| row.bg(theme::selection()))
                    .child(
                        self.images.row_tile(
                            islandcast_core::downloads_extras::commands::Builtin::CalculatorHistory
                                .symbol(),
                            islandcast_core::downloads_extras::commands::Builtin::CalculatorHistory
                                .tint(),
                            size::RESULT_ROW_ICON,
                        ),
                    )
                    .child(
                        text(expression, font::ROW_TITLE, theme::text_secondary())
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis(),
                    )
                    .child(div().flex_1())
                    .child(
                        text(result, font::ROW_TITLE, theme::text_primary())
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .on_click(
                        cx.listener(move |view, event: &gpui_kit::ClickEvent, _, cx| {
                            view.history_selection = index;
                            if event.click_count() > 1 {
                                copy_history_answer(copy.clone(), cx);
                            }
                            cx.notify();
                        }),
                    )
            })
            .collect();
        let body = if rows.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(text(
                    "No calculations found",
                    font::ROW_TITLE,
                    theme::text_secondary(),
                ))
                .into_any_element()
        } else {
            div()
                .id("calculator-history")
                .flex_1()
                .min_h_0()
                .px(px(spacing::MD))
                .pt(px(spacing::XS))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children(rows)
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .px(px(spacing::MD))
                    .h(px(size::BOTTOM_BAR_HEIGHT))
                    .children(selected_answer.map(|answer| {
                        frosted(div()).rounded_full().p(px(spacing::XS)).child(
                            Button::new("copy-history-answer")
                                .ghost()
                                .small()
                                .label("Copy Answer")
                                .child(key_caps("↵"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    copy_history_answer(answer.clone(), cx)
                                })),
                        )
                    })),
            )
            .into_any_element()
    }

    fn edit(&self, editor: &Editor, cx: &Context<Self>) -> AnyElement {
        let header = form::section(
            None,
            vec![
                Row::new("Name")
                    .trailing(Input::new(&editor.name).w(px(300.0)))
                    .build(),
            ],
        );
        let command = div()
            .flex()
            .flex_col()
            .gap(px(spacing::SM))
            .child(text("Command", font::ROW_TITLE, theme::text_primary()))
            .child(Textarea::new(&editor.command).w_full())
            .into_any_element();
        let working = form::section(
            None,
            vec![
                Row::new("Run In")
                    .subtitle("Leave empty for your home folder.")
                    .trailing(Input::new(&editor.folder).w(px(235.0)))
                    .build(),
                Row::new("Timeout (minutes)")
                    .trailing(Input::new(&editor.timeout).w(px(100.0)))
                    .build(),
            ],
        );
        let mut arguments: Vec<_> = editor
            .arguments
            .iter()
            .enumerate()
            .map(|(index, (arg, optional))| {
                let this = cx.weak_entity();
                Row::new(format!("${}", index + 1))
                    .trailing(Input::new(arg).w(px(215.0)))
                    .trailing(form::checkbox(
                        ("argument-optional", index),
                        "Optional argument",
                        *optional,
                        move |checked, _, cx| {
                            this.update(cx, |panel, cx| {
                                if let Some(editor) = &mut panel.editor
                                    && let Some((_, optional)) = editor.arguments.get_mut(index)
                                {
                                    *optional = checked;
                                    cx.notify();
                                }
                            })
                            .ok();
                        },
                    ))
                    .trailing(text("Optional", font::ROW_TITLE, theme::text_secondary()))
                    .trailing(
                        Button::new(("remove-argument", index))
                            .label("Remove")
                            .small()
                            .outline()
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                if let Some(editor) = &mut panel.editor
                                    && index < editor.arguments.len()
                                {
                                    editor.arguments.remove(index);
                                    cx.notify();
                                }
                            })),
                    )
                    .build()
            })
            .collect();
        if editor.arguments.len() < scripts::ARGUMENT_LIMIT {
            arguments.push(
                Row::new("Arguments")
                    .trailing(
                        Button::new("add-command-argument")
                            .label("Add Argument")
                            .small()
                            .outline()
                            .on_click(cx.listener(|panel, _, window, cx| {
                                if let Some(editor) = &mut panel.editor
                                    && editor.arguments.len() < scripts::ARGUMENT_LIMIT
                                {
                                    let name = input("", window, cx);
                                    name.update(cx, |field, cx| field.focus(window, cx));
                                    editor.arguments.push((name, false));
                                    cx.notify();
                                }
                            })),
                    )
                    .build(),
            );
        }
        let options: [DraftOption; 5] = [
            ("Show in root search", editor.draft.command.shown, |draft| {
                &mut draft.command.shown
            }),
            (
                "Load shell environment",
                editor.draft.load_environment,
                |draft| &mut draft.load_environment,
            ),
            ("Needs confirmation", editor.draft.confirmation, |draft| {
                &mut draft.confirmation
            }),
            ("Show confirmation", editor.draft.success_notice, |draft| {
                &mut draft.success_notice
            }),
            ("Show output", editor.draft.show_output, |draft| {
                &mut draft.show_output
            }),
        ];
        let options = form::section(
            None,
            options
                .into_iter()
                .map(|(label, value, field)| {
                    let this = cx.weak_entity();
                    Row::new(label)
                        .trailing(form::checkbox(
                            label,
                            label,
                            value,
                            move |checked, _, cx| {
                                this.update(cx, |panel, cx| {
                                    if let Some(editor) = &mut panel.editor {
                                        *field(&mut editor.draft) = checked;
                                        cx.notify();
                                    }
                                })
                                .ok();
                            },
                        ))
                        .build()
                })
                .collect(),
        );
        let save = Button::new("save-custom-command")
            .label("Save")
            .primary()
            .on_click(cx.listener(|panel, _, _, cx| {
                let Some(editor) = &mut panel.editor else {
                    return;
                };
                let draft = Draft {
                    name: editor.name.read(cx).value().trim().to_owned(),
                    script: editor.command.read(cx).value().to_string(),
                    folder: editor.folder.read(cx).value().to_string(),
                    timeout_minutes: editor
                        .timeout
                        .read(cx)
                        .value()
                        .trim()
                        .parse::<u16>()
                        .unwrap_or(editor.draft.timeout_minutes),
                    arguments: editor
                        .arguments
                        .iter()
                        .map(|(name, optional)| scripts::Argument {
                            name: name.read(cx).value().to_string(),
                            optional: *optional,
                        })
                        .collect(),
                    ..editor.draft.clone()
                };
                editor.error = draft.validation_error().or_else(|| {
                    let duplicate = cx.try_global::<Snapshot>().is_some_and(|snapshot| {
                        snapshot.scripts.iter().any(|row| {
                            Some(row.id) != editor.id
                                && row.draft.name.trim().to_lowercase() == draft.name.to_lowercase()
                        })
                    });
                    duplicate.then_some("A custom command with this name already exists.")
                });
                if editor.error.is_none() {
                    cx.emit(Intent::SaveScript(editor.id, draft));
                }
                cx.notify();
            }))
            .into_any_element();
        let sections = vec![
            header,
            command,
            working,
            form::section(None, arguments),
            options,
        ];
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(theme::separator())
            .px(px(spacing::XL))
            .py(px(spacing::SM))
            .child(
                div().children(
                    editor
                        .error
                        .map(|error| text(error, font::ROW_TITLE, theme::text_secondary())),
                ),
            )
            .child(save);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(form::page(
                "custom-command-editor",
                &self.scroll,
                sections,
            )))
            .child(footer)
            .into_any_element()
    }

    fn arguments(&self, row: &scripts::Row, cx: &Context<Self>) -> AnyElement {
        let id = row.id;
        let mut rows: Vec<_> = row
            .draft
            .arguments
            .iter()
            .zip(&self.arguments)
            .map(|(arg, input)| {
                let mut row = Row::new(arg.name.clone()).trailing(Input::new(input).w(px(300.0)));
                if arg.optional {
                    row = row.subtitle("Optional");
                }
                row.build()
            })
            .collect();
        if row.draft.confirmation {
            rows.push(Row::new(format!("Run {}?", row.title().unwrap_or("this command"))).build());
        }
        let ready = row
            .draft
            .arguments
            .iter()
            .zip(&self.arguments)
            .all(|(arg, field)| arg.optional || !field.read(cx).value().is_empty());
        rows.push(
            Row::new("Run Command")
                .trailing(
                    Button::new("run-custom-command")
                        .label("Run")
                        .primary()
                        .disabled(!ready)
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            let values = panel
                                .arguments
                                .iter()
                                .map(|field| field.read(cx).value().to_string())
                                .collect();
                            cx.emit(Intent::SubmitScript(id, values));
                        })),
                )
                .build(),
        );
        form::page(
            "custom-command-arguments",
            &self.scroll,
            vec![form::section(None, rows)],
        )
    }

    fn output(&self, id: scripts::Id, state: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let current = state.script_output.iter().find(|(row, _, _)| *row == id);
        let running = current.is_some_and(|(_, running, _)| *running);
        let log = current
            .and_then(|(_, _, output)| output.clone())
            .unwrap_or_default();
        let title = if running { "Running" } else { "Output" };
        let controls = Row::new(title)
            .trailing(Button::new("copy-log").label("Copy Log").small().on_click({
                let log = log.clone();
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(log.to_string()))
            }))
            .trailing(
                Button::new("script-run-control")
                    .label(if running { "Stop" } else { "Run Again" })
                    .small()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(if running {
                            Intent::StopScript(id)
                        } else {
                            Intent::RunScript(id)
                        })
                    })),
            )
            .build();
        let text = text(log, font::ROW_TITLE, theme::text_primary()).whitespace_normal();
        form::page(
            "custom-command-output",
            &self.scroll,
            vec![form::section(None, vec![controls]), text.into_any_element()],
        )
    }
}

fn input(value: &str, window: &mut Window, cx: &mut Context<Panel>) -> Entity<InputState> {
    cx.new(|cx| {
        let mut input = InputState::new(window, cx);
        input.set_value(value.to_owned(), window, cx);
        input
    })
}

fn history_rows<'a>(state: &'a Snapshot, query: &str) -> impl Iterator<Item = &'a HistoryEntry> {
    state
        .history
        .iter()
        .filter(move |row| row.matches(query, state.number_format))
}

/// Copying a past answer puts the whole launcher away, as
/// Tinycast/Features/Calculator/UI/CalculatorCoordinator.swift:60 does.
fn copy_history_answer(answer: String, cx: &mut Context<Panel>) {
    cx.write_to_clipboard(ClipboardItem::new_string(answer));
    cx.emit(Intent::CopiedHistory);
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fallback = Snapshot::default();
        let state = cx.try_global::<Snapshot>().unwrap_or(&fallback);
        let (title, body) = match &self.screen {
            Screen::History => ("Calculator History", self.history(state, cx)),
            Screen::Editor(_) => (
                "Edit Custom Command",
                self.edit(
                    self.editor
                        .as_ref()
                        .expect("editor controls exist on its screen"),
                    cx,
                ),
            ),
            Screen::Arguments(row) => (
                row.title().unwrap_or("Run Command"),
                self.arguments(row, cx),
            ),
            Screen::Output(id, title) => (title.as_str(), self.output(*id, state, cx)),
        };
        let title = title.to_owned();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(&title, cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, WindowOptions};

    use super::*;

    #[gpui_kit::test]
    fn copying_a_history_answer_pastes_it_ungrouped_and_puts_the_launcher_away(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Snapshot {
                history: vec![HistoryEntry {
                    expression: "617.25*20".into(),
                    result: "12,345".into(),
                }],
                ..Snapshot::default()
            });
        });
        let (window, panel) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| Panel::new(Screen::History, Images::none(), window, cx))
                })
            })
            .expect("the panel's window opens");
        let intents = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let seen = intents.clone();
            cx.subscribe(&panel, move |_, intent: &Intent, _| {
                seen.borrow_mut().push(format!("{intent:?}"));
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("copy-history-answer", cx);
        })
        .expect("the window is open");
        let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some("12345"));
        assert_eq!(*intents.borrow(), ["CopiedHistory"]);
    }
}
