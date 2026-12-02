//! The island's capture-sharing and music player preferences.

use gpui_kit::{Context, EventEmitter, ScrollHandle, Window, prelude::*};

use crate::form::{self, Row};

/// Whether the app's windows should be shared with capture tools.
pub struct ShowInCaptures(pub bool);

/// Whether the closed island shows the playing track and the Now Playing page is offered.
pub struct MusicPlayerInIsland(pub bool);

/// Shows the island's preferences and reports the requested values.
pub struct Island {
    shows: bool,
    music_player: bool,
    scroll: ScrollHandle,
}

impl EventEmitter<ShowInCaptures> for Island {}
impl EventEmitter<MusicPlayerInIsland> for Island {}

impl Island {
    pub fn new(shows: bool) -> Self {
        Self {
            shows,
            music_player: false,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn with_music_player(mut self, enabled: bool) -> Self {
        self.music_player = enabled;
        self
    }

    pub fn set_music_player(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.music_player = enabled;
        cx.notify();
    }

    pub fn set_shows(&mut self, shows: bool, cx: &mut Context<Self>) {
        self.shows = shows;
        cx.notify();
    }
}

impl Render for Island {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let label = "Show in screenshots and videos";
        let sharing = Row::new(label)
            .subtitle("When off, Islandcast asks macOS to exclude its windows from captures.")
            .trailing(form::switch(
                "show-in-captures",
                label,
                self.shows,
                move |shows, _, cx| {
                    this.update(cx, |_, cx| cx.emit(ShowInCaptures(shows))).ok();
                },
            ));
        let this = cx.weak_entity();
        let label = "Music Player in Island";
        let music = Row::new(label)
            .subtitle("Shows the track Music or Spotify is playing, with playback controls.")
            .trailing(form::switch(
                "music-player-in-island",
                label,
                self.music_player,
                move |enabled, _, cx| {
                    this.update(cx, |_, cx| cx.emit(MusicPlayerInIsland(enabled)))
                        .ok();
                },
            ));
        form::page(
            "settings-island",
            &self.scroll,
            vec![form::section(
                Some("Island"),
                vec![sharing.build(), music.build()],
            )],
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, WindowOptions};

    use super::*;

    #[gpui_kit::test]
    fn the_switch_reports_an_intent_and_reflects_the_saved_value(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Island::new(true))
                })
            })
            .expect("the window opens");
        let requested = Rc::new(Cell::new(None));
        cx.update(|cx| {
            let requested = requested.clone();
            cx.subscribe(&page, move |_, change: &ShowInCaptures, _| {
                requested.set(Some(change.0));
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.click("show-in-captures", cx);
        })
        .expect("the window is open");
        assert_eq!(requested.take(), Some(false));

        cx.update(|cx| page.update(cx, |page, cx| page.set_shows(false, cx)));
        cx.update_window(window, |_, window, cx| {
            window.click("show-in-captures", cx);
        })
        .expect("the window is open");
        assert_eq!(requested.take(), Some(true));
    }

    #[gpui_kit::test]
    fn the_music_switch_starts_off_and_reports_an_intent(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Island::new(true))
                })
            })
            .expect("the window opens");
        let requested = Rc::new(Cell::new(None));
        cx.update(|cx| {
            let requested = requested.clone();
            cx.subscribe(&page, move |_, change: &MusicPlayerInIsland, _| {
                requested.set(Some(change.0));
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.click("music-player-in-island", cx);
        })
        .expect("the window is open");
        assert_eq!(requested.take(), Some(true));
    }
}
