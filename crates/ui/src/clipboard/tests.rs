use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, App, Entity, RenderImage, TestAppContext, Window, WindowOptions, prelude::*,
};
use image::{Frame, RgbaImage};
use islandcast_core::clipboard::{
    Action, Calendar, Content, Entry, EntryId, FileKind, PasteAction, TypeFilter,
};

use super::notice::{Notice, Tone};
use super::{History, Presented, Request};
use crate::images::Images;

const HOUR: i64 = 3_600_000;

thread_local! {
    /// The bytes this thread has asked the allocator for, so a test can see what a frame copies.
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call goes to the system allocator unchanged; only a per-thread sum is kept.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's contract is passed on as it is.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's contract is passed on as it is.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
        // SAFETY: the caller's contract is passed on as it is.
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is passed on as it is.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn count(bytes: usize) {
    // A thread that is shutting down has no counter left; its bytes are not a frame's.
    let _ = ALLOCATED.try_with(|total| total.set(total.get() + bytes));
}

fn allocated() -> usize {
    ALLOCATED.with(Cell::get)
}

fn picture() -> Arc<RenderImage> {
    Arc::new(RenderImage::new([Frame::new(RgbaImage::new(64, 64))]))
}

const NOW: i64 = 1_700_000_000_000;

fn id(number: i64) -> EntryId {
    EntryId::detached(number)
}

fn entry(number: i64, content: Content, age: i64, pinned: bool) -> Entry {
    Entry {
        id: id(number),
        content,
        copied_at: NOW - age,
        source: None,
        pinned_at: pinned.then_some(NOW - age),
    }
}

/// A pin, two texts and a file that is gone, in the order the history lists them.
fn samples() -> Vec<Entry> {
    vec![
        entry(
            1,
            Content::Text("hello@example.com".into()),
            50 * HOUR,
            true,
        ),
        entry(2, Content::Text("The quick brown fox".into()), HOUR, false),
        entry(3, Content::Text("#4F46E5".into()), 2 * HOUR, false),
        entry(
            4,
            Content::File("/Users/sam/Documents/plan.pdf".into()),
            3 * HOUR,
            false,
        ),
    ]
}

fn calendar() -> Calendar {
    Calendar {
        today: NOW - 6 * HOUR,
        yesterday: NOW - 30 * HOUR,
        this_week: NOW - 72 * HOUR,
        this_month: NOW - 400 * HOUR,
    }
}

struct Scene {
    window: AnyWindowHandle,
    view: Entity<History>,
    requests: Rc<RefCell<Vec<Request>>>,
}

/// The screen, presented and showing the samples with the newest copy highlighted.
fn open(cx: &mut TestAppContext) -> Scene {
    cx.update(gpui_kit::init);
    let (window, view) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| History::new(Images::none(), |_| FileKind::Pdf, window, cx))
            })
        })
        .expect("the window opens");
    let requests = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = requests.clone();
        cx.subscribe(&view, move |_, request: &Request, _| {
            seen.borrow_mut().push(request.clone());
        })
        .detach();
    });
    let scene = Scene {
        window,
        view,
        requests,
    };
    scene.act(cx, |window, cx| {
        scene.view.update(cx, |view, cx| {
            view.present(Presented::default(), window, cx);
        });
    });
    assert_eq!(
        scene.take(),
        [Request::Search {
            query: String::new(),
            filter: TypeFilter::All
        }]
    );
    scene.show(cx, samples());
    assert_eq!(scene.take(), [Request::Inspect(id(2))]);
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

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |window, cx| window.press(key, cx));
    }

    /// Answers a search the way the app does.
    fn show(&self, cx: &mut TestAppContext, entries: Vec<Entry>) {
        let landing = entries
            .iter()
            .find(|entry| entry.pinned_at.is_none())
            .map(|entry| entry.id);
        self.act(cx, |_, cx| {
            self.view.update(cx, |view, cx| {
                view.set_results(entries, landing, calendar(), cx);
            });
        });
    }

    fn selected(&self, cx: &mut TestAppContext) -> Option<EntryId> {
        cx.update(|cx| self.view.read(cx).selected())
    }

    fn take(&self) -> Vec<Request> {
        self.requests.take()
    }
}

