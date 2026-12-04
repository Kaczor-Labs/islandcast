//! The island's views: the resting pill and the surface that grows out of it.

use std::rc::Rc;
use std::time::Instant;

use gpui_kit::base::Root;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, Context, Entity, MouseButton, Result, Window, WindowOptions,
    div, prelude::*, px, transparent_black,
};

use islandcast_core::island::Appearance;

use crate::theme;

#[cfg(test)]
mod tests;

/// Opens a window for a surface that draws its own shape. The Kit root keeps its layers and
/// loses its opaque fill, so the window stays clear wherever the view paints nothing.
///
/// # Errors
///
/// Fails when the platform cannot open the window.
pub fn open_clear_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> Result<(AnyWindowHandle, Entity<V>)> {
    let (window, view) = gpui_kit::open_window(options, cx, build)?;
    window.update(cx, |_, window, cx| {
        Root::update(window, cx, |root, _, _| {
            root.style().background = Some(transparent_black().into());
        });
    })?;
    Ok((window, view))
}

/// Hides the pill's system notice.
pub type Dismiss = Rc<dyn Fn(&mut App)>;
type PillAction = dyn Fn(&mut App);

/// The resting island: a dark tint and a thin light edge over the window's blur.
pub struct Pill {
    on_click: Box<dyn Fn(&mut App)>,
    on_secondary_click: Box<dyn Fn(&mut App)>,
    level_indicator: Option<gpui_kit::Entity<crate::display_sound::Indicator>>,
    download_activity: Option<crate::downloads_extras::IslandActivity>,
    reveal_download: Option<fn(&std::path::Path)>,
    archive: Option<crate::archives::Notice>,
    archive_images: Option<crate::images::Images>,
    archive_action: Option<fn(&mut App)>,
    script_card: Option<islandcast_core::script_commands::Card>,
    script_card_images: Option<crate::images::Images>,
    script_card_action: Option<fn(&mut App)>,
    appearance: Appearance,
    system_notice: Option<islandcast_core::system_notices::Notice>,
    system_images: Option<crate::images::Images>,
    dismiss_system_notice: Option<Dismiss>,
    bluetooth: Option<islandcast_core::bluetooth::LowBattery>,
    bluetooth_images: Option<crate::images::Images>,
    bluetooth_dismiss: Option<fn(&mut App)>,
    monitor: Option<islandcast_core::system_monitor::Hot>,
    monitor_images: Option<crate::images::Images>,
    push_badge: Option<islandcast_core::ipc::Badge>,
    push_action: Option<fn(&mut App)>,
    dictation: Option<islandcast_core::dictation::Phase>,
    dictation_action: Option<fn(&mut App)>,
    timer: Option<crate::timer::Face>,
    timer_action: Option<fn(&mut App)>,
    music: Option<islandcast_core::music::Summary>,
    music_images: Option<crate::images::Images>,
    on_music: Option<Box<PillAction>>,
    alarm: Option<islandcast_core::alarm::Ringing>,
    alarm_action: Option<fn(&mut App)>,
}

