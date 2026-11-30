//! The launcher's stock search field, virtual list and keyboard hints.

use std::sync::Arc;

use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::base::input::{Enter, Escape, MoveDown, MoveUp};
use gpui_kit::component::{
    Icon, IconName, IndexPath, h_flex,
    input::{Input, InputEvent, InputState},
    kbd::Kbd,
    label::Label,
    list::{List, ListDelegate, ListEvent, ListItem, ListState},
    v_flex,
};
use gpui_kit::{
    Action, App, AppContext, Context, Entity, EventEmitter, Focusable, Image, ImageFormat,
    ScrollStrategy, SharedString, Subscription, Window, img, prelude::*,
};
use islandcast_core::launcher::{Application, rank_apps};

/// Application metadata with a Kit-compatible icon.
#[derive(Debug)]
pub struct LauncherApp {
    application: Application,
    icon: Option<Arc<Image>>,
}

impl LauncherApp {
    /// Converts the platform's optional PNG once, before rendering rows.
    pub fn new(application: Application, png: Option<Vec<u8>>) -> Self {
        Self {
            application,
            icon: png.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes))),
        }
    }
}

/// An action for the application shell to carry out after GPUI returns.
pub enum LauncherAction {
    /// Close the panel and open this bundle path.
    Open(String),
    /// Close the panel and return keyboard focus to the front app.
    Dismiss,
}

/// The launcher's retained input and list state.
pub struct Launcher {
    input: Entity<InputState>,
    list: Entity<ListState<Results>>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<LauncherAction> for Launcher {}

impl Launcher {
    /// Builds both controls once for the lifetime of the launcher window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search apps"));
        let list = cx.new(|cx| ListState::new(Results::default(), window, cx));
        let search = cx.subscribe_in(&input, window, |view, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value();
                view.list
                    .update(cx, |list, cx| search_list(list, &query, window, cx));
            }
        });
        let confirm = cx.subscribe(&list, |_, list, event, cx| {
            if let ListEvent::Confirm(index) = event
                && let Some(app) = list.read(cx).delegate().at(*index)
            {
                cx.emit(LauncherAction::Open(app.application.id().to_owned()));
            }
        });
        let deactivate = cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                cx.emit(LauncherAction::Dismiss);
            }
        });
        Self {
            input,
            list,
            _subscriptions: [search, confirm, deactivate],
        }
    }

    /// Replaces the catalog, clears the query and focuses the search field.
    pub fn present(&mut self, apps: Vec<LauncherApp>, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            list.delegate_mut().apps = apps;
            search_list(list, "", window, cx);
        });
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }

    fn list_action(&self, action: &dyn Action, window: &mut Window, cx: &mut App) {
        // The input keeps keyboard focus while the list handles its normal actions.
        self.list
            .read(cx)
            .focus_handle(cx)
            .dispatch_action(action, window, cx);
        cx.stop_propagation();
    }
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .gap_2()
            .p_3()
            .capture_action(cx.listener(|view, _: &MoveUp, window, cx| {
                view.list_action(&SelectUp, window, cx);
            }))
            .capture_action(cx.listener(|view, _: &MoveDown, window, cx| {
                view.list_action(&SelectDown, window, cx);
            }))
            .capture_action(cx.listener(|view, event: &Enter, window, cx| {
                view.list_action(
                    &Confirm {
                        secondary: event.secondary,
                    },
                    window,
                    cx,
                );
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(LauncherAction::Dismiss);
            }))
            .child(
                Input::new(&self.input)
                    .id("launcher-search")
                    .aria_label("Search apps"),
            )
            .child(List::new(&self.list).flex_1().min_h_0())
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Kbd::label("↑↓"))
                            .child(Label::new("Select")),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Kbd::label("↩"))
                            .child(Label::new("Open")),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Kbd::label("Esc"))
                            .child(Label::new("Close")),
                    ),
            )
    }
}

fn search_list(
    list: &mut ListState<Results>,
    query: &str,
    window: &mut Window,
    cx: &mut Context<ListState<Results>>,
) {
    let results = list.delegate_mut();
    results.matches = rank_apps(results.apps.iter().map(|app| &app.application), query);
    let first = IndexPath::default();
    let selected = (!results.matches.is_empty()).then_some(first);
    list.set_selected_index(selected, window, cx);
    list.scroll_to_item(first, ScrollStrategy::Top, window, cx);
    cx.notify();
}

#[derive(Default)]
struct Results {
    apps: Vec<LauncherApp>,
    matches: Vec<usize>,
}

impl Results {
    fn at(&self, index: IndexPath) -> Option<&LauncherApp> {
        self.apps.get(*self.matches.get(index.row)?)
    }
}

impl ListDelegate for Results {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.matches.len()
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
    }

    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let app = self.at(index)?;
        let name = SharedString::from(app.application.name().to_owned());
        let id = SharedString::from(app.application.id().to_owned());
        let icon = match &app.icon {
            Some(icon) => img(icon.clone()).size_5().into_any_element(),
            None => Icon::new(IconName::Folder).size_5().into_any_element(),
        };
        Some(
            ListItem::new(id)
                .accessibility_label(name.clone())
                .child(h_flex().gap_2().child(icon).child(Label::new(name))),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        h_flex()
            .size_full()
            .justify_center()
            .child(Label::new("No apps found"))
    }
}

#[cfg(test)]
mod tests;
