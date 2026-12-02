use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, WindowOptions, point, prelude::*, px,
};
use islandcast_core::launcher::index::{Entry, Index, Kind};
use islandcast_core::launcher::palette::{Effect, Palette};
use islandcast_core::launcher::system_action::SystemAction;

use super::{Answer, Dialog, Launcher};
use crate::images::Images;

struct Scene {
    window: AnyWindowHandle,
    view: Entity<Launcher>,
    effects: Rc<RefCell<Vec<Effect>>>,
    answers: Rc<RefCell<Vec<Answer>>>,
}

fn application(name: &str) -> Entry {
    let mut entry = Entry::new(format!("/Applications/{name}.app"), name, Kind::Application);
    entry.bundle_id = Some(format!("com.example.{}", name.to_lowercase()));
    entry.build_search_profile();
    entry
}

fn open(cx: &mut TestAppContext) -> Scene {
    cx.update(gpui_kit::init);
    let effects = Rc::new(RefCell::new(Vec::new()));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let (window, view) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let applications = ["Calendar", "Mail", "Notes", "Safari"].map(application);
                    Launcher::new(
                        Palette::new(Index::new(applications.to_vec(), Vec::new())),
                        Images::none(),
                        "1.0",
                        || 1_800_000_000.0,
                        window,
                        cx,
                    )
                })
            })
        })
        .expect("the window opens");
    cx.update(|cx| {
        let seen = effects.clone();
        cx.subscribe(&view, move |_, effect: &Effect, _| {
            seen.borrow_mut().push(effect.clone());
        })
        .detach();
        let seen = answers.clone();
        cx.subscribe(&view, move |_, answer: &Answer, _| {
            seen.borrow_mut().push(*answer);
        })
        .detach();
    });
    let scene = Scene {
        window,
        view,
        effects,
        answers,
    };
    scene.update(cx, |view, window, cx| view.present(window, cx));
    // Down unfolds the compact bar into the list the tests work on.
    scene.press(cx, "down");
    scene
}

impl Scene {
    fn update(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut Launcher, &mut gpui_kit::Window, &mut gpui_kit::Context<Launcher>),
    ) {
        cx.update_window(self.window, |_, window, cx| {
            self.view.update(cx, |view, cx| change(view, window, cx));
            window.render_frame(cx);
        })
        .expect("the window is open");
    }

    fn input(&self, cx: &mut TestAppContext, text: &str) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.input(text, cx);
            window.render_frame(cx);
        })
        .expect("the window is open");
    }

    fn press(&self, cx: &mut TestAppContext, keystroke: &str) {
        cx.update_window(self.window, |_, window, cx| {
            window.press(keystroke, cx);
            window.render_frame(cx);
        })
        .expect("the window is open");
    }

    fn click_at(&self, cx: &mut TestAppContext, position: Point<Pixels>, button: MouseButton) {
        let mut cx = VisualTestContext::from_window(self.window, cx);
        cx.simulate_mouse_down(position, button, Modifiers::default());
        cx.simulate_mouse_up(position, button, Modifiers::default());
        cx.update(|window, cx| window.render_frame(cx));
    }

    fn menu_is_open(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| self.view.read(cx).palette().is_menu_open())
    }

    fn query(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| self.view.read(cx).palette().query().to_owned())
    }
}

#[gpui_kit::test]
fn typing_a_name_and_return_opens_the_application(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.input(cx, "saf");
    assert_eq!(scene.query(cx), "saf");

    scene.press(cx, "enter");
    assert_eq!(
        scene.effects.borrow().as_slice(),
        [
            Effect::Hide,
            Effect::Launch("/Applications/Safari.app".to_owned()),
            Effect::Save,
        ]
    );
}

#[gpui_kit::test]
fn tab_edits_the_selected_quicklinks_argument_in_root_search(cx: &mut TestAppContext) {
    use islandcast_core::text_items::launcher::ItemAction;
    use islandcast_core::text_items::placeholders::Argument;

    let scene = open(cx);
    let id = "quicklink:example";
    scene.update(cx, |view, _, _| {
        let mut link = Entry::new(id, "Example Search", Kind::Quicklink);
        link.arguments.push(Argument {
            name: "Query".to_owned(),
            options: Vec::new(),
            default: None,
            required: true,
        });
        view.palette_mut()
            .index
            .replace_kind(Kind::Quicklink, vec![link]);
    });
    scene.input(cx, "example");
    scene.press(cx, "tab");
    scene.input(cx, "coast");
    assert_eq!(scene.query(cx), "example");
    assert_eq!(
        cx.update(|cx| scene
            .view
            .read(cx)
            .quicklink_arguments(id, cx)
            .remove("Query")),
        Some("coast".to_owned())
    );
    scene.press(cx, "enter");
    assert_eq!(
        scene.effects.borrow().last(),
        Some(&Effect::TextItem(id.to_owned(), ItemAction::Open))
    );
}

