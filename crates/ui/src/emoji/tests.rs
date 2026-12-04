use std::{cell::RefCell, rc::Rc};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, Entity, FocusHandle, TestAppContext, WindowOptions, div, prelude::*,
};
use islandcast_core::emoji::{Action, Catalog, Library, Paste, Preferences, Tone};
use islandcast_core::launcher::command::{self, Command};
use islandcast_core::launcher::index::Index;
use islandcast_core::launcher::palette::{Effect, Palette};

use super::{Origin, Request};
use crate::{images::Images, launcher::Launcher};

struct Scene {
    window: AnyWindowHandle,
    view: Entity<Launcher>,
    requests: Rc<RefCell<Vec<Request>>>,
    effects: Rc<RefCell<Vec<Effect>>>,
}

impl Scene {
    fn new(cx: &mut TestAppContext) -> Self {
        cx.update(gpui_kit::init);
        let (window, view) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        let palette = Palette::new(Index::new(Vec::new(), command::entries()));
                        Launcher::new(palette, Images::none(), "1.0", || 0.0, window, cx)
                    })
                })
            })
            .expect("open a test launcher");
        let requests = Rc::new(RefCell::new(Vec::new()));
        let effects = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let requests = requests.clone();
            cx.subscribe(&view, move |_, request: &Request, _| {
                requests.borrow_mut().push(*request)
            })
            .detach();
            let effects = effects.clone();
            cx.subscribe(&view, move |_, effect: &Effect, _| {
                effects.borrow_mut().push(effect.clone())
            })
            .detach();
        });
        Self {
            window,
            view,
            requests,
            effects,
        }
    }

    fn update(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        cx.update_window(self.window, |_, window, cx| {
            act(window, cx);
            window.render_frame(cx);
        })
        .expect("update the test launcher");
    }

    fn open_picker(&self, cx: &mut TestAppContext) {
        self.update(cx, |window, cx| {
            self.view.update(cx, |view, cx| {
                view.init_emoji(
                    Preferences {
                        tone: Tone::Dark,
                        ..Preferences::default()
                    },
                    Library::default(),
                    cx,
                );
                view.set_emoji_catalog(Catalog::load(&[]), cx);
                view.open_emoji(Origin::Launcher, Some("Notes"), None, window, cx);
            })
        });
    }

    fn input(&self, cx: &mut TestAppContext, query: &str) {
        self.update(cx, |window, cx| window.input(query, cx));
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.update(cx, |window, cx| window.press(key, cx));
    }
}

#[gpui_kit::test]
fn the_emoji_picker_renders_a_session_only_storage_warning(cx: &mut TestAppContext) {
    const WARNING: &str = "Emoji changes are kept until you quit Islandcast.";
    let scene = Scene::new(cx);
    scene.open_picker(cx);
    scene.update(cx, |window, _| {
        assert!(window.try_find("emoji-storage-warning").is_none());
    });

    scene.update(cx, |_, cx| {
        scene.view.update(cx, |view, cx| {
            view.set_emoji_storage_warning(Some(WARNING), cx);
        });
    });
    scene.update(cx, |window, _| {
        let banner = window.find("emoji-storage-warning");
        assert!(banner.visible());
        assert_eq!(banner.label(), Some(WARNING));
    });

    scene.update(cx, |_, cx| {
        scene.view.update(cx, |view, cx| {
            view.set_emoji_storage_warning(None, cx);
        });
    });
    scene.update(cx, |window, _| {
        assert!(window.try_find("emoji-storage-warning").is_none());
    });
}

#[gpui_kit::test]
fn command_enters_a_picker_that_restores_the_original_launcher_query(cx: &mut TestAppContext) {
    let scene = Scene::new(cx);
    scene.update(cx, |window, cx| {
        scene.view.update(cx, |view, cx| view.present(window, cx))
    });
    scene.input(cx, "search emoji");
    scene.press(cx, "enter");
    assert_eq!(
        scene.effects.borrow().last(),
        Some(&Effect::RunCommand(Command::SearchEmoji.id().to_owned()))
    );
    scene.open_picker(cx);
    scene.input(cx, "waving hand");
    scene.press(cx, "escape");
    assert!(
        cx.update(|cx| scene.view.read(cx).emoji_is_open()),
        "first Escape clears picker search"
    );
    scene.press(cx, "escape");
    assert!(
        !cx.update(|cx| scene.view.read(cx).emoji_is_open()),
        "second Escape returns to the launcher"
    );
    assert_eq!(
        cx.update(|cx| scene.view.read(cx).palette().query().to_owned()),
        "search emoji"
    );
}

