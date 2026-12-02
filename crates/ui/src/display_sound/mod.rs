// Ported from Tinycast, IslandLevelArt.swift and VolumeSlider.swift,
// fa0347111, AGPL-3.0-or-later.

use gpui_kit::base::slider::{SliderEvent, SliderState};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::slider::Slider;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::{
    App, Context, Entity, EventEmitter, MouseButton, SharedString, Subscription, Window, div,
    prelude::*, px, relative,
};
use islandcast_core::display_sound::{
    Direction, Fraction, Level, LevelIcon, MusicLaunch, launcher_volume_step,
};

use crate::{
    form::text,
    images::{Images, Weight},
    theme::{self, font, size, spacing},
};

pub mod shortcuts;

const GLYPH_CELL: f32 = 24.0;
const TRACK: f32 = 96.0;
const TRACK_HEIGHT: f32 = 6.0;
pub(crate) const READOUT: f32 = 38.0;
pub const WIDTH: f32 = 2.0 * spacing::LG + GLYPH_CELL + TRACK + 2.0 * spacing::SM + READOUT;
pub const NOTICE_WIDTH: f32 = 256.0;

/// The meaning of a message on the island's feedback surface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageTone {
    Info,
    Success,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feedback {
    level: Option<Level>,
    music_notice: Option<MusicNotice>,
    message: Option<(SharedString, MessageTone)>,
    report_visible: bool,
}

/// A failure to stop or resume a player, shown briefly in the island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicNotice {
    BlockFailed,
    AutomationRefused,
    ResumeFailed,
}

impl MusicNotice {
    fn message(self) -> &'static str {
        match self {
            Self::BlockFailed => MusicLaunch::FAILURE_MESSAGE,
            Self::AutomationRefused => "Allow Automation access for Spotify.",
            Self::ResumeFailed => "Couldn't resume Spotify.",
        }
    }
}

/// The user activated the Automation access notice.
#[derive(Debug)]
pub struct OpenAutomationSettings;

impl EventEmitter<OpenAutomationSettings> for Feedback {}

impl Feedback {
    pub fn level(&mut self, level: Option<Level>, cx: &mut Context<Self>) {
        self.level = level;
        if level.is_some() {
            self.message = None;
        }
        cx.notify();
    }

    /// Replaces the notice under the current level readout.
    pub fn music_notice(&mut self, notice: Option<MusicNotice>, cx: &mut Context<Self>) {
        self.music_notice = notice;
        cx.notify();
    }

    /// Reports whether the visible notice can open System Settings.
    pub fn opens_automation_settings(&self) -> bool {
        self.message.is_none()
            && self.level.is_none()
            && self.music_notice == Some(MusicNotice::AutomationRefused)
    }

    /// Presents the action's success or informational message on the island's feedback surface.
    pub fn message(
        &mut self,
        message: Option<(SharedString, MessageTone)>,
        cx: &mut Context<Self>,
    ) {
        self.message = message;
        cx.notify();
    }

    /// Keeps the resting pill free while a separate report presents this feedback.
    pub fn set_report_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.report_visible != visible {
            self.report_visible = visible;
            cx.notify();
        }
    }

    pub fn width(&self) -> Option<f32> {
        if self.message.is_some() {
            Some(NOTICE_WIDTH)
        } else if self.level.is_some() {
            Some(WIDTH)
        } else {
            self.music_notice.map(|_| NOTICE_WIDTH)
        }
    }
}

pub struct Indicator {
    feedback: Entity<Feedback>,
    images: Images,
}

impl Indicator {
    pub fn new(feedback: Entity<Feedback>, images: Images) -> Self {
        Self { feedback, images }
    }

    /// Whether there is a level or a notice to draw, which is when the pill is the indicator's.
    pub fn is_showing(&self, cx: &App) -> bool {
        let feedback = self.feedback.read(cx);
        !feedback.report_visible && feedback.width().is_some()
    }
}