#[gpui_kit::test]
fn the_footer_button_fills_an_empty_argument_before_opening(cx: &mut TestAppContext) {
    use islandcast_core::text_items::placeholders::Argument;

    let scene = open(cx);
    let id = "quicklink:example";
    scene.update(cx, |view, _, _| {
        let mut link = Entry::new(id, "Example Search", Kind::Quicklink);
        link.arguments.push(Argument {
            name: "Query".to_owned(),
            options: Vec::new(),
            default: None,
            required: true,
        });
        view.palette_mut()
            .index
            .replace_kind(Kind::Quicklink, vec![link]);
    });
    scene.input(cx, "example");
    // What the footer's primary button runs on a click.
    scene.update(cx, |view, window, cx| {
        view.activate_or_focus_missing(window, cx)
    });
    assert!(
        scene.effects.borrow().is_empty(),
        "it opened with the field empty"
    );
    scene.input(cx, "coast");
    assert_eq!(scene.query(cx), "example", "the caret stayed in the search");
}

#[gpui_kit::test]
fn an_ime_composition_keeps_the_arrows(cx: &mut TestAppContext) {
    use gpui_kit::EntityInputHandler;
    use islandcast_core::launcher::palette::Environment;

    let scene = open(cx);
    let selection = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let palette = scene.view.read(cx).palette();
            let running = Default::default();
            let screen = palette.screen(Environment {
                now: 1_800_000_000.0,
                running: &running,
                version: "1.0",
            });
            palette.selection(&screen)
        })
    };
    let before = selection(cx);
    scene.update(cx, |view, window, cx| {
        view.input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "ka", None, window, cx)
        })
    });
    for key in ["down", "ctrl-n"] {
        scene.press(cx, key);
        assert_eq!(
            selection(cx),
            before,
            "{key} meant for the IME moved the list"
        );
    }
}

#[gpui_kit::test]
fn command_w_hides_from_any_screen(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-w");
    assert_eq!(scene.effects.take(), [Effect::Hide]);
    scene.update(cx, |view, _, cx| {
        let page = cx.new(|_| gpui_kit::Empty);
        view.show_page(page.into(), cx);
    });
    scene.press(cx, "cmd-w");
    assert_eq!(
        scene.effects.take(),
        [Effect::Hide],
        "a feature's screen kept ⌘W"
    );
}

#[gpui_kit::test]
fn the_arrows_move_the_selection_the_return_key_opens(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "down");
    scene.press(cx, "down");
    scene.press(cx, "up");
    scene.press(cx, "enter");
    assert!(
        scene
            .effects
            .borrow()
            .contains(&Effect::Launch("/Applications/Mail.app".to_owned()))
    );
}

#[gpui_kit::test]
fn escape_closes_the_menu_then_clears_the_field_then_folds_then_hides(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.input(cx, "no");
    scene.press(cx, "cmd-k");
    assert!(cx.update(|cx| scene.view.read(cx).palette().is_menu_open()));

    scene.press(cx, "escape");
    assert!(!cx.update(|cx| scene.view.read(cx).palette().is_menu_open()));
    assert_eq!(scene.query(cx), "no");

    scene.press(cx, "escape");
    assert_eq!(scene.query(cx), "");
    assert!(scene.effects.borrow().is_empty());

    scene.press(cx, "escape");
    assert!(cx.update(|cx| scene.view.read(cx).palette().is_compact()));
    assert!(scene.effects.borrow().is_empty());

    scene.press(cx, "escape");
    assert_eq!(scene.effects.borrow().as_slice(), [Effect::Hide]);
}