fn run(number: i64, action: Action) -> Request {
    Request::Run {
        id: id(number),
        action,
    }
}

#[gpui_kit::test]
fn the_arrows_move_the_highlight_and_each_return_runs_its_action(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "down");
    assert_eq!(scene.selected(cx), Some(id(3)));
    assert_eq!(scene.take(), [Request::Inspect(id(3))]);

    scene.press(cx, "up");
    scene.press(cx, "up");
    // The top row stops the highlight.
    scene.press(cx, "up");
    assert_eq!(scene.selected(cx), Some(id(1)));
    scene.take();

    scene.press(cx, "enter");
    scene.press(cx, "cmd-enter");
    scene.press(cx, "alt-enter");
    assert_eq!(
        scene.take(),
        [
            run(1, Action::Reuse(PasteAction::Paste)),
            run(1, Action::Reuse(PasteAction::Copy)),
            run(1, Action::PasteKeepingOpen),
        ]
    );
}

#[gpui_kit::test]
fn typing_searches_and_escape_clears_the_query_before_it_leaves(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |window, cx| window.input("fox", cx));
    // One search a letter; each reads the field as it stands when it is answered.
    assert_eq!(
        scene.take().last(),
        Some(&Request::Search {
            query: "fox".into(),
            filter: TypeFilter::All
        })
    );

    scene.press(cx, "escape");
    assert_eq!(
        scene.take(),
        [Request::Search {
            query: String::new(),
            filter: TypeFilter::All
        }]
    );
    scene.press(cx, "escape");
    assert_eq!(scene.take(), [Request::Leave]);
}

#[gpui_kit::test]
fn the_filter_menu_searches_again_with_the_chosen_type(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-p");
    scene.press(cx, "down");
    scene.press(cx, "enter");
    assert_eq!(
        scene.take(),
        [Request::Search {
            query: String::new(),
            filter: TypeFilter::ALL[1]
        }]
    );
    assert_eq!(
        cx.update(|cx| scene.view.read(cx).filter()),
        TypeFilter::ALL[1]
    );

    scene.press(cx, "cmd-p");
    scene.press(cx, "enter");
    assert!(
        scene.take().is_empty(),
        "the active filter must not start another search"
    );

    // Escape closes an open menu and leaves the screen where it is.
    scene.press(cx, "cmd-p");
    scene.press(cx, "escape");
    assert!(scene.take().is_empty());
}

#[gpui_kit::test]
fn the_actions_menu_runs_the_row_it_is_left_on(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-k");
    scene.press(cx, "down");
    scene.press(cx, "enter");
    assert_eq!(scene.take(), [run(2, Action::Reuse(PasteAction::Copy))]);

    // A query narrows the rows; Return runs the first one left.
    scene.press(cx, "cmd-k");
    scene.act(cx, |window, cx| window.input("pin", cx));
    scene.press(cx, "enter");
    assert_eq!(scene.take(), [run(2, Action::TogglePin)]);
}

#[gpui_kit::test]
fn the_shortcuts_act_on_the_highlighted_entry(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-.");
    scene.press(cx, "ctrl-x");
    assert_eq!(
        scene.take(),
        [run(2, Action::TogglePin), run(2, Action::Delete)]
    );

    // A text entry has no file to reveal or open.
    scene.press(cx, "cmd-f");
    assert!(scene.take().is_empty());

    // ⌘1 reuses the first pin wherever the highlight is.
    scene.press(cx, "cmd-1");
    assert_eq!(
        scene.take(),
        [
            Request::Inspect(id(1)),
            run(1, Action::Reuse(PasteAction::Paste))
        ]
    );
}

#[gpui_kit::test]
fn deleting_every_entry_asks_first(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "ctrl-shift-x");
    assert!(scene.take().is_empty());
    scene.press(cx, "escape");
    assert!(scene.take().is_empty(), "declining deleted or left");

    scene.press(cx, "ctrl-shift-x");
    scene.press(cx, "enter");
    assert_eq!(scene.take(), [Request::DeleteAll]);
}