impl Pill {
    pub fn new(
        on_click: impl Fn(&mut App) + 'static,
        on_secondary_click: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            on_click: Box::new(on_click),
            on_secondary_click: Box::new(on_secondary_click),
            level_indicator: None,
            download_activity: None,
            reveal_download: None,
            archive: None,
            archive_images: None,
            archive_action: None,
            script_card: None,
            script_card_images: None,
            script_card_action: None,
            appearance: Appearance::default(),
            system_notice: None,
            system_images: None,
            dismiss_system_notice: None,
            bluetooth: None,
            bluetooth_images: None,
            bluetooth_dismiss: None,
            monitor: None,
            monitor_images: None,
            push_badge: None,
            push_action: None,
            dictation: None,
            dictation_action: None,
            timer: None,
            timer_action: None,
            music: None,
            music_images: None,
            on_music: None,
            alarm: None,
            alarm_action: None,
        }
    }

    pub fn set_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        if self.appearance != appearance {
            self.appearance = appearance;
            cx.notify();
        }
    }

    /// The resting tint's alpha.
    pub fn tint(&self) -> f32 {
        self.appearance.opacity.tint_alpha()
    }

    pub fn with_level_indicator(
        mut self,
        indicator: gpui_kit::Entity<crate::display_sound::Indicator>,
    ) -> Self {
        self.level_indicator = Some(indicator);
        self
    }

    /// Updates the resting pill's download slot without altering the launcher.
    pub fn set_download_activity(
        &mut self,
        activity: Option<crate::downloads_extras::IslandActivity>,
        cx: &mut Context<Self>,
    ) {
        if self.download_activity != activity {
            self.download_activity = activity;
            cx.notify();
        }
    }

    pub fn set_archive_notice(
        &mut self,
        notice: Option<crate::archives::Notice>,
        action: fn(&mut App),
        images: crate::images::Images,
        cx: &mut Context<Self>,
    ) {
        self.archive_action = Some(action);
        if self.archive != notice {
            self.archive_images.get_or_insert(images);
            self.archive = notice;
            cx.notify();
        }
    }

    /// Shows a script command's card, or takes it down with `None`. A click on it runs `action`.
    pub fn set_script_card(
        &mut self,
        card: Option<islandcast_core::script_commands::Card>,
        action: fn(&mut App),
        images: crate::images::Images,
        cx: &mut Context<Self>,
    ) {
        self.script_card_action = Some(action);
        if self.script_card != card {
            self.script_card_images.get_or_insert(images);
            self.script_card = card;
            cx.notify();
        }
    }

    /// Shows a low disk or low battery notice in the pill, below a level or an archive.
    /// A click on it calls `dismiss`.
    pub fn set_system_notice(
        &mut self,
        notice: Option<islandcast_core::system_notices::Notice>,
        dismiss: Dismiss,
        images: crate::images::Images,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_system_notice = Some(dismiss);
        if self.system_notice != notice {
            self.system_images.get_or_insert(images);
            self.system_notice = notice;
            cx.notify();
        }
    }

    /// Shows or clears the low-battery notice; a click on it calls `dismiss`.
    pub fn set_bluetooth_notice(
        &mut self,
        notice: Option<islandcast_core::bluetooth::LowBattery>,
        dismiss: fn(&mut App),
        images: crate::images::Images,
        cx: &mut Context<Self>,
    ) {
        self.bluetooth_dismiss = Some(dismiss);
        if self.bluetooth != notice {
            self.bluetooth_images.get_or_insert(images);
            self.bluetooth = notice;
            cx.notify();
        }
    }

    /// Shows the System Monitor's warning while nothing else holds the pill.
    pub fn set_system_badge(
        &mut self,
        badge: Option<islandcast_core::system_monitor::Hot>,
        images: crate::images::Images,
        cx: &mut Context<Self>,
    ) {
        if self.monitor != badge {
            self.monitor_images.get_or_insert(images);
            self.monitor = badge;
            cx.notify();
        }
    }

    /// Shows the playing track's line while no other activity holds the pill. A click on it
    /// runs `open`.
    pub fn set_music(
        &mut self,
        summary: Option<islandcast_core::music::Summary>,
        images: crate::images::Images,
        open: impl Fn(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.on_music.get_or_insert_with(|| Box::new(open));
        if self.music != summary {
            self.music_images.get_or_insert(images);
            self.music = summary;
            cx.notify();
        }
    }

    /// Shows what local tools pushed while no notice, script card or countdown takes the pill. A click on
    /// an alert count runs `action`, which opens the Waiting page.
    pub fn set_push_badge(
        &mut self,
        badge: Option<islandcast_core::ipc::Badge>,
        action: fn(&mut App),
        cx: &mut Context<Self>,
    ) {
        self.push_action = Some(action);
        if self.push_badge != badge {
            self.push_badge = badge;
            cx.notify();
        }
    }

    /// Shows a countdown under the notices and script cards and over pushed badges and
    /// downloads. `action` runs when the countdown is clicked.
    pub fn set_timer(
        &mut self,
        face: Option<crate::timer::Face>,
        action: fn(&mut App),
        cx: &mut Context<Self>,
    ) {
        self.timer_action = Some(action);
        if self.timer != face {
            self.timer = face;
            cx.notify();
        }
    }

    /// Shows a ringing alarm over everything but a level being shown. `action` runs when it is
    /// clicked.
    pub fn set_alarm(
        &mut self,
        ringing: Option<islandcast_core::alarm::Ringing>,
        action: fn(&mut App),
        cx: &mut Context<Self>,
    ) {
        self.alarm_action = Some(action);
        if self.alarm != ringing {
            self.alarm = ringing;
            cx.notify();
        }
    }

    /// Gives active Dictation the pill ahead of countdowns and background work.
    pub fn set_dictation(
        &mut self,
        phase: Option<islandcast_core::dictation::Phase>,
        action: fn(&mut App),
        cx: &mut Context<Self>,
    ) {
        self.dictation_action = Some(action);
        if self.dictation != phase {
            self.dictation = phase;
            cx.notify();
        }
    }

    /// Whether the pill draws the countdown: an alarm, notice or script card above it covers it.
    /// A level is left out: it goes within seconds and does not redraw the pill when it does.
    pub fn countdown_on_top(&self) -> bool {
        self.timer.is_some()
            && self.alarm.is_none()
            && self.archive.is_none()
            && self.system_notice.is_none()
            && self.bluetooth.is_none()
            && self.script_card.is_none()
            && self.dictation.is_none()
    }

    /// Installs the Finder action for completed downloads.
    pub fn on_reveal_download(&mut self, action: fn(&std::path::Path)) {
        self.reveal_download = Some(action);
    }
}