#[gpui_kit::test]
fn a_click_outside_the_actions_menu_only_closes_it(cx: &mut TestAppContext) {
    let scene = open(cx);
    // A row near the top of the list, far to the left of the menu.
    let row = point(px(60.0), px(super::HEADER_ZONE + 2.0 * super::ROW_HEIGHT));
    for button in [MouseButton::Left, MouseButton::Right] {
        scene.press(cx, "cmd-k");
        assert!(scene.menu_is_open(cx));
        scene.click_at(cx, row, button);
        assert!(!scene.menu_is_open(cx), "{button:?} left the menu open");
        assert!(
            scene.effects.borrow().is_empty(),
            "{button:?} reached the row under the menu"
        );
    }
    // The same click with no menu open does reach a row.
    scene.click_at(cx, row, MouseButton::Left);
    assert!(
        scene
            .effects
            .borrow()
            .iter()
            .any(|effect| matches!(effect, Effect::Launch(_)))
    );
}

#[gpui_kit::test]
fn a_row_loses_its_hover_shade_when_the_pointer_or_keyboard_leaves_it(cx: &mut TestAppContext) {
    let scene = open(cx);
    let hovered = |cx: &mut TestAppContext| cx.update(|cx| scene.view.read(cx).hovered_row);
    let row = point(px(60.0), px(super::HEADER_ZONE + 2.0 * super::ROW_HEIGHT));
    let move_to = |cx: &mut TestAppContext, position| {
        let mut cx = VisualTestContext::from_window(scene.window, cx);
        cx.simulate_mouse_move(position, None, Modifiers::default());
        cx.update(|window, cx| window.render_frame(cx));
    };

    move_to(cx, row);
    assert!(hovered(cx).is_some(), "moving onto a row did not shade it");
    // The search field, above every row.
    move_to(cx, point(px(60.0), px(4.0)));
    assert_eq!(hovered(cx), None, "the shade stayed after the pointer left");

    move_to(cx, row);
    assert!(hovered(cx).is_some());
    scene.press(cx, "down");
    assert_eq!(hovered(cx), None, "the shade stayed after a key");
}

#[gpui_kit::test]
fn pasted_lines_join_with_spaces(cx: &mut TestAppContext) {
    let scene = open(cx);
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
        "Visual\r\nStudio\n\nCode".to_owned(),
    ));
    // Paste is what ⌘V is bound to; dispatched here so the test reads the same on any host.
    cx.update_window(scene.window, |_, window, cx| {
        window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
        window.render_frame(cx);
    })
    .expect("the window is open");
    assert_eq!(scene.query(cx), "Visual Studio Code");
}

#[gpui_kit::test]
fn typing_after_a_quick_reopen_replaces_the_kept_search(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.input(cx, "saf");
    scene.update(cx, |view, window, cx| {
        view.present_preserving_search(window, cx)
    });
    assert_eq!(scene.query(cx), "saf");
    scene.input(cx, "no");
    assert_eq!(scene.query(cx), "no");
}

#[gpui_kit::test]
fn a_command_chord_never_flashes_the_favorite_digits(cx: &mut TestAppContext) {
    let scene = open(cx);
    let revealed = |cx: &mut TestAppContext| cx.update(|cx| scene.view.read(cx).command_held);
    let hold = |cx: &mut TestAppContext, command: bool| {
        let mut cx = VisualTestContext::from_window(scene.window, cx);
        let modifiers = if command {
            Modifiers::command()
        } else {
            Modifiers::default()
        };
        cx.simulate_modifiers_change(modifiers);
    };

    hold(cx, true);
    assert!(!revealed(cx), "the digits showed as soon as ⌘ went down");
    cx.executor().advance_clock(super::COMMAND_HOLD_DELAY);
    assert!(revealed(cx), "a held ⌘ never showed the digits");
    hold(cx, false);
    assert!(!revealed(cx));

    hold(cx, true);
    scene.press(cx, "cmd-k");
    cx.executor().advance_clock(super::COMMAND_HOLD_DELAY * 2);
    assert!(!revealed(cx), "⌘K showed the digits");
}

#[gpui_kit::test]
fn an_answer_is_copied_and_never_opened(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.input(cx, "128*4+16");
    scene.press(cx, "enter");
    assert!(matches!(
        scene.effects.borrow().as_slice(),
        [Effect::Hide, Effect::AcceptCalculation(calculation, _, _)]
            if matches!(&calculation.value, islandcast_core::downloads_extras::inline::Value::Answer { copy, .. } if copy == "528")
    ));
}

