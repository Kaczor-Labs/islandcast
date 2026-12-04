//! The island's own pages over fixed fixtures, and the pill states some of them drive. Every
//! clock is frozen, so two runs draw the same pixels.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::{AnyView, App, AppContext, Entity, HeadlessAppContext, Window};
use islandcast_core::alarm::{Alarms, Clock};
use islandcast_core::day::LocalClock;
use islandcast_core::day::agenda::{CalendarAccess, DayEvent};
use islandcast_core::day::board::DayBoard;
use islandcast_core::day::quotes::Quote;
use islandcast_core::day::weather::{Condition, DayPlace, Hour, Weather};
use islandcast_core::ipc::{Badge, Entry, Item, Tone};
use islandcast_core::music::{PlaybackState, Player, Report, Source, Track};
use islandcast_core::system_monitor::{
    CpuTicks, DiskReading, EjectOutcome, FOLLOW_UP, MemoryPressure, MemoryReading, NetworkCounters,
    ProcessReading, Sample, Volume, VolumeFlags,
};
use islandcast_core::timer::Timer;
use islandcast_ui::island::{Morph, Outline, Pill};
use islandcast_ui::launcher::Launcher;

use super::{PILL, STAGE, Scene, Stage, capture, images, launcher, options, palette};

/// Thursday 2026-12-03, 09:00 UTC.
const NOW: i64 = 1_796_288_400;
/// The monotonic time the music and timer fixtures were sampled at, and read back at.
const MONOTONIC: Duration = Duration::from_secs(3_600);

pub fn take(cx: &mut HeadlessAppContext, folder: &Path) {
    super::ai_usage_shots(cx, folder);
    let Scene {
        window,
        morph,
        view,
    } = launcher(cx, palette());
    let show = |cx: &mut HeadlessAppContext,
                name: &str,
                page: &dyn Fn(&mut Window, &mut App) -> AnyView| {
        cx.update_window(window, |_, window, cx| {
            let page = page(window, cx);
            view.update(cx, |view, cx| {
                view.present(window, cx);
                view.show_page_closed_by_escape(page, cx);
            });
            let height = view.read(cx).panel_height();
            morph.update(cx, |morph, cx| {
                morph.set_panel_height(height, cx);
                morph.open(cx);
            });
        })
        .expect("the launcher stage is open");
        cx.advance_clock(Duration::from_millis(400));
        capture(cx, window, folder, name);
    };
    system(cx, window, &morph, &view, folder);
    show(cx, "41-music-page.png", &|_, cx| {
        let mut player = Player::default();
        player.enable();
        player.apply(
            Report {
                source: Source::AppleMusic,
                state: PlaybackState::Playing,
                track: Some(Track {
                    title: "Northern Lights Over a Very Long Frozen Harbour".into(),
                    artist: "The Sample Ensemble".into(),
                    album: "Field Recordings, Volume Two".into(),
                    duration: Some(Duration::from_secs(245)),
                }),
                position: Some(Duration::from_secs(92)),
            },
            MONOTONIC,
        );
        let now_playing = player.now_playing().cloned();
        cx.new(|cx| {
            let mut page = islandcast_ui::music::Page::new(|| MONOTONIC, images());
            page.set_now_playing(now_playing, cx);
            page
        })
        .into()
    });
    show(cx, "42-day-page.png", &|window, cx| {
        cx.new(|cx| {
            let mut page = islandcast_ui::day::DayPage::new(images(), window, cx);
            page.show(
                islandcast_ui::day::DaySnapshot {
                    board: day_board(),
                    now: NOW,
                    clock: LocalClock::new("UTC", false),
                    fahrenheit: false,
                },
                cx,
            );
            page
        })
        .into()
    });
    show(cx, "43-timer-page.png", &|_, cx| {
        let face = islandcast_ui::timer::Face::new(&timer(), MONOTONIC);
        cx.new(|_| islandcast_ui::timer::Page::new(face, images()))
            .into()
    });
    show(cx, "44-alarms-page.png", &|_, cx| {
        let alarms = alarms();
        let (list, ringing) = (alarms.list().to_vec(), alarms.ringing());
        cx.new(|_| islandcast_ui::alarm::Page::new(list, ringing, images()))
            .into()
    });
    show(cx, "45-waiting-page.png", &|_, cx| {
        cx.new(|cx| {
            let mut page = islandcast_ui::ipc::Waiting::new(images());
            page.set_entries(waiting(), cx);
            page
        })
        .into()
    });
    pills(cx, folder);
}

