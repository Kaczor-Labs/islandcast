use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
use islandcast_core::alarm::{Alarms, Clock};

use super::{Intent, Page, pill_text};
use crate::images::Images;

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

/// Two alarms, the first ringing.
fn alarms() -> Alarms {
    let mut alarms = Alarms::default();
    alarms
        .add("07:30 standup".parse().unwrap(), &At(0))
        .unwrap();
    alarms.add("9pm weekdays".parse().unwrap(), &At(0)).unwrap();
    assert!(alarms.advance(&At(7 * 3600 + 30 * 60)));
    alarms
}

fn open(
    alarms: &Alarms,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<Page>, Rc<RefCell<Vec<Intent>>>) {
    cx.update(gpui_kit::init);
    let (list, ringing) = (alarms.list().to_vec(), alarms.ringing());
    let (window, page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Page::new(list, ringing, Images::none()))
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
    let (window, _, intents) = open(&alarms(), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("alarm-snooze", cx);
        window.click("alarm-dismiss", cx);
        window.click(("alarm-enabled", 2_usize), cx);
        window.click(("alarm-delete", 1_usize), cx);
        window.click("alarm-back", cx);
    })
    .expect("the window is open");
    assert_eq!(
        *intents.borrow(),
        [
            Intent::Snooze,
            Intent::Dismiss,
            Intent::SetEnabled(2, false),
            Intent::Delete(1),
            Intent::Close,
        ]
    );
}

#[gpui_kit::test]
fn snooze_and_dismiss_show_only_while_an_alarm_rings(cx: &mut TestAppContext) {
    let (window, page, _) = open(&Alarms::default(), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("alarm-snooze").is_none());
        assert!(window.try_find("alarm-dismiss").is_none());
        assert!(
            window.try_find(("alarm-enabled", 1_usize)).is_none(),
            "no alarms, no rows"
        );
    })
    .expect("the window is open");

    let ringing = alarms();
    cx.update(|cx| {
        page.update(cx, |page, cx| {
            page.set_alarms(ringing.list().to_vec(), ringing.ringing(), cx)
        })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("alarm-snooze").is_some());
        assert!(window.try_find("alarm-dismiss").is_some());
        assert!(window.try_find(("alarm-enabled", 2_usize)).is_some());
        assert!(window.try_find(("alarm-delete", 2_usize)).is_some());
    })
    .expect("the window is open");
}

#[test]
fn the_pill_names_the_ringing_alarm() {
    let ringing = alarms().ringing().expect("an alarm rings");
    assert_eq!(pill_text(&ringing), "Alarm 07:30");
}
