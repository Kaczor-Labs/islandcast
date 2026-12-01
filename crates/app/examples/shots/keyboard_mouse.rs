//! Offscreen fixtures for the Keyboard & Mouse settings page.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::{AppContext, HeadlessAppContext};
use islandcast::images;
use islandcast_core::keyboard_mouse::{QuitMode, Settings as Preferences};
use islandcast_core::settings::tab::Tab;
use islandcast_ui::island::{Morph, Outline};
use islandcast_ui::settings::keyboard_mouse::{KeyboardMouse, Values};
use islandcast_ui::settings::{Settings, WINDOW};
use islandcast_ui::theme;

use super::{PILL, SETTINGS_STAGE, Stage, capture, options};

/// Render the feature with fixture preferences and without scanning installed applications.
pub(super) fn take(cx: &mut HeadlessAppContext, folder: &Path) {
    let page_slot = Cell::new(None);
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options(SETTINGS_STAGE), cx, |window, cx| {
                let values = Values::new(Preferences::default());
                let page = cx.new(|cx| KeyboardMouse::new(values, window, cx));
                page_slot.set(Some(page.clone()));
                let settings = cx.new(|cx| {
                    let mut settings = Settings::new(
                        vec![(Tab::KeyboardMouse, page.into())],
                        images(),
                        window,
                        cx,
                    );
                    settings.present(Some(Tab::KeyboardMouse), false, window, cx);
                    settings
                });
                let outline = Rc::new(Cell::new(Outline {
                    x: 0.0,
                    y: 0.0,
                    width: WINDOW.0,
                    height: WINDOW.1,
                    radius: theme::radius::PANEL,
                }));
                let report = outline.clone();
                let morph = cx.new(|cx| {
                    let mut morph = Morph::new(
                        settings.into(),
                        PILL,
                        WINDOW,
                        move |outline, _| report.set(outline),
                        |_| {},
                    );
                    morph.open(cx);
                    morph
                });
                cx.new(|_| Stage {
                    size: SETTINGS_STAGE,
                    outline,
                    surface: morph.into(),
                    surface_size: WINDOW,
                })
            })
        })
        .expect("the Keyboard & Mouse stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    cx.advance_clock(theme::duration::ENTER);
    capture(cx, window, folder, "17-settings-keyboard-mouse.png");

    let page = page_slot.take().expect("the page was built");
    cx.update_window(window, |_, window, cx| {
        let mut settings = Preferences::default();
        settings.set_quit_mode(QuitMode::DoublePress);
        let values = Values::new(settings).with_missing_accessibility();
        page.update(cx, |page, cx| page.set_values(values, window, cx));
    })
    .expect("the stage is open");
    capture(cx, window, folder, "18-settings-keyboard-mouse-access.png");
}
