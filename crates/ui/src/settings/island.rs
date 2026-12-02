//! The island's capture-sharing preference and the notices it shows.

use gpui_kit::{Context, EventEmitter, ScrollHandle, Window, prelude::*};

use crate::form::{self, Row};

/// Whether the app's windows should be shared with capture tools.
pub struct ShowInCaptures(pub bool);

/// Shows the application's capture preference and reports the requested value.
pub struct Island {
    shows: bool,
    scroll: ScrollHandle,
    notices: Option<gpui_kit::AnyView>,
}

impl EventEmitter<ShowInCaptures> for Island {}

impl Island {
    pub fn new(shows: bool) -> Self {
        Self {
            shows,
            scroll: ScrollHandle::new(),
            notices: None,
        }
    }

    /// Shows the low disk and low battery settings under the Island section.
    pub fn attach_notices(&mut self, view: gpui_kit::AnyView) {
        self.notices = Some(view);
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
        let mut sections = vec![form::section(Some("Island"), vec![sharing.build()])];
        sections.extend(self.notices.clone().map(IntoElement::into_any_element));
        form::page("settings-island", &self.scroll, sections)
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
}