#[gpui_kit::test]
fn the_full_calculator_handles_compound_units(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.input(cx, "1 km to m");
    scene.press(cx, "enter");
    assert!(matches!(
        scene.effects.borrow().as_slice(),
        [Effect::Hide, Effect::AcceptCalculation(calculation, _, _)]
            if matches!(&calculation.value, islandcast_core::downloads_extras::inline::Value::Answer { copy, .. } if copy == "1000 m")
    ));
}

#[gpui_kit::test]
fn the_swatch_copies_alpha_and_lists_other_copy_formats(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.input(cx, "#12a8");
    scene.press(cx, "enter");
    assert_eq!(
        scene.effects.borrow().as_slice(),
        [Effect::Hide, Effect::Copy("#1122AA88".into())]
    );
    scene.effects.borrow_mut().clear();
    scene.press(cx, "cmd-k");
    scene.press(cx, "enter");
    assert_eq!(
        scene.effects.borrow().as_slice(),
        [Effect::Hide, Effect::Copy("#1122AA".into())]
    );
}

#[gpui_kit::test]
fn a_question_owns_the_keyboard_until_it_is_answered(cx: &mut TestAppContext) {
    let scene = open(cx);
    let restart = || Dialog {
        symbol: "restart",
        title: "Restart this Mac?".to_owned(),
        message: "Unsaved changes may be lost.".to_owned(),
        confirm_title: Some("Restart".to_owned()),
        answer: Answer::Run(SystemAction::Restart),
    };

    scene.update(cx, |view, _, cx| view.ask(restart(), cx));
    scene.press(cx, "escape");
    assert!(
        scene.answers.borrow().is_empty(),
        "declining ran the action"
    );
    assert!(
        scene.effects.borrow().is_empty(),
        "declining hid the launcher"
    );

    scene.update(cx, |view, _, cx| view.ask(restart(), cx));
    scene.press(cx, "enter");
    assert_eq!(
        scene.answers.borrow().as_slice(),
        [Answer::Run(SystemAction::Restart)]
    );
    assert!(scene.effects.borrow().is_empty(), "the answer opened a row");
}

// Ported from Tinycast, Tests/VolumeTests.swift and DialogController.swift,
// fa0347111, AGPL-3.0-or-later.
#[gpui_kit::test]
fn the_volume_picker_only_applies_the_confirmed_level(cx: &mut TestAppContext) {
    use islandcast_core::display_sound::Fraction;

    let scene = open(cx);
    let initial = Fraction::new(0.37).unwrap();
    scene.update(cx, |view, _, cx| {
        view.ask_volume(initial, Images::none(), cx)
    });
    scene.press(cx, "right");
    assert!(scene.answers.borrow().is_empty());
    scene.press(cx, "escape");
    assert_eq!(scene.answers.borrow().as_slice(), [Answer::CancelVolume]);

    scene.update(cx, |view, _, cx| {
        view.ask_volume(initial, Images::none(), cx)
    });
    scene.press(cx, "right");
    scene.press(cx, "enter");
    assert_eq!(
        scene.answers.borrow().last(),
        Some(&Answer::SetVolume(Fraction::new(0.4).unwrap()))
    );
    assert!(scene.effects.borrow().is_empty());
}

#[gpui_kit::test]
fn an_application_row_spells_the_hot_key_it_was_given(cx: &mut TestAppContext) {
    use islandcast_core::hyper_key::{PhysicalKey, Preferences};
    use islandcast_core::launcher::DEFAULT_SHORTCUT;

    let scene = open(cx);
    let caps = |cx: &mut TestAppContext, name: &str| {
        cx.update(|cx| scene.view.read(cx).hotkey_caps(&application(name)))
    };
    assert_eq!(caps(cx, "Mail"), None);

    scene.update(cx, |view, _, cx| {
        view.palette_mut()
            .app_hotkeys
            .set("com.example.mail", Some(DEFAULT_SHORTCUT));
        cx.notify();
    });
    assert_eq!(
        caps(cx, "Mail"),
        Some(["⌃", "⌥", "⇧", "⌘", "Space"].map(String::from).to_vec())
    );
    assert_eq!(caps(cx, "Notes"), None);

    // With a Hyper Key the same chord reads as that one key.
    scene.update(cx, |view, _, cx| {
        let hyper = Preferences {
            key: PhysicalKey::CapsLock,
            ..Preferences::default()
        };
        view.set_hyper_key(hyper, cx);
    });
    assert_eq!(caps(cx, "Mail").map(|caps| caps.len()), Some(2));
}

