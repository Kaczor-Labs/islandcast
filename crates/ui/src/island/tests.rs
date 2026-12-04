use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    Context, MouseButton, Render, TestAppContext, VisualTestContext, Window, div, point,
    prelude::*, px, size,
};

use super::{Morph, Outline, Pill};
use crate::theme;
use crate::timer::Face;
use islandcast_core::alarm::{Alarms, Clock};
use islandcast_core::timer::Timer;

const PILL: (f32, f32) = (96.0, 24.0);
const PANEL: (f32, f32) = (750.0, 475.0);

#[gpui_kit::test]
fn a_left_click_opens_and_a_right_click_asks_for_the_menu(cx: &mut TestAppContext) {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let (left, right) = (clicks.clone(), clicks.clone());
    let window = cx.open_window(size(px(PILL.0), px(PILL.1)), |_, _| {
        Pill::new(
            move |_| left.borrow_mut().push("open"),
            move |_| right.borrow_mut().push("menu"),
        )
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let center = cx.update(|window, cx| {
        window.render_frame(cx);
        let size = window.viewport_size();
        point(size.width / 2., size.height / 2.)
    });

    cx.simulate_click(center, Default::default());
    assert_eq!(clicks.borrow().as_slice(), ["open"]);

    cx.simulate_mouse_down(center, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(center, MouseButton::Right, Default::default());
    assert_eq!(clicks.borrow().as_slice(), ["open", "menu"]);
}

#[gpui_kit::test]
fn the_grow_starts_at_the_chosen_pill_size(cx: &mut TestAppContext) {
    use islandcast_core::island::{Appearance, PillSize};

    let outline = Rc::new(Cell::new(None));
    let report = outline.clone();
    let window = cx.open_window(size(px(PANEL.0), px(PANEL.1)), |_, cx| {
        let content = cx.new(|_| Blank);
        Morph::new(
            content.into(),
            PILL,
            PANEL,
            move |outline, _| report.set(Some(outline)),
            |_| {},
        )
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    window
        .update(&mut cx, |morph, _, cx| {
            morph.set_pill(Appearance {
                size: PillSize::Wide,
                ..Appearance::default()
            });
            morph.open(cx);
        })
        .unwrap();
    cx.update(|window, cx| window.render_frame(cx));
    assert_eq!(
        outline.get(),
        Some(Outline {
            x: (PANEL.0 - 140.0) / 2.0,
            y: 0.0,
            width: 140.0,
            height: 28.0,
            radius: 14.0,
        })
    );
}

#[gpui_kit::test]
fn the_pill_redraws_only_for_a_new_appearance(cx: &mut TestAppContext) {
    use islandcast_core::island::{Appearance, PillOpacity};

    let window = cx.open_window(size(px(PILL.0), px(PILL.1)), |_, _| {
        Pill::new(|_| {}, |_| {})
    });
    let pill = window.root(cx).expect("the pill window is open");
    let notified = Rc::new(Cell::new(0));
    cx.update(|cx| {
        let notified = notified.clone();
        cx.observe(&pill, move |_, _| notified.set(notified.get() + 1))
            .detach();
    });
    assert_eq!(cx.read_entity(&pill, |pill, _| pill.tint()), 0.60);

    let solid = Appearance {
        opacity: PillOpacity::Solid,
        ..Appearance::default()
    };
    pill.update(cx, |pill, cx| pill.set_appearance(solid, cx));
    assert_eq!(cx.read_entity(&pill, |pill, _| pill.tint()), 0.82);
    pill.update(cx, |pill, cx| pill.set_appearance(solid, cx));
    cx.run_until_parked();
    assert_eq!(notified.get(), 1);
}

thread_local! {
    static TIMER_CLICKS: Cell<u32> = const { Cell::new(0) };
}

#[gpui_kit::test]
fn a_countdown_on_the_pill_takes_the_click_until_it_goes(cx: &mut TestAppContext) {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let left = clicks.clone();
    let window = cx.open_window(size(px(PILL.0), px(PILL.1)), |_, _| {
        Pill::new(move |_| left.borrow_mut().push("open"), |_| {})
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let mut timer = Timer::default();
    timer.start("5m".parse().expect("a valid timer"), Duration::ZERO);
    let face = Face::new(&timer, Duration::ZERO);
    let count = |_: &mut gpui_kit::App| TIMER_CLICKS.with(|clicks| clicks.set(clicks.get() + 1));
    window
        .update(&mut cx, |pill, _, cx| pill.set_timer(face, count, cx))
        .unwrap();
    let center = cx.update(|window, cx| {
        window.render_frame(cx);
        let size = window.viewport_size();
        point(size.width / 2., size.height / 2.)
    });

    cx.simulate_click(center, Default::default());
    assert_eq!(TIMER_CLICKS.with(Cell::get), 1);
    assert!(clicks.borrow().is_empty(), "the countdown took the click");

    window
        .update(&mut cx, |pill, _, cx| pill.set_timer(None, count, cx))
        .unwrap();
    cx.update(|window, cx| window.render_frame(cx));
    cx.simulate_click(center, Default::default());
    assert_eq!(clicks.borrow().as_slice(), ["open"]);
}

thread_local! {
    static ALARM_CLICKS: Cell<u32> = const { Cell::new(0) };
}

/// A frozen wall clock on UTC.
struct At(i64);

impl Clock for At {
    fn now(&self) -> i64 {
        self.0
    }

    fn offset(&self, _: i64) -> i32 {
        0
    }
}

#[gpui_kit::test]
fn a_ringing_alarm_takes_the_click_until_it_stops(cx: &mut TestAppContext) {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let left = clicks.clone();
    let window = cx.open_window(size(px(PILL.0), px(PILL.1)), |_, _| {
        Pill::new(move |_| left.borrow_mut().push("open"), |_| {})
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let mut alarms = Alarms::default();
    alarms.add("07:30".parse().unwrap(), &At(0)).unwrap();
    assert!(alarms.advance(&At(7 * 3600 + 30 * 60)));
    let count = |_: &mut gpui_kit::App| ALARM_CLICKS.with(|clicks| clicks.set(clicks.get() + 1));
    window
        .update(&mut cx, |pill, _, cx| {
            pill.set_alarm(alarms.ringing(), count, cx)
        })
        .unwrap();
    let center = cx.update(|window, cx| {
        window.render_frame(cx);
        let size = window.viewport_size();
        point(size.width / 2., size.height / 2.)
    });

    cx.simulate_click(center, Default::default());
    assert_eq!(ALARM_CLICKS.with(Cell::get), 1);
    assert!(
        clicks.borrow().is_empty(),
        "the ringing alarm took the click"
    );

    window
        .update(&mut cx, |pill, _, cx| pill.set_alarm(None, count, cx))
        .unwrap();
    cx.update(|window, cx| window.render_frame(cx));
    cx.simulate_click(center, Default::default());
    assert_eq!(clicks.borrow().as_slice(), ["open"]);
}

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[gpui_kit::test]
fn the_surface_grows_out_of_the_pill_and_shrinks_back_into_it(cx: &mut TestAppContext) {
    let outline = Rc::new(Cell::new(None));
    let closed = Rc::new(Cell::new(0));
    let (report, count) = (outline.clone(), closed.clone());
    let window = cx.open_window(size(px(PANEL.0), px(PANEL.1)), |_, cx| {
        let content = cx.new(|_| Blank);
        Morph::new(
            content.into(),
            PILL,
            PANEL,
            move |outline, _| report.set(Some(outline)),
            move |_| count.set(count.get() + 1),
        )
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let frame_after = |cx: &mut VisualTestContext, elapsed: u64| {
        cx.executor().advance_clock(Duration::from_millis(elapsed));
        cx.update(|window, cx| window.render_frame(cx));
        outline.get()
    };
    let resting = Outline {
        x: (PANEL.0 - PILL.0) / 2.0,
        y: 0.0,
        width: PILL.0,
        height: PILL.1,
        radius: PILL.1 / 2.0,
    };
    let open = Outline {
        x: 0.0,
        y: 0.0,
        width: PANEL.0,
        height: PANEL.1,
        radius: theme::radius::PANEL,
    };

    assert_eq!(
        frame_after(&mut cx, 0),
        None,
        "a closed surface has no outline"
    );

    window
        .update(&mut cx, |morph, _, cx| morph.open(cx))
        .unwrap();
    assert_eq!(
        frame_after(&mut cx, 0),
        Some(resting),
        "the grow starts at the pill"
    );
    let growing = frame_after(&mut cx, 60).expect("the surface is shown");
    assert!(growing.width > PILL.0 && growing.width < PANEL.0);
    assert!(growing.height > PILL.1 && growing.height < PANEL.1);
    assert_eq!(
        growing.x,
        (PANEL.0 - growing.width) / 2.0,
        "it stays centred"
    );
    assert_eq!(growing.y, 0.0, "it stays under the top edge");
    assert_eq!(frame_after(&mut cx, 180), Some(open));

    window
        .update(&mut cx, |morph, _, cx| morph.close(cx))
        .unwrap();
    let shrinking = frame_after(&mut cx, 60).expect("the surface is shown");
    assert!(shrinking.width > PILL.0 && shrinking.width < PANEL.0);
    assert_eq!(closed.get(), 0, "the shrink ended early");
    frame_after(&mut cx, 120);
    assert_eq!(closed.get(), 1, "the shrink ends once");
    assert!(
        !window
            .update(&mut cx, |morph, _, _| morph.is_shown())
            .unwrap()
    );
}

#[gpui_kit::test]
fn a_shrink_turned_around_keeps_growing_from_where_it_was(cx: &mut TestAppContext) {
    let outline = Rc::new(Cell::new(None));
    let report = outline.clone();
    let window = cx.open_window(size(px(PANEL.0), px(PANEL.1)), |_, cx| {
        let content = cx.new(|_| Blank);
        Morph::new(
            content.into(),
            PILL,
            PANEL,
            move |outline, _| report.set(Some(outline)),
            |_| {},
        )
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let width_after = |cx: &mut VisualTestContext, elapsed: u64| {
        cx.executor().advance_clock(Duration::from_millis(elapsed));
        cx.update(|window, cx| window.render_frame(cx));
        outline.get().map_or(0.0, |outline: Outline| outline.width)
    };

    window
        .update(&mut cx, |morph, _, cx| morph.open(cx))
        .unwrap();
    width_after(&mut cx, 200);
    window
        .update(&mut cx, |morph, _, cx| morph.close(cx))
        .unwrap();
    let before = width_after(&mut cx, 60);
    window
        .update(&mut cx, |morph, _, cx| morph.open(cx))
        .unwrap();
    let after = width_after(&mut cx, 0);
    assert!(
        (after - before).abs() < 1.0,
        "the turn jumped from {before} to {after}"
    );
    assert_eq!(width_after(&mut cx, 180), PANEL.0);
}

thread_local! {
    static NOTICE_PILL: std::cell::RefCell<Option<gpui_kit::WeakEntity<Pill>>> =
        const { std::cell::RefCell::new(None) };
}

#[gpui_kit::test]
fn a_notice_click_may_redraw_the_pill(cx: &mut TestAppContext) {
    use islandcast_core::bluetooth::LowBattery;

    fn dismiss(cx: &mut gpui_kit::App) {
        let pill = NOTICE_PILL.with_borrow(|pill| pill.clone().and_then(|pill| pill.upgrade()));
        if let Some(pill) = pill {
            pill.update(cx, |pill, cx| {
                pill.set_bluetooth_notice(None, dismiss, crate::images::Images::new(|_| None), cx);
            });
        }
    }

    let window = cx.open_window(size(px(PILL.0), px(PILL.1)), |_, _| {
        Pill::new(|_| {}, |_| {})
    });
    let pill = window.root(cx).expect("the pill window is open");
    NOTICE_PILL.set(Some(pill.downgrade()));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let notice = LowBattery {
        id: "mouse".into(),
        name: "Mouse".into(),
        level: 5,
    };
    window
        .update(&mut cx, |pill, _, cx| {
            pill.set_bluetooth_notice(
                Some(notice),
                dismiss,
                crate::images::Images::new(|_| None),
                cx,
            );
        })
        .unwrap();
    let center = cx.update(|window, cx| {
        window.render_frame(cx);
        let size = window.viewport_size();
        point(size.width / 2., size.height / 2.)
    });

    cx.simulate_click(center, Default::default());
    cx.run_until_parked();
    assert!(cx.read_entity(&pill, |pill, _| pill.bluetooth.is_none()));
}

thread_local! {
    static DICTATION_PILL: RefCell<Option<gpui_kit::WeakEntity<Pill>>> =
        const { RefCell::new(None) };
}

#[gpui_kit::test]
fn a_dictation_click_may_redraw_the_pill(cx: &mut TestAppContext) {
    use islandcast_core::dictation::Phase;

    // As the app does: a click while recording finishes, a click while transcribing cancels.
    fn click(cx: &mut gpui_kit::App) {
        let pill = DICTATION_PILL.with_borrow(|pill| pill.clone().and_then(|pill| pill.upgrade()));
        if let Some(pill) = pill {
            pill.update(cx, |pill, cx| {
                let next =
                    (pill.dictation == Some(Phase::Recording)).then_some(Phase::Transcribing);
                pill.set_dictation(next, click, cx);
            });
        }
    }

    cx.update(gpui_kit::init);
    let window = cx.open_window(size(px(PILL.0), px(PILL.1)), |_, _| {
        Pill::new(|_| {}, |_| {})
    });
    let pill = window.root(cx).expect("the pill window is open");
    DICTATION_PILL.set(Some(pill.downgrade()));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    window
        .update(&mut cx, |pill, _, cx| {
            pill.set_dictation(Some(Phase::Recording), click, cx);
        })
        .unwrap();
    for expected in [Some(Phase::Transcribing), None] {
        let center = cx.update(|window, cx| {
            window.render_frame(cx);
            let size = window.viewport_size();
            point(size.width / 2., size.height / 2.)
        });
        cx.simulate_click(center, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.read_entity(&pill, |pill, _| pill.dictation), expected);
    }
}

#[gpui_kit::test]
fn a_notice_over_the_countdown_takes_it_off_the_top(cx: &mut TestAppContext) {
    use islandcast_core::bluetooth::LowBattery;

    cx.update(gpui_kit::init);
    let window = cx.open_window(size(px(PILL.0), px(PILL.1)), |_, _| {
        Pill::new(|_| {}, |_| {})
    });
    let pill = window.root(cx).expect("the pill window is open");
    let on_top = |cx: &mut TestAppContext| cx.read_entity(&pill, |pill, _| pill.countdown_on_top());
    let mut timer = Timer::default();
    timer.start("5m".parse().expect("a valid timer"), Duration::ZERO);
    let face = Face::new(&timer, Duration::ZERO);
    pill.update(cx, |pill, cx| pill.set_timer(face, |_| {}, cx));
    assert!(on_top(cx));

    for phase in [
        islandcast_core::dictation::Phase::Recording,
        islandcast_core::dictation::Phase::Transcribing,
    ] {
        pill.update(cx, |pill, cx| pill.set_dictation(Some(phase), |_| {}, cx));
        assert!(!on_top(cx), "Dictation covers the countdown");
    }
    pill.update(cx, |pill, cx| pill.set_dictation(None, |_| {}, cx));
    assert!(on_top(cx));

    let notice = LowBattery {
        id: "mouse".into(),
        name: "Mouse".into(),
        level: 5,
    };
    let images = || crate::images::Images::new(|_| None);
    pill.update(cx, |pill, cx| {
        pill.set_bluetooth_notice(Some(notice), |_| {}, images(), cx);
    });
    assert!(!on_top(cx), "the notice covers the countdown");

    pill.update(cx, |pill, cx| {
        pill.set_bluetooth_notice(None, |_| {}, images(), cx);
    });
    assert!(on_top(cx));

    let mut alarms = Alarms::default();
    alarms.add("07:30".parse().unwrap(), &At(0)).unwrap();
    assert!(alarms.advance(&At(7 * 3600 + 30 * 60)));
    pill.update(cx, |pill, cx| pill.set_alarm(alarms.ringing(), |_| {}, cx));
    assert!(!on_top(cx), "a ringing alarm covers the countdown");
}
