// Ported from Tinycast, Tinycast/Features/Calculator/UI/CalculatorHistoryView.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// Script form and output follow CustomCommandEditorView.swift and CommandOutputView.swift.

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Entity, EventEmitter, ScrollHandle, Subscription, Window,
    div, prelude::*, px,
};
use islandcast_core::downloads_extras::{
    inline::HistoryEntry,
    scripts::{self, Draft},
};

use super::{Intent, Snapshot};
use crate::form::{self, Row, text};
use crate::theme::{self, font, spacing};

/// A surface that replaces root search within the launcher panel.
#[derive(Clone, Debug)]
pub enum Screen {
    History,
    Editor(scripts::Row),
    Output(scripts::Id, String),
}

struct Editor {
    row: scripts::Row,
    name: Entity<InputState>,
    command: Entity<TextareaState>,
    folder: Entity<InputState>,
    timeout: Entity<InputState>,
}

/// A launcher child with its own inputs and scroll position.
pub struct Panel {
    screen: Screen,
    scroll: ScrollHandle,
    search: Option<Entity<InputState>>,
    editor: Option<Editor>,
    _state: Subscription,
    _search: Option<Subscription>,
}

impl EventEmitter<Intent> for Panel {}

impl Panel {
    /// Creates controls once per presentation.
    pub fn new(screen: Screen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |value: &str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(value.to_owned(), window, cx);
                input
            })
        };
        let editor = match &screen {
            Screen::Editor(row) => {
                let name = input(&row.draft.name, window, cx);
                let folder = input(&row.draft.folder, window, cx);
                let timeout = input(&row.draft.timeout_minutes.to_string(), window, cx);
                let command = cx.new(|cx| {
                    let mut area = TextareaState::new(window, cx).rows(7);
                    area.set_value(row.draft.script.clone(), window, cx);
                    area
                });
                name.update(cx, |field, cx| field.focus(window, cx));
                Some(Editor {
                    row: row.clone(),
                    name,
                    command,
                    folder,
                    timeout,
                })
            }
            _ => None,
        };
        let search = matches!(screen, Screen::History).then(|| {
            let search =
                cx.new(|cx| InputState::new(window, cx).placeholder("Search Calculator History…"));
            search.update(cx, |field, cx| field.focus(window, cx));
            search
        });
        let changed = search.as_ref().map(|search| {
            cx.subscribe(search, |view, _, event, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    let Some(state) = cx.try_global::<Snapshot>() else {
                        return;
                    };
                    let query = view.search.as_ref().map(|field| field.read(cx).value());
                    let value = history_rows(state, query.as_deref().unwrap_or_default())
                        .next()
                        .map(|row| state.number_format.localized(&row.result));
                    if let Some(value) = value {
                        cx.write_to_clipboard(ClipboardItem::new_string(value));
                        cx.emit(Intent::ClosePanel);
                    }
                }
                _ => {}
            })
        });
        Self {
            screen,
            scroll: ScrollHandle::new(),
            editor,
            search,
            _state: cx.observe_global::<Snapshot>(|_, cx| cx.notify()),
            _search: changed,
        }
    }

    fn header(&self, title: &str, cx: &Context<Self>) -> AnyElement {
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
            .children(self.search.as_ref().map(|field| Input::new(field).flex_1()))
            .into_any_element()
    }

    fn history(&self, state: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let query = self
            .search
            .as_ref()
            .map(|field| field.read(cx).value())
            .unwrap_or_default();
        let format = state.number_format;
        let mut rows: Vec<_> = history_rows(state, &query)
            .enumerate()
            .map(|(index, row)| {
                let expression = format.localized_expression(&row.expression);
                let result = format.localized(&row.result);
                let copy = result.clone();
                Row::new(expression)
                    .trailing(text(result, font::ROW_TITLE, theme::text_primary()))
                    .trailing(
                        Button::new(("copy-history", index))
                            .label("Copy Answer")
                            .small()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                cx.emit(Intent::ClosePanel);
                            })),
                    )
                    .build()
            })
            .collect();
        if rows.is_empty() {
            rows.push(Row::new("No Results").build());
        }
        form::page(
            "calculator-history",
            &self.scroll,
            vec![form::section(None, rows)],
        )
    }

    fn edit(&self, editor: &Editor, cx: &Context<Self>) -> AnyElement {
        let rows = vec![
            Row::new("Name")
                .trailing(Input::new(&editor.name).w(px(300.0)))
                .build(),
            Row::new("Working Directory")
                .trailing(Input::new(&editor.folder).w(px(300.0)))
                .build(),
            Row::new("Timeout (minutes)")
                .trailing(Input::new(&editor.timeout).w(px(100.0)))
                .build(),
        ];
        let command = div()
            .flex()
            .flex_col()
            .gap(px(spacing::SM))
            .child(text("Command", font::ROW_TITLE, theme::text_primary()))
            .child(Textarea::new(&editor.command).w_full())
            .into_any_element();
        let save = Button::new("save-custom-command")
            .label("Save")
            .primary()
            .on_click(cx.listener(|panel, _, _, cx| {
                if let Some(editor) = &panel.editor {
                    let timeout = editor.timeout.read(cx).value().trim().parse::<u16>();
                    let draft = Draft {
                        name: editor.name.read(cx).value().to_string(),
                        script: editor.command.read(cx).value().to_string(),
                        folder: editor.folder.read(cx).value().to_string(),
                        timeout_minutes: timeout.unwrap_or(editor.row.draft.timeout_minutes),
                        command: editor.row.draft.command.clone(),
                    };
                    cx.emit(Intent::SaveScript(editor.row.id, draft));
                }
            }))
            .into_any_element();
        form::page(
            "custom-command-editor",
            &self.scroll,
            vec![form::section(None, rows), command, save],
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
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(log.clone()))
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

fn history_rows<'a>(state: &'a Snapshot, query: &str) -> impl Iterator<Item = &'a HistoryEntry> {
    let query = query.trim().to_lowercase();
    state.history.iter().filter(move |row| {
        let format = state.number_format;
        query.is_empty()
            || format
                .localized_expression(&row.expression)
                .to_lowercase()
                .contains(&query)
            || format
                .localized(&row.result)
                .to_lowercase()
                .contains(&query)
    })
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
            Screen::Output(id, title) => (title.as_str(), self.output(*id, state, cx)),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(title, cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