#[gpui_kit::test]
fn search_for_a_glyph_and_request_every_delivery_mode(cx: &mut TestAppContext) {
    let scene = Scene::new(cx);
    scene.open_picker(cx);
    scene.input(cx, "hand waving");
    for (key, action) in [
        ("alt-enter", Action::Paste(Paste::KeepOpen)),
        ("cmd-enter", Action::Copy),
        ("enter", Action::Paste(Paste::Close)),
    ] {
        scene.press(cx, key);
        let request = scene.requests.borrow().last().copied();
        assert!(
            matches!(request, Some(Request::Deliver(entry, requested)) if entry.glyph() == "👋" && requested == action),
            "{key} requested {request:?}"
        );
    }
    scene.press(cx, "escape");
    scene.input(cx, "quuxxyz");
    scene.press(cx, "enter");
    assert_eq!(
        scene.requests.borrow().len(),
        3,
        "an empty search has no delivery action"
    );
}

#[gpui_kit::test]
fn category_menu_can_find_a_filter_and_keeps_it_during_search(cx: &mut TestAppContext) {
    let scene = Scene::new(cx);
    scene.open_picker(cx);
    scene.press(cx, "cmd-p");
    scene.input(cx, "currency");
    scene.press(cx, "enter");
    scene.input(cx, "rocket");
    scene.press(cx, "enter");
    assert!(
        scene.requests.borrow().is_empty(),
        "rocket is outside the currency category"
    );
    scene.press(cx, "escape");
    scene.input(cx, "euro");
    scene.press(cx, "enter");
    assert!(
        matches!(scene.requests.borrow().as_slice(), [Request::Deliver(entry, _)] if entry.glyph() == "€")
    );
}

#[gpui_kit::test]
fn settings_alias_tab_commits_and_escape_discards(cx: &mut TestAppContext) {
    use crate::settings::emoji::EmojiSettings;

    let scene = Scene::new(cx);
    let launcher = scene.view.clone();
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| EmojiSettings::new(launcher, Images::none(), window, cx))
            })
        })
        .expect("open the emoji settings page");
    assert_eq!(
        scene.effects.borrow().last(),
        None,
        "merely opening Settings never saves an alias"
    );
    let edit = |cx: &mut TestAppContext, text: &str, key: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("emoji-command-alias", cx);
            window.press("cmd-a", cx);
            window.input(text, cx);
            window.press(key, cx);
            window.render_frame(cx);
        })
        .expect("edit the alias in the test window");
    };
    let alias = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            scene
                .view
                .read(cx)
                .palette()
                .aliases
                .alias(Command::SearchEmoji.id())
                .map(str::to_owned)
        })
    };
    edit(cx, "emo", "tab");
    assert_eq!(
        alias(cx).as_deref(),
        Some("emo"),
        "Tab saves the typed alias"
    );
    edit(cx, "discard", "escape");
    assert_eq!(
        alias(cx).as_deref(),
        Some("emo"),
        "Escape keeps the saved alias"
    );
}

/// Stands in for a feature's own screen, such as Search Quicklinks, with a focused field.
struct Page(FocusHandle);

impl Render for Page {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        div().track_focus(&self.0)
    }
}

#[gpui_kit::test]
fn the_picker_opens_over_a_feature_page_and_back_returns_to_it(cx: &mut TestAppContext) {
    let scene = Scene::new(cx);
    let focus = cx.update(|cx| cx.focus_handle());
    let page = cx.new(|_| Page(focus.clone()));
    scene.update(cx, |window, cx| {
        focus.focus(window, cx);
        scene
            .view
            .update(cx, |view, cx| view.show_page(page.clone().into(), cx));
    });
    scene.open_picker(cx);
    scene.input(cx, "hand waving");
    scene.press(cx, "enter");
    assert!(
        matches!(scene.requests.borrow().last(), Some(Request::Deliver(entry, _)) if entry.glyph() == "👋"),
        "the picker, not the page underneath, owns the keyboard"
    );
    scene.press(cx, "escape");
    scene.press(cx, "escape");
    assert!(!cx.update(|cx| scene.view.read(cx).emoji_is_open()));
    assert!(cx.update(|cx| scene.view.read(cx).has_page()));
    cx.update_window(scene.window, |_, window, _| {
        assert!(
            focus.is_focused(window),
            "Back gives the page its field again"
        );
    })
    .expect("read the test window");
}