const PILL_EDGE: f32 = 0.25;
/// The open surface's edge, the highlight a sheet of glass has.
const PANEL_EDGE: f32 = 0.12;

impl Render for Pill {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let level = self
            .level_indicator
            .clone()
            .filter(|indicator| indicator.read(cx).is_showing(cx));
        // Each activity takes the pill only when nothing drawn before it holds it.
        let mut free = level.is_none();
        let alarm = self
            .alarm
            .as_ref()
            .filter(|_| free)
            .map(crate::alarm::pill_badge);
        free &= alarm.is_none();
        let archive = self
            .archive
            .as_ref()
            .filter(|_| free)
            .zip(self.archive_images.as_mut())
            .map(|(notice, images)| crate::archives::activity(notice, images));
        free &= archive.is_none();
        let system = self
            .system_notice
            .filter(|_| free)
            .zip(self.system_images.as_mut())
            .map(|(notice, images)| crate::system_notices::activity(notice, images));
        free &= system.is_none();
        let bluetooth = self
            .bluetooth
            .as_ref()
            .filter(|_| free)
            .zip(self.bluetooth_images.as_mut())
            .map(|(notice, images)| crate::bluetooth::activity(notice, images));
        free &= bluetooth.is_none();
        let script = self
            .script_card
            .as_ref()
            .filter(|_| free)
            .zip(self.script_card_images.as_mut())
            .map(|(card, images)| crate::script_commands::island_card(card, images, cx));
        free &= script.is_none();
        let dictation = self
            .dictation
            .filter(|_| free)
            .map(|phase| crate::dictation::badge(phase, cx));
        free &= dictation.is_none();
        let timer = self
            .timer
            .as_ref()
            .filter(|_| free)
            .map(crate::timer::pill_badge);
        free &= timer.is_none();
        let push = self
            .push_badge
            .as_ref()
            .filter(|_| free)
            .map(crate::ipc::island_badge);
        free &= push.is_none();
        let download = self
            .download_activity
            .as_ref()
            .filter(|_| free)
            .map(crate::downloads_extras::island_activity);
        free &= download.is_none();
        let music = self
            .music
            .as_ref()
            .filter(|_| free)
            .zip(self.music_images.as_mut())
            .map(|(summary, images)| crate::music::island_line(summary, images));
        free &= music.is_none();
        let monitor = self
            .monitor
            .filter(|_| free)
            .zip(self.monitor_images.as_mut())
            .map(|(hot, images)| crate::system_monitor::badge(hot, images, cx));
        div()
            .size_full()
            .rounded_full()
            .bg(theme::black(self.tint()))
            .border(px(0.5))
            .border_color(theme::white(PILL_EDGE))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|pill, _, _, cx| {
                    let level = pill
                        .level_indicator
                        .as_ref()
                        .is_some_and(|level| level.read(cx).is_showing(cx));
                    // The click goes to what the pill shows, in the order it shows them. The pill
                    // is mid-update here and an action may redraw it, so actions run after.
                    if level {
                    } else if pill.alarm.is_some() {
                        if let Some(action) = pill.alarm_action {
                            return cx.defer(action);
                        }
                    } else if pill.archive.is_some() {
                        if let Some(action) = pill.archive_action {
                            return cx.defer(action);
                        }
                    } else if pill.system_notice.is_some() {
                        if let Some(dismiss) = pill.dismiss_system_notice.clone() {
                            return cx.defer(move |cx| dismiss(cx));
                        }
                    } else if pill.bluetooth.is_some() {
                        if let Some(dismiss) = pill.bluetooth_dismiss {
                            return cx.defer(dismiss);
                        }
                    } else if pill.script_card.is_some() {
                        if let Some(action) = pill.script_card_action {
                            return cx.defer(action);
                        }
                    } else if pill.dictation.is_some() {
                        if let Some(action) = pill.dictation_action {
                            return cx.defer(action);
                        }
                    } else if pill.timer.is_some() {
                        if let Some(action) = pill.timer_action {
                            return cx.defer(action);
                        }
                    } else if let Some(badge) = &pill.push_badge {
                        if matches!(badge, islandcast_core::ipc::Badge::Alerts(_))
                            && let Some(action) = pill.push_action
                        {
                            return cx.defer(action);
                        }
                    } else if let Some(item) = &pill.download_activity {
                        if let Some(path) = item.reveal.as_deref()
                            && let Some(reveal) = &pill.reveal_download
                        {
                            return reveal(path);
                        }
                    } else if pill.music.is_some()
                        && let Some(open) = &pill.on_music
                    {
                        return open(cx);
                    }
                    (pill.on_click)(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|pill, _, _, cx| (pill.on_secondary_click)(cx)),
            )
            // A level being shown takes the pill for as long as it shows.
            .children(level)
            .children(alarm)
            .children(archive)
            .children(system)
            .children(bluetooth)
            .children(script)
            .children(dictation)
            .children(timer)
            .children(push)
            .children(download)
            .children(music)
            .children(monitor)
    }
}

