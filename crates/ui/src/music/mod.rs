//! The Now Playing page and the closed island's playing line.

use std::time::Duration;

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::{AnyElement, Context, EventEmitter, Window, div, prelude::*, px, relative};
use islandcast_core::music::{Control, NowPlaying, PlaybackState, Summary, clock_text};

use crate::{
    form::text,
    images::{Images, Weight},
    theme::{self, font, spacing},
};

const GLYPH_CELL: f32 = 24.0;
const CONTROL_GLYPH: f32 = 18.0;
const PLAY_GLYPH: f32 = 26.0;
const CONTROL_SIZE: f32 = 44.0;
const TRACK_HEIGHT: f32 = 4.0;
const TITLE: f32 = 17.0;

/// The page's view of one track. It asks for time only to draw the progress bar.
pub struct Page {
    now_playing: Option<NowPlaying>,
    clock: fn() -> Duration,
    images: Images,
}

impl EventEmitter<Control> for Page {}

impl Page {
    /// `clock` reads the same monotonic time the track's samples were taken with.
    pub fn new(clock: fn() -> Duration, images: Images) -> Self {
        Self {
            now_playing: None,
            clock,
            images,
        }
    }

    pub fn set_now_playing(&mut self, now_playing: Option<NowPlaying>, cx: &mut Context<Self>) {
        if self.now_playing != now_playing {
            self.now_playing = now_playing;
            cx.notify();
        }
    }

    pub fn is_playing(&self) -> bool {
        self.now_playing
            .as_ref()
            .is_some_and(|now| now.state() == PlaybackState::Playing)
    }

    fn control(&mut self, control: Control, playing: bool, cx: &mut Context<Self>) -> Button {
        let (id, label, symbol, size) = match control {
            Control::Previous => (
                "music-previous",
                "Previous Track",
                "backward.fill",
                CONTROL_GLYPH,
            ),
            Control::Next => ("music-next", "Next Track", "forward.fill", CONTROL_GLYPH),
            Control::PlayPause if playing => {
                ("music-play-pause", "Pause", "pause.fill", PLAY_GLYPH)
            }
            Control::PlayPause => ("music-play-pause", "Play", "play.fill", PLAY_GLYPH),
        };
        let owner = cx.weak_entity();
        Button::new(id)
            .ghost()
            .large()
            .w(px(CONTROL_SIZE))
            .h(px(CONTROL_SIZE))
            .accessibility_label(label)
            .tooltip(label)
            .child(self.images.symbol(
                symbol,
                size,
                Weight::Semibold,
                theme::text_primary(),
                CONTROL_SIZE,
            ))
            .on_click(move |_, _, cx| {
                owner.update(cx, |_, cx| cx.emit(control)).ok();
            })
    }

    fn empty(&mut self) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(spacing::MD))
            .child(self.images.symbol(
                "music.note",
                font::EMPTY_ICON,
                Weight::Regular,
                theme::text_secondary(),
                2.0 * font::EMPTY_ICON,
            ))
            .child(text(
                "Nothing Playing",
                font::ROW_TITLE,
                theme::text_primary(),
            ))
            .child(text(
                "Play something in Music or Spotify.",
                font::ROW_TRAILING,
                theme::text_secondary(),
            ))
            .into_any_element()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(now) = self
            .now_playing
            .clone()
            .filter(|now| now.state() != PlaybackState::Stopped)
        else {
            return div().id("music-page").size_full().child(self.empty());
        };
        let time = (self.clock)();
        let elapsed = now.elapsed(time);
        let progress = now.progress(time).unwrap_or(0.0);
        let track = now.track();
        let subtitle = [track.artist.as_str(), track.album.as_str()]
            .into_iter()
            .filter(|part| !part.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" — ");
        let title = if track.title.trim().is_empty() {
            now.source().name().to_owned()
        } else {
            track.title.clone()
        };
        let total = track.duration.map_or_else(String::new, clock_text);
        let playing = now.state() == PlaybackState::Playing;
        let bar = div()
            .relative()
            .w_full()
            .h(px(TRACK_HEIGHT))
            .rounded_full()
            .bg(theme::border())
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(relative(progress.clamp(0.0, 1.0)))
                    .rounded_full()
                    .bg(theme::text_primary()),
            );
        let controls = div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(spacing::XL))
            .child(self.control(Control::Previous, playing, cx))
            .child(self.control(Control::PlayPause, playing, cx))
            .child(self.control(Control::Next, playing, cx));
        div()
            .id("music-page")
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(spacing::XL))
            .px(px(3.0 * spacing::XL))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::SM))
                    .child(self.images.symbol(
                        "music.note",
                        font::MENU_SYMBOL,
                        Weight::Medium,
                        theme::text_secondary(),
                        GLYPH_CELL,
                    ))
                    .child(text(
                        now.source().name(),
                        font::SECTION_HEADER,
                        theme::text_secondary(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::XS))
                    .overflow_hidden()
                    .child(text(title, TITLE, theme::text_primary()).text_ellipsis())
                    .child(
                        text(subtitle, font::ROW_TITLE, theme::text_secondary()).text_ellipsis(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::XS))
                    .child(bar)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(text(
                                clock_text(elapsed),
                                font::ROW_TRAILING,
                                theme::text_secondary(),
                            ))
                            .child(text(total, font::ROW_TRAILING, theme::text_secondary())),
                    ),
            )
            .child(controls)
    }
}

/// Points the closed island's playing line needs: a glyph and the title, within the widths the
/// island's other lines use.
pub fn line_width(summary: &Summary) -> f64 {
    (36.0 + 7.0 * summary.title.chars().count() as f64).clamp(96.0, 320.0)
}

/// The closed island's playing line: a note glyph and the track's title.
pub(crate) fn island_line(summary: &Summary, images: &mut Images) -> AnyElement {
    div()
        .id("music-island-line")
        .flex()
        .items_center()
        .justify_center()
        .gap(px(spacing::XS))
        .px(px(spacing::LG))
        .size_full()
        .overflow_hidden()
        .child(images.symbol(
            "music.note",
            font::MENU_SYMBOL,
            Weight::Medium,
            theme::text_primary(),
            GLYPH_CELL,
        ))
        .child(
            text(
                summary.title.clone(),
                font::ROW_TRAILING,
                theme::text_primary(),
            )
            .min_w_0()
            .text_ellipsis(),
        )
        .into_any_element()
}
