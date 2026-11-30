use gpui_kit::component::IndexPath;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, TestAppContext};

use super::*;

fn gallery(cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.update(|cx| {
        init(cx);
        cx.set_reduce_motion(true);
        cx.open_window(WindowOptions::default(), gallery_root)
            .expect("open the test gallery")
            .into()
    })
}

fn with_window<T>(
    cx: &mut TestAppContext,
    gallery: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> T,
) -> T {
    cx.run_until_parked();
    cx.update_window(gallery, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        f(window, cx)
    })
    .expect("gallery window remains open")
}

fn press(cx: &mut TestAppContext, gallery: AnyWindowHandle, key: &str) {
    with_window(cx, gallery, |window, cx| window.press(key, cx));
}

#[gpui_kit::test]
fn keyboard_controls_search_favorites_and_actions(cx: &mut TestAppContext) {
    let gallery = gallery(cx);
    press(cx, gallery, "space");
    with_window(cx, gallery, |window, _| {
        assert!(
            window.try_find("command").is_some(),
            "Space should open search"
        );
    });
    press(cx, gallery, "down");
    with_window(cx, gallery, |window, _| {
        assert_eq!(
            window.find(IndexPath::new(0)).label(),
            Some("Terminal, running")
        );
    });

    press(cx, gallery, "down");
    with_window(cx, gallery, |window, _| {
        assert_eq!(window.find(IndexPath::new(1)).selected(), Some(true));
    });
    press(cx, gallery, "cmd-k");
    with_window(cx, gallery, |window, _| {
        assert_eq!(
            window.find("popup-menu").label(),
            Some("Actions for Editor")
        );
    });
    press(cx, gallery, "escape");
    with_window(cx, gallery, |window, _| {
        assert!(
            window.try_find("popup-menu").is_none(),
            "Escape should close the menu"
        );
        assert!(
            window.try_find("command").is_some(),
            "the launcher should stay open"
        );
    });
    with_window(cx, gallery, |window, cx| {
        window.click("launcher-actions", cx);
    });
    with_window(cx, gallery, |window, _| {
        assert!(
            window.try_find("popup-menu").is_some(),
            "the Actions button should open the menu"
        );
    });
    press(cx, gallery, "escape");
    press(cx, gallery, "cmd-2");
    with_window(cx, gallery, |window, _| {
        assert!(
            window.try_find("command").is_none(),
            "Command-2 should invoke Editor"
        );
    });
}

#[gpui_kit::test]
fn search_can_be_closed_and_reopened_without_its_query(cx: &mut TestAppContext) {
    let gallery = gallery(cx);
    press(cx, gallery, "space");
    with_window(cx, gallery, |window, cx| window.input("v50", cx));
    with_window(cx, gallery, |window, _| {
        assert_eq!(
            window.find(IndexPath::new(0)).label(),
            Some("Set Volume to 50%")
        );
    });
    press(cx, gallery, "escape");
    with_window(cx, gallery, |window, _| {
        assert!(
            window.try_find("command").is_none(),
            "Escape should return to the island"
        );
    });
    press(cx, gallery, "space");
    with_window(cx, gallery, |window, _| {
        assert!(
            window.try_find(IndexPath::new(0)).is_none(),
            "opening again should clear search"
        );
    });
    with_window(cx, gallery, |window, cx| window.input("12*4.5", cx));
    with_window(cx, gallery, |window, _| {
        assert_eq!(window.find(IndexPath::new(0)).label(), Some("54"));
    });
    press(cx, gallery, "enter");
    with_window(cx, gallery, |window, _| {
        assert!(
            window.try_find("command").is_none(),
            "Enter should confirm the answer"
        );
    });
}

#[gpui_kit::test]
fn the_morph_reverses_from_its_current_size(cx: &mut TestAppContext) {
    let gallery = gallery(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    let outline = |window: &mut Window, _: &mut App| window.find("island-outline").bounds();
    let idle = with_window(cx, gallery, outline);
    assert_eq!(idle.size, size(gpui_kit::px(96.), gpui_kit::px(24.)));

    press(cx, gallery, "space");
    cx.executor().advance_clock(Duration::from_millis(50));
    let growing = with_window(cx, gallery, outline);
    assert!(
        growing.size.width > idle.size.width
            && growing.size.width < islandcast_ui::theme::LAUNCHER_WIDTH
    );
    assert!(growing.size.height > idle.size.height);
    assert_eq!(growing.top(), idle.top());
    assert!(
        (growing.center().x - idle.center().x).abs() <= gpui_kit::px(0.5),
        "rounding the interpolated width may shift its center by half a point"
    );

    press(cx, gallery, "escape");
    let reversed = with_window(cx, gallery, outline);
    assert_eq!(
        growing.size, reversed.size,
        "reversing should keep the sampled outline"
    );
    cx.executor().advance_clock(Duration::from_millis(250));
    assert_eq!(with_window(cx, gallery, outline), idle);
}