/// Where the growing surface is right now, in the window's points from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

/// Stock compact bar height in points.
pub const COMPACT_HEIGHT: f32 = theme::size::HEADER_HEIGHT + 2.0 * theme::size::HEADER_PADDING;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Closed,
    Opening(Instant),
    Open,
    Closing(Instant),
}

type OutlineHandler = dyn Fn(Outline, &mut App);

/// A surface that grows out of the pill into a panel and shrinks back into it. The window is
/// the panel's size the whole time; only the outline moves, and the content is clipped to it.
pub struct Morph {
    content: AnyView,
    pill: (f32, f32),
    pill_tint: f32,
    panel: (f32, f32),
    phase: Phase,
    reported: Option<Outline>,
    on_outline: Rc<OutlineHandler>,
    on_closed: Rc<dyn Fn(&mut App)>,
    animations_enabled: bool,
}

impl Morph {
    /// `on_outline` is told where the blur belongs before each frame that moves it;
    /// `on_closed` is told once the surface is back at the pill's size.
    pub fn new(
        content: AnyView,
        pill: (f32, f32),
        panel: (f32, f32),
        on_outline: impl Fn(Outline, &mut App) + 'static,
        on_closed: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            content,
            pill,
            pill_tint: Appearance::default().opacity.tint_alpha(),
            panel,
            phase: Phase::Closed,
            reported: None,
            on_outline: Rc::new(on_outline),
            on_closed: Rc::new(on_closed),
            animations_enabled: true,
        }
    }

    /// True from the start of the grow until the shrink has finished.
    pub fn is_shown(&self) -> bool {
        self.phase != Phase::Closed
    }

    /// True while the surface is open or on its way there.
    pub fn is_opening_or_open(&self) -> bool {
        matches!(self.phase, Phase::Opening(_) | Phase::Open)
    }

    /// Applies the app-wide motion preference alongside macOS Reduce Motion.
    pub fn set_animations_enabled(&mut self, enabled: bool) {
        self.animations_enabled = enabled;
    }

    /// Grows out of, and shrinks back into, a pill of `appearance`.
    pub fn set_pill(&mut self, appearance: Appearance) {
        let size = appearance.size;
        self.pill = (size.width() as f32, size.height() as f32);
        self.pill_tint = appearance.opacity.tint_alpha();
        self.reported = None;
    }

    /// Height of the surface at the end of the morph.
    pub fn panel_height(&self) -> f32 {
        self.panel.1
    }

    /// Sets the height of the surface at the end of the morph.
    pub fn set_panel_height(&mut self, height: f32, cx: &mut Context<Self>) {
        if self.panel.1 != height {
            self.panel.1 = height;
            self.reported = None;
            cx.notify();
        }
    }

    /// Starts growing out of the pill.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.phase = match self.phase {
            Phase::Open | Phase::Opening(_) => return,
            _ if !self.animations_enabled || cx.reduce_motion() => Phase::Open,
            // A shrink that is under way turns around from where it is.
            Phase::Closing(started) => {
                let left = 1.0 - fraction(now, started, theme::duration::EXIT);
                let elapsed =
                    theme::duration::ENTER.mul_f32(ease_out_inverse(1.0 - ease_in(1.0 - left)));
                Phase::Opening(now.checked_sub(elapsed).unwrap_or(now))
            }
            Phase::Closed => Phase::Opening(now),
        };
        cx.notify();
    }

    /// Starts shrinking back into the pill.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.phase = match self.phase {
            Phase::Closed | Phase::Closing(_) => return,
            _ if !self.animations_enabled || cx.reduce_motion() => {
                self.finish(cx);
                return;
            }
            Phase::Opening(started) => {
                let done = ease_out(fraction(now, started, theme::duration::ENTER));
                let elapsed = theme::duration::EXIT.mul_f32(ease_in_inverse(1.0 - done));
                Phase::Closing(now.checked_sub(elapsed).unwrap_or(now))
            }
            Phase::Open => Phase::Closing(now),
        };
        cx.notify();
    }

    /// Puts the surface away at once and tells nobody: the caller is swapping it for another.
    pub fn close_now(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Closed;
        self.reported = None;
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Closed;
        self.reported = None;
        let on_closed = self.on_closed.clone();
        cx.defer(move |cx| on_closed(cx));
        cx.notify();
    }

    /// How open the surface is, 0 at the pill and 1 at the panel, and whether it is moving.
    fn progress(&mut self, cx: &mut Context<Self>) -> (f32, bool) {
        let now = cx.background_executor().now();
        match self.phase {
            Phase::Closed => (0.0, false),
            Phase::Open => (1.0, false),
            Phase::Opening(started) => {
                let elapsed = fraction(now, started, theme::duration::ENTER);
                if elapsed >= 1.0 {
                    self.phase = Phase::Open;
                    return (1.0, false);
                }
                (ease_out(elapsed), true)
            }
            Phase::Closing(started) => {
                let elapsed = fraction(now, started, theme::duration::EXIT);
                if elapsed >= 1.0 {
                    self.finish(cx);
                    return (0.0, false);
                }
                (1.0 - ease_in(elapsed), true)
            }
        }
    }

    fn outline(&self, progress: f32) -> Outline {
        let blend = |from: f32, to: f32| from + (to - from) * progress;
        let width = blend(self.pill.0, self.panel.0);
        Outline {
            x: (self.panel.0 - width) / 2.0,
            y: 0.0,
            width,
            height: blend(self.pill.1, self.panel.1),
            radius: blend(
                self.pill.1 / 2.0,
                if self.panel.1 == COMPACT_HEIGHT {
                    self.panel.1 / 2.0
                } else {
                    theme::radius::PANEL
                },
            ),
        }
    }
}

