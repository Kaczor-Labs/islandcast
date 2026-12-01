// The grouped form follows Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/SettingsComponents.swift. AGPL-3.0-or-later.

//! The Keyboard & Mouse page and its requests to the app.

use gpui_kit::component::button::Button;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, IndexPath, Sizable};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, ScrollHandle, SharedString, Subscription, Window,
    prelude::*, px,
};
use islandcast_core::keyboard_mouse::{Feature, QuitMode, Settings, Switch};

use crate::form::{self, Row, metrics};
use crate::theme::spacing;

// Leave space for the longer choice and the menu chevron.
const QUIT_PICKER_WIDTH: f32 = metrics::FIELD_WIDTH + 4.0 * spacing::XL;
const QUIT_MODES: [(QuitMode, &str); 2] = [
    (QuitMode::Hold, "Holding ⌘Q"),
    (QuitMode::DoublePress, "Pressing ⌘Q twice"),
];

/// What the app has saved and whether it needs an Accessibility grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct Values {
    settings: Settings,
    missing_accessibility: bool,
    note: Option<&'static str>,
}

impl Values {
    /// Builds a snapshot from the current input preferences.
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            missing_accessibility: false,
            note: None,
        }
    }

    /// Shows a grant button under each enabled feature.
    pub fn with_missing_accessibility(mut self) -> Self {
        self.missing_accessibility = true;
        self
    }

    /// Shows a problem reported by the app.
    pub fn with_note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }
}

/// A control changed or the window came forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Switch(Feature, Switch),
    QuitMode(QuitMode),
    OpenAccessibility,
    RefreshPermissions,
}

/// The grouped form with a retained picker and scroll position.
pub struct KeyboardMouse {
    values: Values,
    quit_mode: Entity<SelectState<Vec<SharedString>>>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<Change> for KeyboardMouse {}

impl KeyboardMouse {
    /// Builds the page from the app's initial snapshot.
    pub fn new(values: Values, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let quit_mode = cx.new(|cx| {
            SelectState::new(
                QUIT_MODES
                    .iter()
                    .map(|(_, label)| (*label).into())
                    .collect(),
                Some(quit_index(values.settings.quit_mode())),
                window,
                cx,
            )
        });
        let picked = cx.subscribe(&quit_mode, |_, _, event: &SelectEvent<_>, cx| {
            if let SelectEvent::Confirm(Some(label)) = event
                && let Some(&(mode, _)) = QUIT_MODES.iter().find(|(_, title)| label == *title)
            {
                cx.emit(Change::QuitMode(mode));
            }
        });
        let activated = cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                cx.emit(Change::RefreshPermissions);
            }
        });
        Self {
            values,
            quit_mode,
            scroll: ScrollHandle::new(),
            _subscriptions: [picked, activated],
        }
    }

    /// Synchronizes the picker too, including when a write failed after a selection.
    pub fn set_values(&mut self, values: Values, window: &mut Window, cx: &mut Context<Self>) {
        let index = quit_index(values.settings.quit_mode());
        let label = QUIT_MODES[index.row].1;
        if self.quit_mode.read(cx).selected_value().map(AsRef::as_ref) != Some(label) {
            self.quit_mode.update(cx, |select, cx| {
                select.set_selected_index(Some(index), window, cx);
            });
        }
        if values != self.values {
            self.values = values;
            cx.notify();
        }
    }

    fn permission_row(id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let icon = Icon::new(IconName::TriangleAlert)
            .small()
            .text_color(cx.theme().warning);
        Row::new("Needs Accessibility access")
            .icon(icon.into_any_element())
            .trailing(
                Button::new(SharedString::from(format!("grant-access-{id}")))
                    .label("Grant Access…")
                    .small()
                    .outline()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Change::OpenAccessibility))),
            )
            .build()
    }
}