impl Render for Indicator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let feedback = self.feedback.read(cx);
        let mut row = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(spacing::SM))
            .px(px(spacing::LG));
        if let Some((title, tone)) = &feedback.message {
            let (symbol, tint) = match tone {
                MessageTone::Info => ("info", theme::text_secondary()),
                MessageTone::Success => ("checkmark", cx.theme().success),
            };
            return row
                .id("system-action-message")
                .role(gpui_kit::accesskit::Role::Status)
                .child(self.images.symbol(
                    symbol,
                    font::MENU_SYMBOL,
                    Weight::Medium,
                    tint,
                    GLYPH_CELL,
                ))
                .child(text(
                    title.clone(),
                    font::ROW_TRAILING,
                    theme::text_primary(),
                ))
                .into_any_element();
        }
        if let Some(level) = feedback.level {
            let below = match level {
                Level::Brightness { level } => {
                    let minimum = level.minimum() as f32;
                    -minimum / (1.0 - minimum)
                }
                Level::Volume { .. } => 0.0,
            };
            let fill = level.fraction().get();
            let percent = format!("{}%", level.percent());
            let track = div()
                .relative()
                .w(px(TRACK))
                .h(px(TRACK_HEIGHT))
                .flex_none()
                .when(below > 0.0, |track| {
                    track.child(
                        div()
                            .absolute()
                            .left_0()
                            .size_full()
                            .w(relative(below))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::text_secondary()),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .left(relative(below))
                        .right_0()
                        .h_full()
                        .rounded_full()
                        .bg(theme::border()),
                )
                .when(fill > 0.0, |track| {
                    track.child(
                        div()
                            .absolute()
                            .left_0()
                            .w(relative(fill))
                            .h_full()
                            .rounded_full()
                            .bg(theme::text_primary()),
                    )
                });
            return row
                .id("display-sound-level")
                .role(gpui_kit::accesskit::Role::ProgressIndicator)
                .aria_label(level.label())
                .aria_value(percent.clone())
                .aria_numeric_value(f64::from(level.percent()))
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(100.0)
                .child(self.glyph(level_symbol(level)))
                .child(track)
                .child(readout(percent))
                .into_any_element();
        } else if let Some(notice) = feedback.music_notice {
            let glyph = self.glyph("exclamationmark.triangle");
            if feedback.opens_automation_settings() {
                let owner = self.feedback.clone();
                row = row
                    .p_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("spotify-automation-settings")
                            .ghost()
                            .small()
                            .size_full()
                            .accessibility_label(notice.message())
                            .child(glyph)
                            .child(text(
                                notice.message(),
                                font::ROW_TRAILING,
                                theme::text_primary(),
                            ))
                            .on_click(move |_, _, cx| {
                                owner.update(cx, |_, cx| cx.emit(OpenAutomationSettings));
                            }),
                    );
            } else {
                row = row.child(glyph).child(text(
                    notice.message(),
                    font::ROW_TRAILING,
                    theme::text_primary(),
                ));
            }
        }
        row.into_any_element()
    }
}

impl Indicator {
    fn glyph(&mut self, symbol: &str) -> gpui_kit::AnyElement {
        self.images.symbol(
            symbol,
            font::MENU_SYMBOL,
            Weight::Medium,
            theme::text_primary(),
            GLYPH_CELL,
        )
    }
}

fn level_symbol(level: Level) -> &'static str {
    match level.icon() {
        LevelIcon::Sun => "sun.max.fill",
        LevelIcon::DimmedSun => "sun.min.fill",
        LevelIcon::MutedSpeaker => "speaker.slash.fill",
        LevelIcon::Speaker if level.fraction() == Fraction::ZERO => "speaker.slash.fill",
        LevelIcon::Speaker if level.fraction() < Fraction::HALF => "speaker.wave.1.fill",
        LevelIcon::Speaker => "speaker.wave.2.fill",
    }
}

pub(crate) fn readout(percent: String) -> gpui_kit::Div {
    text(percent, font::ROW_TRAILING, theme::text_secondary())
        .font_family("SF Mono")
        .w(px(READOUT))
        .flex_none()
        .text_right()
}

pub struct VolumePicker {
    slider: Entity<SliderState>,
    images: Images,
    _changes: Subscription,
}

impl VolumePicker {
    pub fn new(initial: Fraction, images: Images, cx: &mut Context<Self>) -> Self {
        let slider = cx.new(|_| {
            SliderState::new()
                .max(1.0)
                .step(0.001)
                .default_value(initial.get())
        });
        let changes = cx.subscribe(&slider, |_, _, _: &SliderEvent, cx| cx.notify());
        Self {
            slider,
            images,
            _changes: changes,
        }
    }

    pub(crate) fn step(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let volume = self.volume(cx);
        let next = match key {
            "up" | "right" => launcher_volume_step(volume, Direction::Up),
            "down" | "left" => launcher_volume_step(volume, Direction::Down),
            "home" => Fraction::ZERO,
            "end" => Fraction::FULL,
            _ => return false,
        };
        self.slider
            .update(cx, |slider, cx| slider.set_value(next.get(), window, cx));
        cx.notify();
        true
    }

    pub fn volume(&self, cx: &App) -> Fraction {
        Fraction::new(self.slider.read(cx).value().start()).unwrap_or(Fraction::ZERO)
    }
}

impl Render for VolumePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let volume = self.volume(cx);
        let symbol = level_symbol(Level::Volume {
            volume: Some(volume),
            muted: false,
        });
        div()
            .flex()
            .items_center()
            .gap(px(spacing::LG))
            .child(self.images.symbol(
                symbol,
                font::MENU_SYMBOL,
                Weight::Regular,
                theme::text_secondary(),
                size::MENU_ICON,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Slider::new(&self.slider).accessibility_label("Output volume")),
            )
            .child(readout(format!("{}%", volume.percent())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from Tinycast, Tests/VolumeTests.swift, fa0347111, AGPL-3.0-or-later.
    #[test]
    fn volume_symbols_distinguish_mute_silence_low_and_high() {
        let symbol = |volume, muted| {
            level_symbol(Level::Volume {
                volume: Fraction::new(volume),
                muted,
            })
        };
        assert_eq!(symbol(0.8, true), "speaker.slash.fill");
        assert_eq!(symbol(0.0, false), "speaker.slash.fill");
        assert_eq!(symbol(0.05, false), "speaker.wave.1.fill");
        assert_eq!(symbol(0.5, false), "speaker.wave.2.fill");
        assert_eq!(symbol(1.0, false), "speaker.wave.2.fill");
    }
}
