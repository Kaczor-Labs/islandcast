use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
use islandcast_core::island::PILL_WIDTH;
use islandcast_core::timer::{Spec, Timer};

use super::{Face, Intent, Page, Phase};
use crate::images::Images;

fn timer(text: &str) -> Timer {
    let mut timer = Timer::default();
    timer.start(text.parse::<Spec>().expect("a valid timer"), Duration::ZERO);
    timer
}

fn open(
    face: Option<Face>,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<Page>, Rc<RefCell<Vec<Intent>>>) {
    cx.update(gpui_kit::init);
    let (window, page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Page::new(face, Images::none()))
            })
        })
        .expect("the page's window opens");
    let intents = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = intents.clone();
        cx.subscribe(&page, move |_, intent: &Intent, _| {
            seen.borrow_mut().push(*intent)
        })
        .detach();
    });
    (window, page, intents)
}

#[gpui_kit::test]
fn the_page_asks_for_each_control_it_shows(cx: &mut TestAppContext) {
    let face = Face::new(&timer("5m"), Duration::from_secs(1));
    let (window, _, intents) = open(face, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        for id in [
            "timer-preset-10m",
            "timer-pause-resume",
            "timer-add-minute",
            "timer-reset",
            "timer-stop",
            "timer-back",
        ] {
            window.click(id, cx);
        }
    })
    .expect("the window is open");
    assert_eq!(
        *intents.borrow(),
        [
            Intent::Start(Duration::from_secs(600)),
            Intent::PauseResume,
            Intent::AddMinute,
            Intent::Reset,
            Intent::Stop,
            Intent::Close,
        ]
    );
}

#[gpui_kit::test]
fn an_idle_page_offers_only_the_lengths(cx: &mut TestAppContext) {
    let (window, page, intents) = open(None, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("timer-pause-resume").is_none());
        assert!(window.try_find("timer-stop").is_none());
        window.click("timer-preset-25m", cx);
    })
    .expect("the window is open");
    assert_eq!(
        *intents.borrow(),
        [Intent::Start(Duration::from_secs(1500))]
    );

    // A countdown handed to the page brings its controls.
    cx.update(|cx| {
        page.update(cx, |page, cx| {
            page.set_face(Face::new(&timer("5m"), Duration::ZERO), cx)
        })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("timer-pause-resume").is_some());
    })
    .expect("the window is open");
}

#[test]
fn the_pill_shows_the_time_left_or_what_finished() {
    let mut running = timer("25m focus");
    let face = Face::new(&running, Duration::from_millis(500)).expect("a countdown");
    assert_eq!(face.phase(), Phase::Running);
    assert_eq!(face.pill_text(), "25:00");
    assert_eq!(
        face.pill_width(),
        PILL_WIDTH,
        "a countdown fits the resting pill"
    );

    running.pause(Duration::from_secs(60));
    let paused = Face::new(&running, Duration::from_secs(90)).expect("a countdown");
    assert_eq!(
        (paused.phase(), paused.pill_text().as_str()),
        (Phase::Paused, "24:00")
    );

    running.resume(Duration::ZERO);
    assert!(running.advance(Duration::from_secs(24 * 60 * 60)));
    let done = Face::new(&running, Duration::ZERO).expect("a finished countdown");
    assert_eq!(done.pill_text(), "Done · focus");
    assert!(
        done.pill_width() > PILL_WIDTH,
        "a finish notice widens the pill"
    );
    assert_eq!(Face::new(&Timer::default(), Duration::ZERO), None);
}
