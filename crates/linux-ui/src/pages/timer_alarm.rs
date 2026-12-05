use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_core::alarm::{Alarm, Ringing, Spec as AlarmSpec};
use islandcast_core::timer::{Clock as TimerClock, Spec as TimerSpec, State as TimerState, Timer};

use crate::island::surface::SurfaceMode;
use crate::pages::{apply_surface_classes, make_badge};
use crate::style::Finish;
use crate::style_tokens;

pub struct TimerAlarmView {
    pub root: gtk4::Box,
    countdown_label: Option<gtk4::Label>,
}

impl TimerAlarmView {
    pub fn update_countdown(&self, timer: &Timer, now: Duration) {
        let Some(lbl) = &self.countdown_label else {
            return;
        };
        let clock_str = format_timer_clock(timer, now);
        lbl.set_text(&clock_str);
    }
}

fn format_timer_clock(timer: &Timer, now: Duration) -> String {
    match timer.state() {
        TimerState::Idle => "00:00".to_owned(),
        TimerState::Finished { .. } => "Done".to_owned(),
        _ => timer
            .remaining(now)
            .map(|rem| TimerClock::new(rem).to_string())
            .unwrap_or_else(|| "00:00".to_owned()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerAlarmTab {
    Timer,
    Alarms,
}

pub struct TimerAlarmCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_select_tab: Rc<dyn Fn(TimerAlarmTab)>,
    pub on_start_timer: Rc<dyn Fn(TimerSpec)>,
    pub on_toggle_timer: Rc<dyn Fn()>,
    pub on_add_minute: Rc<dyn Fn()>,
    pub on_reset_timer: Rc<dyn Fn()>,
    pub on_stop_timer: Rc<dyn Fn()>,
    pub on_add_alarm: Rc<dyn Fn(AlarmSpec)>,
    pub on_toggle_alarm: Rc<dyn Fn(u64, bool)>,
    pub on_delete_alarm: Rc<dyn Fn(u64)>,
    pub on_snooze_alarm: Rc<dyn Fn()>,
    pub on_dismiss_alarm: Rc<dyn Fn()>,
}

#[allow(clippy::too_many_arguments)]
pub fn build_timer_alarm_widget(
    tab: TimerAlarmTab,
    timer: &Timer,
    timer_now: Duration,
    alarms: &[Alarm],
    ringing: Option<&Ringing>,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: TimerAlarmCallbacks,
) -> gtk4::Box {
    build_timer_alarm_view(
        tab, timer, timer_now, alarms, ringing, finish, surface, callbacks,
    )
    .root
}

#[allow(clippy::too_many_arguments)]
pub fn build_timer_alarm_view(
    tab: TimerAlarmTab,
    timer: &Timer,
    timer_now: Duration,
    alarms: &[Alarm],
    ringing: Option<&Ringing>,
    finish: Finish,
    surface: SurfaceMode,
    callbacks: TimerAlarmCallbacks,
) -> TimerAlarmView {
    let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    root.add_css_class("island");
    root.set_hexpand(true);
    root.set_vexpand(true);
    apply_surface_classes(&root, finish, surface, false);

    // Header: Back + title + segmented tabs
    let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    header.set_margin_top(style_tokens::SPACE_3);
    header.set_margin_start(style_tokens::SPACE_3);
    header.set_margin_end(style_tokens::SPACE_3);
    header.set_valign(Align::Center);

    let back = gtk4::Button::from_icon_name("go-previous-symbolic");
    back.add_css_class("ic-ghost");
    back.add_css_class("icon-size-lg");
    back.set_tooltip_text(Some("Back"));
    let on_back = callbacks.on_back.clone();
    back.connect_clicked(move |_| on_back());
    header.append(&back);

    let title = gtk4::Label::new(Some(match tab {
        TimerAlarmTab::Timer => "Timer",
        TimerAlarmTab::Alarms => "Alarms",
    }));
    title.set_hexpand(true);
    title.set_halign(Align::Start);
    title.add_css_class("text-lg");
    title.add_css_class("fw-semibold");
    title.add_css_class("text-strong");
    header.append(&title);

    for (choice, lbl) in [
        (TimerAlarmTab::Timer, "Timer"),
        (TimerAlarmTab::Alarms, "Alarms"),
    ] {
        let btn = gtk4::Button::with_label(lbl);
        btn.add_css_class("ic-chip");
        btn.add_css_class("text-xs");
        if choice == tab {
            btn.add_css_class("active");
        }
        let on_tab = callbacks.on_select_tab.clone();
        btn.connect_clicked(move |_| on_tab(choice));
        header.append(&btn);
    }
    root.append(&header);

    // Ringing banner if an alarm is currently ringing
    if let Some(ring) = ringing {
        let banner = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        banner.add_css_class("bento-tile");
        banner.set_margin_start(style_tokens::SPACE_3);
        banner.set_margin_end(style_tokens::SPACE_3);

        let badge = make_badge("RINGING", Some("warning"));
        banner.append(&badge);

        let desc = match ring.label() {
            Some(l) => format!("{} · {l}", ring.time()),
            None => format!("{}", ring.time()),
        };
        let lbl = gtk4::Label::new(Some(&desc));
        lbl.set_hexpand(true);
        lbl.set_halign(Align::Start);
        lbl.add_css_class("text-md");
        lbl.add_css_class("fw-semibold");
        lbl.add_css_class("numeric");
        lbl.add_css_class("text-strong");
        banner.append(&lbl);

        let snooze = gtk4::Button::with_label("Snooze 5m");
        snooze.add_css_class("ic-ghost");
        snooze.add_css_class("text-xs");
        snooze.set_valign(Align::Center);
        let on_snz = callbacks.on_snooze_alarm.clone();
        snooze.connect_clicked(move |_| on_snz());
        banner.append(&snooze);

        let dismiss = gtk4::Button::with_label("Dismiss");
        dismiss.add_css_class("primary");
        dismiss.add_css_class("text-xs");
        dismiss.set_valign(Align::Center);
        let on_dis = callbacks.on_dismiss_alarm.clone();
        dismiss.connect_clicked(move |_| on_dis());
        banner.append(&dismiss);
        root.append(&banner);
    }

    let countdown_label = match tab {
        TimerAlarmTab::Timer => Some(build_timer_body(&root, timer, timer_now, &callbacks)),
        TimerAlarmTab::Alarms => {
            build_alarms_body(&root, alarms, &callbacks);
            None
        }
    };
    TimerAlarmView {
        root,
        countdown_label,
    }
}

fn build_timer_body(
    root: &gtk4::Box,
    timer: &Timer,
    now: Duration,
    callbacks: &TimerAlarmCallbacks,
) -> gtk4::Label {
    let body = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_3);
    body.set_margin_top(style_tokens::SPACE_1);
    body.set_margin_start(style_tokens::SPACE_3);
    body.set_margin_end(style_tokens::SPACE_3);
    body.set_margin_bottom(style_tokens::SPACE_3);
    body.set_vexpand(true);
    body.set_valign(Align::Start);

    let card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_3);
    card.add_css_class("bento-tile");

    let clock_str = format_timer_clock(timer, now);
    let big = gtk4::Label::new(Some(&clock_str));
    big.add_css_class("text-3xl");
    big.add_css_class("fw-bold");
    big.add_css_class("numeric");
    big.add_css_class("text-strong");
    big.set_halign(Align::Center);
    card.append(&big);

    if let Some(lbl) = timer.label() {
        let sub = gtk4::Label::new(Some(lbl));
        sub.add_css_class("text-sm");
        sub.add_css_class("text-secondary");
        sub.set_halign(Align::Center);
        card.append(&sub);
    }

    // Active controls
    if !matches!(timer.state(), TimerState::Idle) {
        let controls = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        controls.set_halign(Align::Center);

        if matches!(
            timer.state(),
            TimerState::Running { .. } | TimerState::Paused { .. }
        ) {
            let toggle =
                gtk4::Button::with_label(if matches!(timer.state(), TimerState::Running { .. }) {
                    "Pause"
                } else {
                    "Resume"
                });
            toggle.add_css_class("primary");
            let on_t = callbacks.on_toggle_timer.clone();
            toggle.connect_clicked(move |_| on_t());
            controls.append(&toggle);
        }

        let plus1 = gtk4::Button::with_label("+1m");
        plus1.add_css_class("ic-ghost");
        plus1.add_css_class("numeric");
        let on_add = callbacks.on_add_minute.clone();
        plus1.connect_clicked(move |_| on_add());
        controls.append(&plus1);

        let reset = gtk4::Button::with_label("Reset");
        reset.add_css_class("ic-ghost");
        let on_r = callbacks.on_reset_timer.clone();
        reset.connect_clicked(move |_| on_r());
        controls.append(&reset);

        let stop = gtk4::Button::with_label("Stop");
        stop.add_css_class("ic-destructive");
        let on_s = callbacks.on_stop_timer.clone();
        stop.connect_clicked(move |_| on_s());
        controls.append(&stop);
        card.append(&controls);
    }

    // Quick presets
    let presets = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    presets.set_halign(Align::Center);
    for (spec_str, label) in [
        ("5m", "5 min"),
        ("15m", "15 min"),
        ("25m Focus", "25 min"),
        ("45m Deep Work", "45 min"),
    ] {
        let btn = gtk4::Button::with_label(label);
        btn.add_css_class("ic-chip");
        btn.add_css_class("numeric");
        let on_start = callbacks.on_start_timer.clone();
        let spec_owned = spec_str.to_owned();
        btn.connect_clicked(move |_| {
            if let Ok(spec) = spec_owned.parse::<TimerSpec>() {
                on_start(spec);
            }
        });
        presets.append(&btn);
    }
    card.append(&presets);

    // Custom timer input
    let custom_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    custom_row.set_valign(Align::Center);
    let custom_entry = gtk4::Entry::new();
    custom_entry.add_css_class("ic-input");
    custom_entry.set_hexpand(true);
    custom_entry.set_valign(Align::Center);
    custom_entry.set_placeholder_text(Some("Custom timer, e.g. 10m Tea or 1h 30m"));
    let start_btn = gtk4::Button::with_label("Start");
    start_btn.add_css_class("primary");
    start_btn.set_valign(Align::Center);
    let err_lbl = gtk4::Label::new(None);
    err_lbl.add_css_class("text-xs");
    err_lbl.add_css_class("text-destructive");
    err_lbl.set_halign(Align::Start);
    err_lbl.set_visible(false);

    let submit_entry = custom_entry.clone();
    let submit_err = err_lbl.clone();
    let on_start = callbacks.on_start_timer.clone();
    let submit = Rc::new(move || {
        let raw = submit_entry.text().to_string();
        match raw.parse::<TimerSpec>() {
            Ok(spec) => {
                submit_err.set_visible(false);
                on_start(spec);
            }
            Err(e) => {
                submit_err.set_text(&e.to_string());
                submit_err.set_visible(true);
            }
        }
    });
    let s1 = submit.clone();
    custom_entry.connect_activate(move |_| s1());
    start_btn.connect_clicked(move |_| submit());

    custom_row.append(&custom_entry);
    custom_row.append(&start_btn);
    card.append(&custom_row);
    card.append(&err_lbl);

    body.append(&card);
    root.append(&body);
    big
}