#[gpui_kit::test]
fn an_edit_is_saved_with_command_return_and_dropped_with_escape(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-e");
    scene.act(cx, |window, cx| window.input("!", cx));
    // Return alone is a line break in the editor.
    scene.press(cx, "cmd-enter");
    let requests = scene.take();
    let [Request::Edit { id: edited, text }] = requests.as_slice() else {
        panic!("{requests:?}");
    };
    assert_eq!(*edited, id(2));
    assert!(
        text.contains("The quick brown fox") && text.contains('!'),
        "{text}"
    );

    scene.press(cx, "cmd-e");
    scene.press(cx, "escape");
    assert!(scene.take().is_empty());

    // A file has no text to edit.
    scene.press(cx, "down");
    scene.press(cx, "down");
    scene.take();
    scene.press(cx, "cmd-e");
    scene.press(cx, "cmd-enter");
    assert_eq!(scene.take(), [run(4, Action::Reuse(PasteAction::Copy))]);
}

#[gpui_kit::test]
fn the_highlight_follows_a_new_copy_and_survives_a_deleted_row(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "down");
    scene.take();

    // The highlighted row is deleted: the one that took its place gets the highlight.
    let mut entries = samples();
    entries.retain(|entry| entry.id != id(3));
    scene.show(cx, entries.clone());
    assert_eq!(scene.selected(cx), Some(id(4)));

    // A new copy lands while nothing is typed: the highlight goes to it.
    entries.insert(1, entry(5, Content::Text("new".into()), 0, false));
    scene.show(cx, entries);
    assert_eq!(scene.selected(cx), Some(id(5)));
}

#[gpui_kit::test]
fn a_screen_put_away_leaves_the_keys_alone(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |_, cx| {
        scene.view.update(cx, |view, cx| view.dismiss(cx))
    });
    scene.press(cx, "down");
    scene.press(cx, "enter");
    scene.press(cx, "escape");
    assert!(scene.take().is_empty());
    assert_eq!(scene.selected(cx), Some(id(2)));
}

#[gpui_kit::test]
fn a_notice_keeps_the_last_message_it_was_given(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, notice) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Notice::new(Images::none()))
            })
        })
        .expect("the window opens");
    assert!(cx.update(|cx| notice.read(cx).message().is_none()));
    cx.update(|cx| {
        notice.update(cx, |notice, cx| {
            notice.show("Copied path", Tone::Info, cx);
            notice.show("Couldn’t copy", Tone::Danger, cx);
        });
    });
    cx.update(|cx| {
        assert_eq!(
            notice.read(cx).message(),
            Some(("Couldn’t copy", Tone::Danger))
        );
    });
}

#[gpui_kit::test]
fn drawing_the_screen_copies_none_of_the_clips(cx: &mut TestAppContext) {
    let scene = open(cx);
    // 300 clips of 32 KiB each: the screen holds over 9 MiB of text.
    let clip = "x".repeat(32 * 1024);
    let clips: Vec<_> = (10..310)
        .map(|number| {
            entry(
                number,
                Content::Text(format!("{number} {clip}")),
                number,
                false,
            )
        })
        .collect();
    let held: usize = clips.len() * clip.len();
    scene.show(cx, clips);
    scene.take();

    let before = allocated();
    scene.act(cx, |_, cx| scene.view.update(cx, |_, cx| cx.notify()));
    let copied = allocated() - before;
    assert!(
        copied < held / 10,
        "one frame allocated {copied} bytes over {held} bytes of clips"
    );
}