#[gpui_kit::test]
fn a_command_row_spells_the_hot_key_its_feature_reported(cx: &mut TestAppContext) {
    use islandcast_core::launcher::DEFAULT_SHORTCUT;
    use islandcast_core::launcher::command::Command;

    let scene = open(cx);
    let caps = |cx: &mut TestAppContext, id: &str| {
        let entry = Entry::new(id, "A command", Kind::Command);
        cx.update(|cx| scene.view.read(cx).hotkey_caps(&entry))
    };
    let lock = "system-action:lock-screen";
    assert_eq!(caps(cx, lock), None);
    scene.update(cx, |view, _, cx| {
        let keys = vec!["⌘".to_owned(), "L".to_owned()];
        view.palette_mut().replace_hotkey_caps(
            |id| id.starts_with("system-action:"),
            [(lock.to_owned(), keys)],
        );
        cx.notify();
    });
    assert_eq!(caps(cx, lock), Some(vec!["⌘".to_owned(), "L".to_owned()]));

    // The emoji picker's shortcut is reported with the shortcut itself.
    let emoji = Command::SearchEmoji.id();
    assert_eq!(caps(cx, emoji), None);
    scene.update(cx, |view, _, cx| {
        view.set_emoji_shortcut(Some(DEFAULT_SHORTCUT), None, cx);
    });
    assert_eq!(
        caps(cx, emoji),
        Some(["⌃", "⌥", "⇧", "⌘", "Space"].map(String::from).to_vec())
    );
    assert!(caps(cx, lock).is_some(), "another feature's is left alone");
    scene.update(cx, |view, _, cx| view.set_emoji_shortcut(None, None, cx));
    assert_eq!(caps(cx, emoji), None);
}

const CHOICE_LINK: &str = "quicklink:choice";

fn open_quicklink_with_choices(cx: &mut TestAppContext) -> Scene {
    use islandcast_core::text_items::placeholders::Argument;

    let scene = open(cx);
    scene.update(cx, |view, _, _| {
        let mut link = Entry::new(CHOICE_LINK, "Example Search", Kind::Quicklink);
        link.arguments.push(Argument {
            name: "Scope".into(),
            options: vec!["local".into(), "remote".into()],
            default: Some("local".into()),
            required: false,
        });
        view.palette_mut()
            .index
            .replace_kind(Kind::Quicklink, vec![link]);
    });
    scene.input(cx, "example");
    scene.press(cx, "tab");
    scene
}

#[gpui_kit::test]
fn quicklink_choices_reject_unlisted_values(cx: &mut TestAppContext) {
    use islandcast_core::text_items::launcher::ItemAction;

    let scene = open_quicklink_with_choices(cx);
    scene.input(cx, "lo");
    scene.press(cx, "enter");
    assert!(scene.effects.borrow().is_empty());
    assert!(cx.update(|cx| {
        scene
            .view
            .read(cx)
            .quicklink_arguments(CHOICE_LINK, cx)
            .is_empty()
    }));
    scene.press(cx, "escape");
    scene.press(cx, "cmd-k");
    scene.press(cx, "enter");
    assert!(
        scene.effects.borrow().is_empty(),
        "Actions opened an invalid choice"
    );
    assert!(!cx.update(|cx| {
        scene
            .view
            .read(cx)
            .palette()
            .ranking
            .has_ranking(CHOICE_LINK)
    }));

    scene.input(cx, "cal");
    scene.press(cx, "enter");
    assert_eq!(
        scene.effects.borrow().last(),
        Some(&Effect::TextItem(CHOICE_LINK.into(), ItemAction::Open))
    );
    assert!(cx.update(|cx| {
        scene
            .view
            .read(cx)
            .palette()
            .ranking
            .has_ranking(CHOICE_LINK)
    }));
}