fn fraction(now: Instant, started: Instant, duration: std::time::Duration) -> f32 {
    (now.saturating_duration_since(started).as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_out_inverse(value: f32) -> f32 {
    1.0 - (1.0 - value.clamp(0.0, 1.0)).cbrt()
}

fn ease_in(t: f32) -> f32 {
    t.powi(3)
}

fn ease_in_inverse(value: f32) -> f32 {
    value.clamp(0.0, 1.0).cbrt()
}

impl Render for Morph {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (progress, moving) = self.progress(cx);
        if moving {
            window.request_animation_frame();
        }
        let outline = self.outline(progress);
        if self.is_shown() && self.reported != Some(outline) {
            self.reported = Some(outline);
            let on_outline = self.on_outline.clone();
            cx.defer(move |cx| on_outline(outline, cx));
        }
        let blend = |from: f32, to: f32| from + (to - from) * progress;
        let paint = |part: Outline| {
            div()
                .absolute()
                .left(px(part.x - outline.x))
                .top(px(part.y - outline.y))
                .w(px(part.width))
                .h(px(part.height))
                .rounded(px(part.radius))
                .bg(theme::black(blend(self.pill_tint, theme::panel_scrim().a)))
                .border(px(blend(0.5, 1.0)))
                .border_color(theme::white(blend(PILL_EDGE, PANEL_EDGE)))
        };
        div().size_full().child(
            div()
                .absolute()
                .left(px(outline.x))
                .top(px(outline.y))
                .w(px(outline.width))
                .h(px(outline.height))
                .rounded(px(outline.radius))
                .overflow_hidden()
                .child(paint(outline))
                .child(
                    // Laid out at full size from the first frame, so nothing reflows as it grows.
                    div()
                        .absolute()
                        .left(px(-outline.x))
                        .top(px(-outline.y))
                        .w(px(self.panel.0))
                        .h(px(self.panel.1))
                        .opacity(progress * progress)
                        .child(self.content.clone()),
                ),
        )
    }
}