#[gpui_kit::test]
fn the_screen_lets_go_of_pictures_it_no_longer_shows(cx: &mut TestAppContext) {
    let scene = open(cx);
    let mut entries = samples();
    entries.insert(
        1,
        entry(5, Content::Image("/tmp/clip-a.png".into()), 0, false),
    );
    entries.insert(
        2,
        entry(6, Content::Image("/tmp/clip-b.png".into()), 0, false),
    );
    scene.show(cx, entries);
    assert_eq!(scene.selected(cx), Some(id(5)));
    let (row, preview) = (picture(), picture());
    scene.act(cx, |_, cx| {
        scene.view.update(cx, |view, cx| {
            view.set_thumbnail(id(6), row.clone(), cx);
            view.set_preview(id(5), preview.clone(), cx);
        });
    });
    scene.act(cx, |window, _| {
        assert!(window.has_image_atlas_entry(&row));
        assert!(window.has_image_atlas_entry(&preview));
    });

    // Another entry is highlighted: the old preview leaves the view and the window's atlas.
    scene.press(cx, "down");
    scene.act(cx, |window, _| {
        assert!(!window.has_image_atlas_entry(&preview))
    });
    assert_eq!(Arc::strong_count(&preview), 1);

    // Put away, the screen holds no entries and no pictures until it is opened again.
    scene.act(cx, |_, cx| {
        scene.view.update(cx, |view, cx| view.dismiss(cx));
    });
    scene.act(cx, |window, _| assert!(!window.has_image_atlas_entry(&row)));
    assert_eq!(Arc::strong_count(&row), 1);
    cx.update(|cx| assert!(scene.view.read(cx).entries.is_empty()));
}

#[gpui_kit::test]
fn row_pictures_out_of_view_go_once_their_budget_is_spent(cx: &mut TestAppContext) {
    let scene = open(cx);
    let images: Vec<_> = (10..210)
        .map(|number| {
            let path = format!("/tmp/clip-{number}.png");
            entry(number, Content::Image(path.into()), number, false)
        })
        .collect();
    scene.show(cx, images);
    // Each picture is 64 KiB of pixels, so 200 of them would be 12.5 MiB.
    scene.act(cx, |_, cx| {
        scene.view.update(cx, |view, cx| {
            for number in 10..210 {
                let picture = Arc::new(RenderImage::new([Frame::new(RgbaImage::new(128, 128))]));
                view.set_thumbnail(id(number), picture, cx);
            }
        });
    });
    cx.update(|cx| {
        let view = scene.view.read(cx);
        let held: usize = view
            .thumbnails
            .values()
            .filter_map(|picture| picture.as_bytes(0).map(<[u8]>::len))
            .sum();
        assert!(
            held <= super::ROW_PICTURE_BYTES,
            "{held} bytes of row pictures"
        );
        assert!(!view.drawn.is_empty());
        assert!(
            view.drawn
                .iter()
                .all(|row| view.thumbnails.contains_key(row))
        );
    });
}

#[gpui_kit::test]
fn a_new_query_lands_on_its_first_match_and_a_refresh_keeps_the_highlight(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "down");
    scene.press(cx, "down");
    assert_eq!(scene.selected(cx), Some(id(4)));
    scene.act(cx, |window, cx| window.input("o", cx));
    let found = |cx: &mut TestAppContext| {
        let entries: Vec<_> = samples()
            .into_iter()
            .filter(|entry| entry.id != id(3))
            .collect();
        scene.act(cx, |_, cx| {
            scene.view.update(cx, |view, cx| {
                view.set_results(entries, Some(id(1)), calendar(), cx);
            });
        });
    };
    found(cx);
    assert_eq!(scene.selected(cx), Some(id(1)));

    // The same query answered again, as after a copy, leaves the highlight where it was.
    scene.press(cx, "down");
    assert_eq!(scene.selected(cx), Some(id(2)));
    found(cx);
    assert_eq!(scene.selected(cx), Some(id(2)));
}

#[gpui_kit::test]
fn a_modified_return_acts_on_the_clip_while_a_menu_is_up(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-k");
    scene.press(cx, "down");
    scene.press(cx, "alt-enter");
    assert_eq!(scene.take(), [run(2, Action::PasteKeepingOpen)]);
}

