use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
use islandcast_core::day::LocalClock;
use islandcast_core::day::agenda::{CalendarAccess, DayEvent};
use islandcast_core::day::board::{DayBoard, WEATHER_INTERVAL};
use islandcast_core::day::quotes::Quote;
use islandcast_core::day::weather::{Condition, DayPlace, Hour, Weather};

use super::*;
use crate::images::Images;

const NOW: i64 = 10_000;

fn full_board() -> DayBoard {
    let mut board = DayBoard::default();
    board.set_visible(true);
    let place = DayPlace::new("Oslo", 59.9, 10.7).unwrap();
    board.set_place(Some(place.clone()));
    let hour = |unix| Hour {
        unix,
        celsius: 4.0,
        condition: Condition::Snow,
        is_day: true,
    };
    board.begin_weather(0, false);
    board.finish_weather(
        &place,
        0,
        Ok(Weather {
            current: hour(0),
            next: (1..=5).map(|n| hour(n * 3600)).collect(),
        }),
    );
    board.set_symbols(vec!["AAPL".into(), "MSFT".into()]);
    let symbols = board.begin_quotes(NOW, false);
    board.finish_quotes(
        &symbols,
        NOW,
        vec![(
            "AAPL".into(),
            Ok(Quote {
                symbol: "AAPL".into(),
                price: 200.0,
                change_percent: Some(1.5),
                decimals: 2,
            }),
        )],
    );
    board.set_calendar(CalendarAccess {
        needs_access: false,
        authorized: true,
    });
    board.set_events(
        (0..7)
            .map(|n| DayEvent {
                id: format!("e{n}"),
                title: format!("Event {n}"),
                start_unix: NOW + 600 * n,
                end_unix: NOW + 600 * n + 300,
                is_all_day: false,
            })
            .collect(),
    );
    board
}

fn open(
    board: DayBoard,
    now: i64,
    cx: &mut TestAppContext,
) -> (
    AnyWindowHandle,
    Entity<DayPage>,
    Rc<RefCell<Vec<DayIntent>>>,
) {
    cx.update(gpui_kit::init);
    let (window, page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| DayPage::new(Images::none(), window, cx))
            })
        })
        .expect("the window opens");
    page.update(cx, |page, cx| {
        page.show(
            DaySnapshot {
                board,
                now,
                clock: LocalClock::new("UTC", false),
                fahrenheit: false,
            },
            cx,
        )
    });
    let intents = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let intents = intents.clone();
        cx.subscribe(&page, move |_, intent: &DayIntent, _| {
            intents.borrow_mut().push(*intent)
        })
        .detach();
    });
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("the window is open");
    (window, page, intents)
}

#[gpui_kit::test]
fn the_page_lists_weather_quotes_and_five_events(cx: &mut TestAppContext) {
    let (window, _, _) = open(full_board(), WEATHER_INTERVAL + 60, cx);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("day-weather").is_some());
        assert!(window.try_find("day-weather-stale").is_some());
        for hour in [
            "day-hour-3600",
            "day-hour-7200",
            "day-hour-10800",
            "day-hour-14400",
            "day-hour-18000",
        ] {
            assert!(window.try_find(hour).is_some(), "{hour}");
        }
        assert!(window.try_find("day-quote-AAPL").is_some());
        assert!(window.try_find("day-quote-MSFT").is_some());
        assert!(window.try_find("day-event-e4").is_some());
        assert!(window.try_find("day-event-e5").is_none());
        assert!(window.try_find("day-events-more").is_some());
        assert!(window.try_find("day-weather-hint").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn an_unset_page_says_where_to_set_it(cx: &mut TestAppContext) {
    let mut board = DayBoard::default();
    board.set_visible(true);
    let (window, _, _) = open(board, NOW, cx);
    cx.update_window(window, |_, window, _| {
        for hint in ["day-weather-hint", "day-markets-hint", "day-events-hint"] {
            assert!(window.try_find(hint).is_some(), "{hint}");
        }
        assert!(window.try_find("day-weather-stale").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn refresh_and_back_report_intents_and_cmd_r_refreshes_only_while_shown(cx: &mut TestAppContext) {
    let (window, page, intents) = open(full_board(), NOW, cx);
    cx.update_window(window, |_, window, cx| {
        window.click("day-refresh", cx);
        window.press("cmd-r", cx);
        window.click("day-back", cx);
    })
    .expect("the window is open");
    assert_eq!(
        *intents.borrow(),
        [DayIntent::Refresh, DayIntent::Refresh, DayIntent::Close]
    );
    intents.borrow_mut().clear();
    page.update(cx, |page, cx| {
        page.show(
            DaySnapshot {
                board: DayBoard::default(),
                now: NOW,
                clock: LocalClock::new("UTC", false),
                fahrenheit: false,
            },
            cx,
        )
    });
    cx.update_window(window, |_, window, cx| window.press("cmd-r", cx))
        .expect("the window is open");
    assert!(intents.borrow().is_empty());
}