#[gpui_kit::test]
fn quicklink_drafts_are_released_on_hide_and_clear(cx: &mut TestAppContext) {
    let scene = open_quicklink_with_choices(cx);
    let values = |cx: &mut TestAppContext| {
        cx.update(|cx| scene.view.read(cx).quicklink_arguments(CHOICE_LINK, cx))
    };
    scene.input(cx, "local");
    assert_eq!(values(cx).get("Scope").map(String::as_str), Some("local"));
    scene.update(cx, |view, _, cx| view.clear_file_images(cx));
    assert!(values(cx).is_empty(), "hiding kept the draft");

    scene.update(cx, |view, window, cx| {
        view.present_preserving_search(window, cx)
    });
    scene.press(cx, "tab");
    scene.input(cx, "remote");
    assert_eq!(values(cx).get("Scope").map(String::as_str), Some("remote"));
    scene.press(cx, "escape");
    scene.press(cx, "escape");
    assert!(values(cx).is_empty(), "clearing the search kept the draft");
}

#[gpui_kit::test]
fn command_escape_returns_from_a_feature_screen_to_blank_root(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.input(cx, "mail");
    scene.update(cx, |view, _, cx| {
        let page = cx.new(|_| gpui_kit::Empty);
        view.show_page(page.into(), cx);
    });
    scene.press(cx, "cmd-escape");
    assert!(!cx.update(|cx| scene.view.read(cx).has_page()));
    assert_eq!(scene.query(cx), "");
    assert!(scene.effects.borrow().is_empty());
}

#[gpui_kit::test]
fn backspace_keeps_clipboard_history_open_during_delete_all(cx: &mut TestAppContext) {
    use crate::clipboard::{History, Presented, Request};
    use islandcast_core::clipboard::FileKind;

    let scene = open(cx);
    let confirmed = Rc::new(std::cell::Cell::new(false));
    scene.update(cx, |view, window, cx| {
        let history = cx.new(|cx| History::new(Images::none(), |_| FileKind::Other, window, cx));
        let confirmed = confirmed.clone();
        cx.subscribe(&history, move |_, _, request: &Request, _| {
            if *request == Request::DeleteAll {
                confirmed.set(true);
            }
        })
        .detach();
        history.update(cx, |history, cx| {
            history.present(Presented::default(), window, cx);
        });
        view.show_page(history.into(), cx);
    });

    scene.press(cx, "ctrl-shift-x");
    scene.press(cx, "backspace");
    assert!(cx.update(|cx| scene.view.read(cx).has_page()));
    assert!(!confirmed.get());
    scene.press(cx, "enter");
    assert!(confirmed.get());

    scene.press(cx, "backspace");
    assert!(!cx.update(|cx| scene.view.read(cx).has_page()));
}

#[gpui_kit::test]
fn backspace_in_a_feature_search_edits_text_before_returning(cx: &mut TestAppContext) {
    use gpui_kit::component::input::InputState;

    struct Page(Entity<InputState>);

    impl gpui_kit::Render for Page {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            _: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            super::page_search(&self.0, "feature-search", "Search")
        }
    }

    let scene = open(cx);
    scene.input(cx, "mail");
    scene.update(cx, |view, window, cx| {
        let search = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value("a", window, cx);
            input.focus(window, cx);
            input
        });
        let page = cx.new(|_| Page(search));
        view.show_page_closed_by_escape(page.into(), cx);
    });
    scene.press(cx, "backspace");
    assert!(cx.update(|cx| scene.view.read(cx).has_page()));
    scene.press(cx, "shift-backspace");
    assert!(cx.update(|cx| scene.view.read(cx).has_page()));
    scene.press(cx, "backspace");
    assert!(!cx.update(|cx| scene.view.read(cx).has_page()));
    assert_eq!(scene.query(cx), "mail");
    assert!(scene.effects.borrow().is_empty());
}

#[gpui_kit::test]
fn typing_in_the_compact_bar_grows_the_panel_and_notifies(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.update(cx, |view, window, cx| view.present(window, cx));
    assert_eq!(
        cx.update(|cx| scene.view.read(cx).panel_height()),
        crate::island::COMPACT_HEIGHT
    );
    let heights = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = heights.clone();
        cx.observe(&scene.view, move |view, cx| {
            seen.borrow_mut().push(view.read(cx).panel_height());
        })
        .detach();
    });

    scene.input(cx, "sa");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| scene.view.read(cx).panel_height()),
        super::PANEL.1
    );
    assert_eq!(heights.borrow().last(), Some(&super::PANEL.1));
}