impl Render for KeyboardMouse {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        for feature in Feature::ALL {
            let (id, title, subtitle) = labels(feature);
            let enabled = self.values.settings.switch(feature) == Switch::On;
            let page = cx.weak_entity();
            rows.push(
                Row::new(title)
                    .subtitle(subtitle)
                    .trailing(form::switch(id, title, enabled, move |checked, _, cx| {
                        let switch = if checked { Switch::On } else { Switch::Off };
                        page.update(cx, |_, cx| cx.emit(Change::Switch(feature, switch)))
                            .ok();
                    }))
                    .build(),
            );
            if enabled && self.values.missing_accessibility {
                rows.push(Self::permission_row(id, cx));
            }
        }
        let mut sections = vec![form::section(None, rows)];
        if self.values.settings.switch(Feature::QuitProtection) == Switch::On {
            let mode = Row::new("Confirm by")
                .trailing(
                    Select::new(&self.quit_mode)
                        .id("quit-confirmation-mode")
                        .accessibility_label("Confirm by")
                        .small()
                        .w(px(QUIT_PICKER_WIDTH)),
                )
                .build();
            sections.push(form::section(Some("Quit Protection"), vec![mode]));
        }
        if let Some(note) = self.values.note {
            sections.push(form::section(None, vec![Row::new(note).build()]));
        }
        form::page("settings-keyboard-mouse", &self.scroll, sections)
    }
}

fn quit_index(mode: QuitMode) -> IndexPath {
    IndexPath::new(match mode {
        QuitMode::Hold => 0,
        QuitMode::DoublePress => 1,
    })
}

fn labels(feature: Feature) -> (&'static str, &'static str, &'static str) {
    match feature {
        Feature::HideCommandM => (
            "hide-command-m",
            "Hide with ⌘M",
            "Hide the front app instead of minimizing its window.",
        ),
        Feature::ShowDesktop => (
            "show-desktop-f3",
            "Show Desktop with F3",
            "Press again to restore windows.",
        ),
        Feature::QuitProtection => (
            "quit-protection",
            "Quit Protection",
            "Stops an app from quitting on a single slip.",
        ),
        Feature::TrackpadMiddleClick => (
            "trackpad-middle-click",
            "Trackpad middle click",
            "Three-finger taps and presses middle-click; paused during Three Finger Drag.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, Bounds, Point, TestAppContext, WindowBounds, WindowOptions, size};

    use super::*;

    #[gpui_kit::test]
    fn quit_options_and_permission_row_follow_the_saved_switch(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, page) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::default(),
                            size(px(668.0), px(648.0)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    |window, cx| {
                        let mut settings = Settings::default();
                        settings.set_quit_mode(QuitMode::DoublePress);
                        let page = cx.new(|cx| {
                            KeyboardMouse::new(
                                Values::new(settings).with_missing_accessibility(),
                                window,
                                cx,
                            )
                        });
                        window
                            .subscribe(&page, cx, move |page, change, window, cx| {
                                match *change {
                                    Change::Switch(feature, value) => {
                                        settings.set_switch(feature, value);
                                    }
                                    Change::QuitMode(mode) => settings.set_quit_mode(mode),
                                    _ => return,
                                }
                                page.update(cx, |page, cx| {
                                    page.set_values(
                                        Values::new(settings).with_missing_accessibility(),
                                        window,
                                        cx,
                                    );
                                });
                            })
                            .detach();
                        page
                    },
                )
            })
            .expect("the test page opens");

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("grant-access-quit-protection").is_some());
            assert!(window.try_find("quit-confirmation-mode").is_some());

            window.click("quit-protection", cx);
        })
        .expect("the test page is open");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("grant-access-quit-protection").is_none());
            assert!(window.try_find("grant-access-hide-command-m").is_some());
            assert!(window.try_find("quit-confirmation-mode").is_none());

            window.click("quit-protection", cx);
        })
        .expect("the test page is open");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("quit-confirmation-mode").is_some());
            let select = page.read(cx).quit_mode.read(cx);
            assert_eq!(
                select.selected_value().map(AsRef::as_ref),
                Some("Pressing ⌘Q twice")
            );
            window.click("quit-confirmation-mode", cx);
            window.press("up", cx);
            window.press("enter", cx);
        })
        .expect("the test page is open");
        cx.update(|cx| {
            assert_eq!(page.read(cx).values.settings.quit_mode(), QuitMode::Hold);
        });
    }
}
