use gpui_kit::test::TestWindowExt;
use gpui_kit::{TestAppContext, WindowOptions};
use islandcast_core::launcher::index::Index;
use islandcast_core::launcher::palette::Palette;

use super::*;

#[gpui_kit::test]
fn the_recorder_and_size_editor_report_the_actions_the_user_picked(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    // The launcher and Settings occupy different panels in the app. Each window has its own
    // keystroke interceptor.
    let (_, launcher) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Launcher::new(
                        Palette::new(Index::default()),
                        Images::none(),
                        "1.0",
                        || 0.0,
                        window,
                        cx,
                    )
                })
            })
        })
        .expect("the launcher opens offscreen");
    let received = Rc::new(RefCell::new(Vec::new()));
    let (window, _) = cx
        .update(|cx| {
            let received = received.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let values = Values::new(
                    Settings {
                        enabled: true,
                        ..Settings::default()
                    },
                    Vec::new(),
                    Vec::new(),
                );
                let page = cx
                    .new(|cx| WindowManagement::new(launcher, values, Images::none(), window, cx));
                cx.subscribe(&page, move |_, change: &Change, _| {
                    received.borrow_mut().push(change.clone());
                })
                .detach();
                page
            })
        })
        .expect("the page opens offscreen");
    let act = |cx: &mut TestAppContext, input: &dyn Fn(&mut Window, &mut gpui_kit::App)| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            input(window, cx);
        })
        .expect("the page remains open");
    };
    act(cx, &|window, cx| {
        window.click("record-window-command:left-half", cx)
    });
    assert!(matches!(
        received.borrow().as_slice(),
        [Change::Recording(Some(ActionId::BuiltIn(
            BuiltIn::LeftHalf
        )))]
    ));
    // A right click elsewhere in the page ends recording, as in the source.
    act(cx, &|window, cx| window.right_click("new-custom-size", cx));
    assert!(matches!(
        received.borrow().last(),
        Some(Change::Recording(None))
    ));
    act(cx, &|window, cx| {
        window.click("record-window-command:left-half", cx)
    });
    act(cx, &|window, cx| window.click("new-custom-size", cx));
    assert!(matches!(
        received.borrow().last(),
        Some(Change::Recording(None))
    ));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    act(cx, &|window, cx| window.click("custom-size-name", cx));
    act(cx, &|window, cx| window.input("Presentation", cx));
    act(cx, &|window, cx| window.press("enter", cx));
    let changes = received.borrow();
    assert!(
        matches!(changes.last(), Some(Change::SaveSize(None, draft)) if draft.name == "Presentation"),
        "expected the size draft, got {changes:?}"
    );
}