#[gpui_kit::test]
fn a_pinned_image_pastes_under_a_plain_text_default_as_return_does(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |window, cx| {
        scene.view.update(cx, |view, cx| {
            let presented = Presented {
                default_action: PasteAction::PlainText,
                ..Presented::default()
            };
            view.present(presented, window, cx);
        });
    });
    let image = entry(7, Content::Image("/tmp/clip-pin.png".into()), HOUR, true);
    let mut entries = vec![image];
    entries.extend(
        samples()
            .into_iter()
            .filter(|entry| entry.pinned_at.is_none()),
    );
    scene.show(cx, entries);
    scene.take();
    scene.press(cx, "cmd-1");
    assert_eq!(
        scene.take(),
        [
            Request::Inspect(id(7)),
            run(7, Action::Reuse(PasteAction::Paste))
        ]
    );
}

#[gpui_kit::test]
fn deleting_every_entry_is_offered_when_the_search_shows_none(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |window, cx| window.input("nothing matches", cx));
    scene.show(cx, Vec::new());
    scene.take();
    scene.press(cx, "ctrl-shift-x");
    scene.press(cx, "enter");
    assert_eq!(scene.take(), [Request::DeleteAll]);
}

#[gpui_kit::test]
fn a_menu_query_highlights_its_best_match(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-k");
    // "Edit Entry" comes first, "Pin Entry" matches better.
    scene.act(cx, |window, cx| window.input("entry", cx));
    scene.press(cx, "enter");
    assert_eq!(scene.take(), [run(2, Action::TogglePin)]);
}

#[gpui_kit::test]
fn the_keyboard_scrolls_the_menu_to_its_highlight(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.press(cx, "cmd-k");
    for _ in 0..12 {
        scene.press(cx, "down");
    }
    // The last row sits below the menu's 300 points, so the menu has scrolled to show it.
    scene.act(cx, |_, cx| {
        let view = scene.view.read(cx);
        let shown = view.menu_scroll.bounds();
        let (_, selection) = view.menu.expect("the menu is open");
        let row = view
            .menu_scroll
            .bounds_for_item(1 + 2 * selection)
            .expect("the row is laid out");
        // Item bounds are laid out before the scroll; the offset moves them into view.
        let scrolled = view.menu_scroll.offset().y;
        assert!(scrolled < gpui_kit::px(0.0));
        assert!(
            row.bottom() + scrolled <= shown.bottom() + gpui_kit::px(0.5),
            "{row:?} below {shown:?}"
        );
    });
}

#[gpui_kit::test]
fn a_picture_that_arrives_after_the_screen_is_put_away_is_not_kept(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |_, cx| {
        scene.view.update(cx, |view, cx| view.dismiss(cx));
    });
    let late = picture();
    scene.act(cx, |_, cx| {
        scene.view.update(cx, |view, cx| {
            view.set_preview(id(2), late.clone(), cx);
            view.set_thumbnail(id(2), late.clone(), cx);
        });
    });
    assert_eq!(Arc::strong_count(&late), 1);
}

#[gpui_kit::test]
fn preview_text_can_be_selected(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |window, cx| {
        let start = gpui_kit::point(
            gpui_kit::px(super::LIST_WIDTH as f32 + super::PREVIEW_PADDING + 2.),
            gpui_kit::px(super::HEADER_ZONE + 8.),
        );
        let end = start + gpui_kit::point(gpui_kit::px(155.), gpui_kit::px(0.));
        window.drag(start, end, cx);
        assert_eq!(
            gpui_kit::base::TextSelection::selected_text(window, cx),
            "The quick brown fox"
        );
        window.press("cmd-c", cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("The quick brown fox")
        );
    });
    assert!(scene.take().is_empty());
}

#[gpui_kit::test]
fn return_does_not_use_a_result_from_the_previous_query(cx: &mut TestAppContext) {
    let scene = open(cx);
    scene.act(cx, |window, cx| window.input("r", cx));
    assert_eq!(
        scene.take(),
        [Request::Search {
            query: "r".into(),
            filter: TypeFilter::All
        }]
    );
    scene.press(cx, "enter");
    assert!(scene.take().is_empty(), "old results must not run");
}
