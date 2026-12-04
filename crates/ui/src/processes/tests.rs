use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext,
    WindowOptions,
};
use islandcast_core::processes::{Process, Signal};

use super::{Intent, Processes};
use crate::images::Images;

fn row(pid: i32, name: &str) -> Process {
    Process {
        pid,
        name: name.into(),
        path: None,
        bundle_id: None,
        is_app: false,
        memory: None,
        identity: None,
    }
}

fn enter(is_held: bool) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse("enter").expect("a valid keystroke"),
        is_held,
        prefer_character_input: false,
    }
}

#[gpui_kit::test]
fn a_held_return_ends_one_process(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = asked.clone();
    let (handle, _page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let page = cx.new(|cx| {
                    Processes::new(
                        vec![row(101, "First"), row(102, "Second")],
                        Images::new(|_| None),
                        window,
                        cx,
                    )
                });
                window
                    .subscribe(&page, cx, move |_, intent, _, _| {
                        seen.borrow_mut().push(*intent);
                    })
                    .detach();
                page
            })
        })
        .expect("the test page opens");
    let mut cx = VisualTestContext::from_window(handle, cx);
    cx.update(|window, cx| window.render_frame(cx));
    let kill = Intent::Kill {
        pid: 101,
        signal: Signal::Terminate,
        identity: None,
    };

    cx.simulate_event(enter(false));
    cx.simulate_event(enter(true));
    cx.simulate_event(enter(true));
    assert_eq!(*asked.borrow(), [kill], "a held Return repeats nothing");

    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("a valid keystroke"),
    });
    cx.simulate_event(enter(false));
    assert_eq!(*asked.borrow(), [kill, kill], "a fresh press acts again");
}

#[gpui_kit::test]
fn return_held_while_the_window_lost_focus_acts_again(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = asked.clone();
    let (handle, _page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let page = cx.new(|cx| {
                    Processes::new(vec![row(101, "First")], Images::new(|_| None), window, cx)
                });
                window
                    .subscribe(&page, cx, move |_, intent, _, _| {
                        seen.borrow_mut().push(*intent);
                    })
                    .detach();
                page
            })
        })
        .expect("the test page opens");
    let mut cx = VisualTestContext::from_window(handle, cx);
    cx.update(|window, cx| {
        window.activate_window();
        window.render_frame(cx);
    });
    cx.run_until_parked();

    cx.simulate_event(enter(false));
    // Return goes up in another window, so this page never sees the key up.
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_event(enter(false));
    assert_eq!(
        asked.borrow().len(),
        2,
        "a fresh press after a deactivation acts"
    );
}