/// The System page after its baseline and follow-up reads, so rates and CPU are filled in.
fn system(
    cx: &mut HeadlessAppContext,
    window: gpui_kit::AnyWindowHandle,
    morph: &Entity<Morph>,
    view: &Entity<Launcher>,
    folder: &Path,
) {
    use islandcast_ui::system_monitor::SystemPage;

    fn ejected(_: &str) -> EjectOutcome {
        EjectOutcome::Ejected
    }
    let page = cx.update(|cx| cx.new(|_| SystemPage::new(system_sample, ejected, images())));
    cx.update_window(window, |_, window, cx| {
        page.update(cx, |page, cx| page.start(cx));
        view.update(cx, |view, cx| {
            view.present(window, cx);
            view.show_page_closed_by_escape(page.clone().into(), cx);
        });
        let height = view.read(cx).panel_height();
        morph.update(cx, |morph, cx| {
            morph.set_panel_height(height, cx);
            morph.open(cx);
        });
    })
    .expect("the launcher stage is open");
    cx.run_until_parked();
    cx.advance_clock(FOLLOW_UP);
    cx.run_until_parked();
    page.update(cx, |page, cx| page.stop(cx));
    cx.advance_clock(Duration::from_millis(400));
    capture(cx, window, folder, "40-system-monitor-page.png");
}

/// Each read moves every counter on by the same step, a second apart.
fn system_sample() -> Sample {
    static BASE: OnceLock<Instant> = OnceLock::new();
    static READS: AtomicU32 = AtomicU32::new(0);
    let read = READS.fetch_add(1, Ordering::SeqCst);
    let at = *BASE.get_or_init(Instant::now) + Duration::from_secs(u64::from(read));
    let process = |pid, name: &str, cpu_ms: u64, footprint: u64| ProcessReading {
        pid,
        name: name.to_owned(),
        cpu_time: Duration::from_millis(cpu_ms * u64::from(read)),
        footprint,
    };
    let volume = |name: &str| Volume {
        path: format!("/Volumes/{name}"),
        name: name.to_owned(),
        flags: VolumeFlags {
            ejectable: Some(true),
            internal: Some(false),
            local: Some(true),
            root: Some(false),
        },
    };
    Sample {
        at,
        cpu: Some(CpuTicks {
            user: 340 * read,
            system: 120 * read,
            idle: 540 * read,
            nice: 0,
        }),
        memory: MemoryReading {
            used: 11 << 30,
            total: 16 << 30,
            pressure: MemoryPressure::Normal,
        },
        disk: Some(DiskReading {
            total: 500 << 30,
            free: 183 << 30,
        }),
        network: Some(NetworkCounters {
            received: 2_400_000 * u64::from(read),
            sent: 310_000 * u64::from(read),
        }),
        processes: vec![
            process(101, "Safari", 620, 1_900 << 20),
            process(102, "Music", 180, 420 << 20),
            process(103, "Terminal", 90, 160 << 20),
            process(104, "A Process With An Unusually Long Name", 40, 64 << 20),
        ],
        volumes: vec![volume("Backup Drive"), volume("Camera Card")],
    }
}

fn day_board() -> DayBoard {
    let mut board = DayBoard::default();
    board.set_visible(true);
    let place = DayPlace::new("Reykjavík", 64.1, -21.9).expect("a valid place");
    board.set_place(Some(place.clone()));
    let hour = |offset: i64, celsius, condition| Hour {
        unix: NOW + offset * 3_600,
        celsius,
        condition,
        is_day: true,
    };
    board.begin_weather(NOW, false);
    board.finish_weather(
        &place,
        NOW,
        Ok(Weather {
            current: hour(0, 2.0, Condition::PartlyCloudy),
            next: vec![
                hour(1, 3.0, Condition::Cloudy),
                hour(2, 3.0, Condition::Showers),
                hour(3, 4.0, Condition::Rain),
                hour(4, 3.0, Condition::MostlyClear),
                hour(5, 1.0, Condition::Clear),
            ],
        }),
    );
    let quotes = [
        ("AAPL", 231.42, 1.24),
        ("MSFT", 418.07, -0.56),
        ("SPY", 602.11, 0.08),
    ];
    board.set_symbols(quotes.iter().map(|(symbol, ..)| (*symbol).into()).collect());
    let symbols = board.begin_quotes(NOW, false);
    board.finish_quotes(
        &symbols,
        NOW,
        quotes
            .iter()
            .map(|&(symbol, price, change)| {
                (
                    symbol.into(),
                    Ok(Quote {
                        symbol: symbol.into(),
                        price,
                        change_percent: Some(change),
                        decimals: 2,
                    }),
                )
            })
            .collect(),
    );
    board.set_calendar(CalendarAccess {
        needs_access: false,
        authorized: true,
    });
    let event = |id: &str, title: &str, start: i64, minutes: i64, is_all_day| DayEvent {
        id: id.into(),
        title: title.into(),
        start_unix: NOW + start * 60,
        end_unix: NOW + (start + minutes) * 60,
        is_all_day,
    };
    board.set_events(vec![
        event(
            "holiday",
            "Office closed for the afternoon",
            -540,
            1_440,
            true,
        ),
        event("standup", "Standup", 30, 15, false),
        event(
            "review",
            "Design review of the quarterly planning document with the whole team",
            120,
            60,
            false,
        ),
        event("lunch", "Lunch", 180, 60, false),
        event("call", "Call with the printer", 330, 30, false),
    ]);
    board
}

