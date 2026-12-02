use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{TestAppContext, WindowOptions};
use islandcast_core::system_monitor::{
    CpuTicks, MemoryPressure, MemoryReading, NetworkCounters, ProcessReading, Volume, VolumeFlags,
};

use super::*;

fn sample(pressure: MemoryPressure) -> Sample {
    Sample {
        at: Instant::now(),
        cpu: Some(CpuTicks::default()),
        memory: MemoryReading {
            used: 1 << 33,
            total: 1 << 34,
            pressure,
        },
        disk: None,
        network: Some(NetworkCounters::default()),
        processes: vec![ProcessReading {
            pid: 42,
            name: "Finder".to_owned(),
            cpu_time: std::time::Duration::ZERO,
            footprint: 1 << 27,
        }],
        volumes: vec![Volume {
            path: "/Volumes/Stick".to_owned(),
            name: "Stick".to_owned(),
            flags: VolumeFlags {
                ejectable: Some(true),
                internal: Some(false),
                local: Some(true),
                root: Some(false),
            },
        }],
    }
}

fn ejected(_: &str) -> EjectOutcome {
    EjectOutcome::Ejected
}

static STOPPED_READS: AtomicUsize = AtomicUsize::new(0);

fn read_until_stopped() -> Sample {
    STOPPED_READS.fetch_add(1, Ordering::SeqCst);
    sample(MemoryPressure::Normal)
}

#[gpui_kit::test]
fn the_page_reads_a_baseline_a_follow_up_then_every_interval_until_stopped(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let page = cx.new(|_| SystemPage::new(read_until_stopped, ejected, Images::none()));
    page.update(cx, |page, cx| page.start(cx));
    cx.run_until_parked();
    assert_eq!(STOPPED_READS.load(Ordering::SeqCst), 1);
    cx.executor().advance_clock(FOLLOW_UP);
    cx.run_until_parked();
    assert_eq!(STOPPED_READS.load(Ordering::SeqCst), 2);
    cx.executor().advance_clock(SAMPLE_INTERVAL);
    cx.run_until_parked();
    assert_eq!(STOPPED_READS.load(Ordering::SeqCst), 3);

    page.update(cx, |page, cx| page.stop(cx));
    cx.executor().advance_clock(SAMPLE_INTERVAL * 30);
    cx.run_until_parked();
    assert_eq!(
        STOPPED_READS.load(Ordering::SeqCst),
        3,
        "no read after stop"
    );
    assert!(!page.read_with(cx, |page, _| page.is_sampling()));
}

static DROPPED_READS: AtomicUsize = AtomicUsize::new(0);

fn read_until_dropped() -> Sample {
    DROPPED_READS.fetch_add(1, Ordering::SeqCst);
    sample(MemoryPressure::Normal)
}

#[gpui_kit::test]
fn dropping_the_page_ends_its_reads(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let page = cx.new(|_| SystemPage::new(read_until_dropped, ejected, Images::none()));
    page.update(cx, |page, cx| page.start(cx));
    cx.run_until_parked();
    drop(page);
    cx.executor().advance_clock(SAMPLE_INTERVAL * 30);
    cx.run_until_parked();
    assert_eq!(DROPPED_READS.load(Ordering::SeqCst), 1);
}

fn read_critical() -> Sample {
    sample(MemoryPressure::Critical)
}

#[gpui_kit::test]
fn critical_pressure_reaches_the_pill_and_the_page_draws_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| SystemPage::new(read_critical, ejected, Images::none()))
            })
        })
        .expect("the window opens");
    let badges = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|cx| {
        let badges = badges.clone();
        cx.subscribe(&page, move |_, intent: &Intent, _| {
            badges.borrow_mut().push(*intent);
        })
        .detach();
    });
    page.update(cx, |page, cx| page.start(cx));
    cx.run_until_parked();
    assert_eq!(*badges.borrow(), [Intent::Badge(Some(Hot::Memory))]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("system-eject-/Volumes/Stick", cx);
    })
    .expect("the window is open");
    cx.run_until_parked();
    assert_eq!(
        page.read_with(cx, |page, _| page
            .monitor
            .ejections()
            .state("/Volumes/Stick")),
        EjectState::Ejected
    );
    page.update(cx, |page, cx| page.stop(cx));
    assert_eq!(
        page.read_with(cx, |page, _| page.badge()),
        Some(Hot::Memory)
    );
}

fn read_normal() -> Sample {
    sample(MemoryPressure::Normal)
}

#[gpui_kit::test]
fn a_fresh_page_clears_a_warning_the_pill_still_shows(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let page = cx.new(|_| SystemPage::new(read_normal, ejected, Images::none()));
    let badges = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|cx| {
        let badges = badges.clone();
        cx.subscribe(&page, move |_, intent: &Intent, _| {
            badges.borrow_mut().push(*intent);
        })
        .detach();
    });
    page.update(cx, |page, cx| page.start(cx));
    cx.run_until_parked();
    assert_eq!(*badges.borrow(), [Intent::Badge(None)]);
    cx.executor().advance_clock(FOLLOW_UP);
    cx.run_until_parked();
    assert_eq!(badges.borrow().len(), 1, "an unchanged badge is sent once");
}
