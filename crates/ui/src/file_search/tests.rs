// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tests/FileSearchSessionTests.swift and Tinycast/Features/FileSearch/UI/FileSearchScreen.swift.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, WindowOptions};

use super::{Action, Filter, Hit, Images, Request, Screen, Status};

#[gpui_kit::test]
fn the_screen_requests_latest_query_and_dispatches_row_shortcuts(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, screen) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Screen::new(
                        String::new(),
                        None,
                        Images::none(),
                        Rc::new(|_, _| {}),
                        None,
                        window,
                        cx,
                    )
                })
            })
        })
        .expect("open the File Search test window");
    let requests = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let recorded = requests.clone();
        cx.subscribe(&screen, move |_, request: &Request, _| {
            recorded.borrow_mut().push(request.clone())
        })
        .detach();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("draft", cx);
        window.render_frame(cx);
    })
    .expect("type the File Search query");
    assert!(
        matches!(requests.borrow().last(), Some(Request::Search(query, Filter::All)) if query == "draft")
    );

    let home = Path::new("/Users/example");
    let first = Hit::new(home.join("Draft A.md"), false, home);
    let second = Hit::new(home.join("Draft B.md"), false, home);
    cx.update_window(window, |_, window, cx| {
        screen.update(cx, |screen, cx| {
            screen.set_status(
                Status::Ready {
                    items: 2,
                    built_at: 0,
                },
                true,
                cx,
            );
            screen.set_results(vec![first.clone(), second.clone()], cx);
        });
        window.render_frame(cx);
        window.press("down", cx);
        window.press("cmd-enter", cx);
    })
    .expect("reveal the selected result");
    assert!(
        matches!(requests.borrow().last(), Some(Request::Action(hit, Action::Reveal)) if hit == &second)
    );

    // Trashing every row asks to clear the preview, so a playing file does not keep playing.
    cx.update(|cx| {
        screen.update(cx, |screen, cx| {
            screen.remove(&first, cx);
            screen.remove(&second, cx);
        })
    });
    assert!(matches!(
        requests.borrow().last(),
        Some(Request::Inspect(None))
    ));

    // Escape clears the query first, then leaves it to the general Escape setting.
    // Separate updates, as separate key events: the cleared field's change reaches the
    // screen only once the update that cleared it ends.
    for _ in 0..2 {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press("escape", cx);
        })
        .expect("press Escape");
    }
    assert!(matches!(requests.borrow().last(), Some(Request::Escape)));
}