/// A 25-minute countdown with a label, 7:48 left.
fn timer() -> Timer {
    let mut timer = Timer::default();
    timer.start(
        "25m Focus block".parse().expect("a valid timer"),
        MONOTONIC - Duration::from_secs(25 * 60 - 468),
    );
    timer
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

/// Three alarms: one ringing, one scheduled on weekdays, one switched off.
fn alarms() -> Alarms {
    let start = At(NOW - 3_600);
    let mut alarms = Alarms::default();
    for spec in [
        "09:00 Stretch",
        "9pm weekdays Wind down",
        "06:15 Early train",
    ] {
        alarms
            .add(spec.parse().expect("a valid alarm"), &start)
            .expect("the alarm is added");
    }
    let off = alarms.list()[2].id();
    alarms.set_enabled(off, false, &start);
    assert!(alarms.advance(&At(NOW)), "the 09:00 alarm rings");
    alarms
}

fn waiting() -> Vec<Entry> {
    let alert = |id: &str, source: &str, title: &str, detail: Option<&str>, url, tone| Entry {
        id: id.into(),
        item: Item::Alert {
            source: source.into(),
            title: title.into(),
            detail: detail.map(str::to_owned),
            target_url: url,
            tone,
        },
        expires: None,
    };
    vec![
        alert(
            "build",
            "CI",
            "Build failed on main",
            Some("3 tests failed in the release job"),
            Some("https://example.com/builds/42".into()),
            Tone::Danger,
        ),
        alert(
            "review",
            "Code review",
            "A pull request is waiting for your review, and its title runs far longer than one line of the page can hold",
            None,
            Some("https://example.com/pulls/7".into()),
            Tone::Warning,
        ),
        alert(
            "agent",
            "Agent",
            "Finished: tidy the release notes",
            Some("Ready to read"),
            None,
            Tone::Success,
        ),
    ]
}

type SetPill<'a> = dyn Fn(&mut Pill, &mut gpui_kit::Context<Pill>) + 'a;

/// The resting pill while the timer counts down, an alarm rings, and alerts wait.
fn pills(cx: &mut HeadlessAppContext, folder: &Path) {
    let face = islandcast_ui::timer::Face::new(&timer(), MONOTONIC).expect("the timer runs");
    let ringing = alarms().ringing().expect("an alarm rings");
    let badge = Badge::Alerts(waiting().len());
    let shots: [(&str, f64, &SetPill<'_>); 3] = [
        ("46-timer-pill.png", face.pill_width(), &|pill, cx| {
            pill.set_timer(Some(face.clone()), |_| {}, cx);
        }),
        (
            "47-alarm-pill.png",
            islandcast_ui::alarm::pill_width(&ringing),
            &|pill, cx| pill.set_alarm(Some(ringing.clone()), |_| {}, cx),
        ),
        (
            "48-waiting-pill.png",
            islandcast_ui::ipc::badge_width(Some(&badge), f64::from(PILL.0)),
            &|pill, cx| pill.set_push_badge(Some(badge.clone()), |_| {}, cx),
        ),
    ];
    for (name, width, set) in shots {
        let size = (width as f32, PILL.1);
        let (window, _) = cx
            .update(|cx| {
                gpui_kit::open_window(options(STAGE), cx, |_, cx| {
                    let pill = cx.new(|cx| {
                        let mut pill = Pill::new(|_| {}, |_| {});
                        set(&mut pill, cx);
                        pill
                    });
                    cx.new(|_| Stage {
                        size: STAGE,
                        outline: Rc::new(Cell::new(Outline {
                            x: 0.0,
                            y: 0.0,
                            width: size.0,
                            height: size.1,
                            radius: size.1 / 2.0,
                        })),
                        surface: pill.into(),
                        surface_size: size,
                        window_buttons: None,
                    })
                })
            })
            .expect("the stage opens");
        cx.simulate_window_scale_factor_change(window, 2.0);
        capture(cx, window, folder, name);
    }
}
