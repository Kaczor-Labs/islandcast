use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, App, Entity, SharedString, TestAppContext, Window, WindowOptions, prelude::*,
};
use islandcast_core::launcher::index::{Entry, Index, Kind, system_action_entries};
use islandcast_core::launcher::palette::{Effect, Palette};

use super::Items;
use crate::images::Images;
use crate::launcher::Launcher;

struct Scene {
    window: AnyWindowHandle,
    launcher: Entity<Launcher>,
    effects: Rc<RefCell<Vec<Effect>>>,
}

const MAIL: &str = "com.example.mail";

fn application(name: &str) -> Entry {
    let mut entry = Entry::new(format!("/Applications/{name}.app"), name, Kind::Application);
    entry.bundle_id = Some(format!("com.example.{}", name.to_lowercase()));
    entry.build_search_profile();
    entry
}

/// The page in a window of its own, beside the launcher's, as in the app.
fn open(cx: &mut TestAppContext, kind: Kind) -> Scene {
    cx.update(gpui_kit::init);
    let (_, launcher) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let applications = ["Calendar", "Mail", "Notes", "Safari"].map(application);
                    let index = Index::new(applications.to_vec(), system_action_entries());
                    Launcher::new(
                        Palette::new(index),
                        Images::none(),
                        "1.0",
                        || 1_800_000_000.0,
                        window,
                        cx,
                    )
                })
            })
        })
        .expect("the launcher's window opens");
    let (window, _) = cx
        .update(|cx| {
            let launcher = launcher.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| Items::new(launcher, kind, Images::none(), window, cx))
            })
        })
        .expect("the page's window opens");
    let effects = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = effects.clone();
        cx.subscribe(&launcher, move |_, effect: &Effect, _| {
            seen.borrow_mut().push(effect.clone());
        })
        .detach();
    });
    let scene = Scene {
        window,
        launcher,
        effects,
    };
    scene.act(cx, |_, _| {});
    scene
}

impl Scene {
    fn act(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.window, |_, window, cx| {
            act(window, cx);
            window.render_frame(cx);
        })
        .expect("the window is open");
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<SharedString>) {
        let id = id.into();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    fn shows(&self, cx: &mut TestAppContext, id: impl Into<SharedString>) -> bool {
        let id = id.into();
        cx.update_window(self.window, |_, window, _| window.try_find(id).is_some())
            .expect("the window is open")
    }

    fn palette<Value>(
        &self,
        cx: &mut TestAppContext,
        read: impl FnOnce(&Palette) -> Value,
    ) -> Value {
        cx.update(|cx| read(self.launcher.read(cx).palette()))
    }

    fn alias(&self, cx: &mut TestAppContext, key: &str) -> Option<String> {
        self.palette(cx, |palette| palette.aliases.alias(key).map(str::to_owned))
    }
}

#[gpui_kit::test]
fn a_checkbox_hides_an_item_from_the_launcher_and_keeps_it_listed(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("show-{MAIL}"));
    assert!(!scene.palette(cx, |palette| palette.visibility.is_item_visible(MAIL)));
    assert_eq!(scene.effects.borrow().as_slice(), [Effect::Save]);
    assert!(
        scene.shows(cx, format!("show-{MAIL}")),
        "a hidden item left the list"
    );

    scene.click(cx, format!("show-{MAIL}"));
    assert!(scene.palette(cx, |palette| palette.visibility.is_item_visible(MAIL)));
}

#[gpui_kit::test]
fn the_switch_turns_the_category_off_and_takes_its_list_away(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::SystemAction);
    assert!(scene.shows(cx, "alias-system-action:lock-screen"));

    scene.click(cx, "enable-system-actions");
    assert!(!scene.palette(cx, |palette| {
        palette.visibility.is_kind_enabled(Kind::SystemAction)
    }));
    assert_eq!(scene.effects.borrow().as_slice(), [Effect::Save]);
    assert!(!scene.shows(cx, "alias-system-action:lock-screen"));

    scene.click(cx, "enable-system-actions");
    assert!(scene.shows(cx, "alias-system-action:lock-screen"));
}

#[gpui_kit::test]
fn an_alias_is_stored_on_return_put_back_on_escape_and_removed_by_the_clear_button(
    cx: &mut TestAppContext,
) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("ml", cx));
    assert_eq!(scene.alias(cx, MAIL), None, "typing alone stored an alias");
    scene.act(cx, |window, cx| window.press("enter", cx));
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));
    assert_eq!(scene.effects.borrow().as_slice(), [Effect::Save]);

    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("x", cx));
    scene.act(cx, |window, cx| window.press("escape", cx));
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));

    scene.click(cx, format!("clear-alias-{MAIL}"));
    assert_eq!(scene.alias(cx, MAIL), None);
}

#[gpui_kit::test]
fn tab_stores_an_alias_and_goes_on_to_the_item_below(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("ml", cx));
    scene.act(cx, |window, cx| window.press("tab", cx));
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));

    scene.act(cx, |window, cx| window.input("nt", cx));
    scene.act(cx, |window, cx| window.press("enter", cx));
    assert_eq!(scene.alias(cx, "com.example.notes").as_deref(), Some("nt"));
}

#[gpui_kit::test]
fn a_click_outside_the_field_stores_the_alias(cx: &mut TestAppContext) {
    let scene = open(cx, Kind::Application);
    scene.click(cx, format!("alias-{MAIL}"));
    scene.act(cx, |window, cx| window.input("ml", cx));
    scene.click(cx, "show-com.example.safari");
    assert_eq!(scene.alias(cx, MAIL).as_deref(), Some("ml"));
}