fn build_alarms_body(root: &gtk4::Box, alarms: &[Alarm], callbacks: &TimerAlarmCallbacks) {
    let add_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
    add_row.set_valign(Align::Center);
    add_row.set_margin_start(style_tokens::SPACE_3);
    add_row.set_margin_end(style_tokens::SPACE_3);

    let entry = gtk4::Entry::new();
    entry.add_css_class("ic-input");
    entry.set_hexpand(true);
    entry.set_valign(Align::Center);
    entry.set_placeholder_text(Some("Add alarm, e.g. 07:30 Standup weekdays"));
    let add_btn = gtk4::Button::with_label("Add");
    add_btn.add_css_class("primary");
    add_btn.set_valign(Align::Center);
    let err_lbl = gtk4::Label::new(None);
    err_lbl.add_css_class("text-xs");
    err_lbl.add_css_class("text-destructive");
    err_lbl.set_margin_start(style_tokens::SPACE_3);
    err_lbl.set_halign(Align::Start);
    err_lbl.set_visible(false);

    let ent_ref = entry.clone();
    let err_ref = err_lbl.clone();
    let on_add = callbacks.on_add_alarm.clone();
    let submit = Rc::new(move || {
        let raw = ent_ref.text().to_string();
        match raw.parse::<AlarmSpec>() {
            Ok(spec) => {
                err_ref.set_visible(false);
                on_add(spec);
            }
            Err(e) => {
                err_ref.set_text(&e.to_string());
                err_ref.set_visible(true);
            }
        }
    });
    let s1 = submit.clone();
    entry.connect_activate(move |_| s1());
    add_btn.connect_clicked(move |_| submit());

    add_row.append(&entry);
    add_row.append(&add_btn);
    root.append(&add_row);
    root.append(&err_lbl);

    let list = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    list.set_margin_start(style_tokens::SPACE_3);
    list.set_margin_end(style_tokens::SPACE_3);
    list.set_margin_bottom(style_tokens::SPACE_3);

    if alarms.is_empty() {
        let empty = gtk4::Label::new(Some("No alarms scheduled."));
        empty.add_css_class("text-sm");
        empty.add_css_class("text-secondary");
        empty.set_margin_top(style_tokens::SPACE_6);
        empty.set_halign(Align::Center);
        list.append(&empty);
    } else {
        for alarm in alarms {
            let card = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_3);
            card.add_css_class("bento-tile");
            card.set_valign(Align::Center);

            let time_lbl = gtk4::Label::new(Some(&alarm.time().to_string()));
            time_lbl.add_css_class("text-xl");
            time_lbl.add_css_class("fw-semibold");
            time_lbl.add_css_class("numeric");
            time_lbl.add_css_class("text-strong");
            card.append(&time_lbl);

            let meta = gtk4::Box::new(Orientation::Vertical, 2);
            meta.set_hexpand(true);
            let title_txt = alarm.label().unwrap_or("Alarm");
            let t = gtk4::Label::new(Some(title_txt));
            t.set_halign(Align::Start);
            t.add_css_class("text-base");
            t.add_css_class("text-strong");
            let rep = gtk4::Label::new(Some(&alarm.repeat().to_string()));
            rep.set_halign(Align::Start);
            rep.add_css_class("text-xs");
            rep.add_css_class("text-secondary");
            meta.append(&t);
            meta.append(&rep);
            card.append(&meta);

            let sw = gtk4::Switch::new();
            sw.set_active(alarm.is_enabled());
            sw.set_valign(Align::Center);
            let aid = alarm.id();
            let on_tog = callbacks.on_toggle_alarm.clone();
            sw.connect_state_set(move |_, active| {
                on_tog(aid, active);
                glib::Propagation::Proceed
            });
            card.append(&sw);

            let del = gtk4::Button::from_icon_name("user-trash-symbolic");
            del.add_css_class("ic-ghost");
            del.set_tooltip_text(Some("Delete alarm"));
            let on_del = callbacks.on_delete_alarm.clone();
            del.connect_clicked(move |_| on_del(aid));
            card.append(&del);

            list.append(&card);
        }
    }

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&list)
        .build();
    scroll.set_margin_bottom(style_tokens::SPACE_3);
    root.append(&scroll);
}
