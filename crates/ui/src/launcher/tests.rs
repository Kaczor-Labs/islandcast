use std::{cell::RefCell, rc::Rc};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size};

use super::{Application, Launcher, LauncherAction, LauncherApp};

#[gpui_kit::test]
fn typing_filters_rows_and_keyboard_and_click_confirm_once(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = opened.clone();
    let (window, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(440.), px(340.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                let launcher = cx.new(|cx| Launcher::new(window, cx));
                launcher.update(cx, |view, cx| {
                    let apps = [
                        ("calendar", "Calendar"),
                        ("files", "Files"),
                        ("calculator", "Calculator"),
                    ]
                    .into_iter()
                    .map(|(id, name)| {
                        LauncherApp::new(Application::new(id.into(), name.into()), None)
                    })
                    .collect();
                    view.present(apps, window, cx);
                });
                cx.subscribe(&launcher, move |_, action, _| {
                    if let LauncherAction::Open(id) = action {
                        record.borrow_mut().push(id.clone());
                    }
                })
                .detach();
                launcher
            },
        )
        .expect("open a headless launcher window")
    });

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("launcher-search").focused(), Some(true));
        assert!(window.find("files").visible());
        window.input("zz", cx);
    })
    .expect("type into the focused launcher");

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("calculator").is_none());
        window.press("enter", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.input("cal", cx);
    })
    .expect("search again after an empty result");
    assert!(opened.borrow().is_empty());

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("launcher-search").value(), Some("cal"));
        assert!(window.find("calculator").visible());
        assert!(window.find("calendar").visible());
        assert!(window.try_find("files").is_none());
        window.press("down", cx);
        window.press("enter", cx);
    })
    .expect("interact with the headless launcher");
    assert_eq!(*opened.borrow(), ["calendar"]);

    cx.update_window(window, |_, window, cx| window.click("calculator", cx))
        .expect("click a search result");
    assert_eq!(*opened.borrow(), ["calendar", "calculator"]);
}
