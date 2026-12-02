#![cfg(feature = "storage")]

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use islandcast_core::Rect;
use islandcast_core::capture::{
    Cancellation, Capture, Color, ColorFormat, Command, CommandSettings, Destination, DisplayStill,
    Error, Frozen, Hotkey, Image, Job, Notice, Observation, Output, Point, Selection, Start, Store,
    System, Window, WindowSharing, WindowStills, composited_window, covering_display, order_text,
    preferred_languages,
};

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn point(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn solid(width: u32, height: u32, scale: f64, color: [u8; 4]) -> Image {
    Image::new(
        width,
        height,
        scale,
        color.repeat((width * height) as usize),
    )
    .unwrap()
}

fn frozen() -> Frozen {
    Frozen::new(
        vec![DisplayStill {
            id: 1,
            frame: rect(0.0, 0.0, 50.0, 50.0),
            image: solid(100, 100, 2.0, [0, 0, 0, 255]),
        }],
        vec![],
    )
    .unwrap()
}

#[derive(Default)]
struct Fake {
    events: RefCell<Vec<String>>,
    deny_copy: Cell<bool>,
    deny_screen: Cell<bool>,
    downloads: Option<PathBuf>,
}

impl System for Fake {
    fn request_screen_access(&self) -> bool {
        !self.deny_screen.get()
    }

    fn editor_seed(&self) -> Result<u64, Error> {
        Ok(0)
    }

    fn screen(&self, _: WindowSharing, _: &Cancellation) -> Result<Image, Error> {
        Ok(solid(100, 100, 2.0, [40, 80, 120, 255]))
    }

    fn freeze(&self, _: WindowSharing, _: &Cancellation) -> Result<Frozen, Error> {
        Ok(frozen())
    }

    fn warm_recognizer(&self) {}

    fn recognize(&self, _: &Image, _: &Cancellation) -> Result<Vec<Observation>, Error> {
        Ok(vec![])
    }

    fn copy_png(&self, png: &[u8]) -> Result<(), Error> {
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        self.events.borrow_mut().push("png".into());
        if self.deny_copy.get() {
            Err(Error::Clipboard)
        } else {
            Ok(())
        }
    }

    fn copy_text(&self, text: &str) -> Result<(), Error> {
        if self.deny_copy.get() {
            return Err(Error::Clipboard);
        }
        self.events.borrow_mut().push(text.into());
        Ok(())
    }

    fn open_screen_privacy(&self) {
        self.events.borrow_mut().push("privacy".into());
    }
    fn downloads(&self) -> Option<PathBuf> {
        self.downloads.clone()
    }
    fn screenshot_stem(&self) -> String {
        "Screenshot 2026-01-02 at 03.04.05".into()
    }
}

#[test]
fn command_overrides_persist_without_leaking_hidden_results() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(store.list().unwrap().len(), 4);
    assert_eq!(store.search("MARKUP").unwrap(), vec![Command::Edit]);
    let hotkey = Hotkey {
        key_code: Some(12),
        modifiers: 3,
    };
    store
        .save_command(
            Command::Text,
            &CommandSettings {
                alias: Some("  Read this  ".into()),
                hotkey: Some(hotkey),
                shown: false,
            },
        )
        .unwrap();
    let mut defaults = store.preferences().unwrap();
    defaults.destination = Destination::Both;
    defaults.color_picker = true;
    defaults.show_own_windows = false;
    defaults.screenshot_folder = Some(dir.path().join("chosen"));
    store.save_preferences(&defaults).unwrap();
    drop(store);

    let store = Store::open(dir.path()).unwrap();
    assert_eq!(store.preferences().unwrap(), defaults);
    assert_eq!(
        store.command(Command::Text).unwrap().alias.as_deref(),
        Some("  Read this  ")
    );
    assert_eq!(store.command(Command::Text).unwrap().hotkey, Some(hotkey));
    assert!(store.search("read this").unwrap().is_empty());
    assert!(store.search("ocr").unwrap().is_empty());
    assert_eq!(
        store.search("eyedropper").unwrap(),
        vec![Command::PickColor]
    );
    store
        .save_command(
            Command::Text,
            &CommandSettings {
                alias: Some("\t ".into()),
                ..CommandSettings::default()
            },
        )
        .unwrap();
    assert_eq!(store.command(Command::Text).unwrap().alias, None);
    store.reset_command(Command::Text).unwrap();
    assert_eq!(
        store.command(Command::Text).unwrap(),
        CommandSettings::default()
    );
}

#[test]
fn corrupt_stored_preferences_fall_back_and_invalid_history_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    store
        .save_preferences(&store.preferences().unwrap())
        .unwrap();
    rusqlite::Connection::open(dir.path().join("capture.sqlite3"))
        .unwrap()
        .execute_batch(
            "UPDATE preferences SET destination = 91, color_format = 92;
            INSERT INTO recent_colors(hex) VALUES ('#FF8800'), ('invalid');",
        )
        .unwrap();
    assert_eq!(
        store.preferences().unwrap().destination,
        Destination::Clipboard
    );
    assert_eq!(store.preferences().unwrap().color_format, ColorFormat::Hex);
    assert_eq!(
        store.recent_colors().unwrap(),
        vec![Color::from_hex("#FF8800").unwrap()]
    );
}

#[test]
fn area_stays_on_its_starting_display_and_rounds_outward() {
    let frozen = Frozen::new(
        vec![
            DisplayStill {
                id: 1,
                frame: rect(-100.0, -50.0, 100.0, 100.0),
                image: solid(200, 200, 2.0, [1; 4]),
            },
            DisplayStill {
                id: 2,
                frame: rect(0.0, -50.0, 100.0, 100.0),
                image: solid(100, 100, 1.0, [2; 4]),
            },
        ],
        vec![],
    )
    .unwrap();
    let drag = Selection::Gesture {
        display: 1,
        start: point(-4.75, -10.25),
        end: point(10.0, -5.2),
    };
    let still = frozen.select(drag).unwrap().unwrap();
    assert_eq!(still.size(), (10, 11));
    assert_eq!(still.rgba()[0], 1);
    let whole = frozen
        .select(Selection::Display(point(200.0, 900.0)))
        .unwrap()
        .unwrap();
    assert_eq!(whole.size(), (200, 200));
    assert!(frozen.select(Selection::Cancel).unwrap().is_none());
    for end in [point(-4.75, 5.0), point(f64::NAN, 1.0)] {
        assert!(matches!(
            frozen.select(Selection::Gesture {
                display: 1,
                start: point(-4.75, -10.25),
                end
            }),
            Err(Error::Unavailable)
        ));
    }
    assert!(matches!(
        Frozen::new(vec![], vec![]),
        Err(Error::Unavailable)
    ));
}

#[test]
fn frontmost_eligible_window_blocks_click_until_its_still_exists() {
    let make = |id, alpha, image| WindowStills {
        window: Window {
            id,
            frame: rect(0.0, 0.0, 50.0, 50.0),
            layer: 0,
            visible: true,
            alpha,
        },
        before: None,
        after: None,
        composite: None,
        isolated: image,
    };
    let displays = frozen().displays().to_vec();
    let click = Selection::Gesture {
        display: 1,
        start: point(10.0, 10.0),
        end: point(12.0, 12.0),
    };
    let windows = vec![
        make(1, 0.01, None),
        make(2, 1.0, None),
        make(3, 1.0, Some(solid(50, 50, 1.0, [3; 4]))),
    ];
    let shot = Frozen::new(displays.clone(), windows).unwrap();
    assert_eq!(
        shot.window_at(point(12.0, 12.0))
            .map(|(win, ready)| (win.id, ready)),
        Some((2, false))
    );
    assert!(matches!(shot.select(click), Err(Error::WindowUnavailable)));
    let windows = vec![make(3, 1.0, Some(solid(51, 49, 1.0, [3; 4])))];
    let shot = Frozen::new(displays, windows).unwrap();
    assert_eq!(shot.select(click).unwrap().unwrap().size(), (51, 49));
}

#[test]
fn packed_window_and_movement_use_appropriate_stills() {
    let left = rect(-60.0, 0.0, 60.0, 60.0);
    let right = rect(0.0, 0.0, 60.0, 60.0);
    let layout = [(1, left), (2, right)];
    assert_eq!(
        covering_display(rect(-40.0, 0.0, 40.0, 40.0), &layout),
        Some(1)
    );
    assert_eq!(
        covering_display(rect(-40.0, 0.0, 45.0, 40.0), &layout),
        None
    );
    assert_eq!(covering_display(rect(30.0, 0.0, 40.0, 40.0), &layout), None);

    let frame = rect(15.0, 15.0, 40.0, 40.0);
    let mut rgba = vec![0; 60 * 60 * 4];
    for y in 0..40 {
        for x in 0..40 {
            let offset = (y * 60 + x) * 4;
            rgba[offset..offset + 4].copy_from_slice(&[50, 10, 10, 255]);
        }
    }
    let display = DisplayStill {
        id: 1,
        frame: right,
        image: Image::new(60, 60, 1.0, rgba).unwrap(),
    };
    let composite = composited_window(&display, frame).unwrap();
    assert!(
        composite
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [50, 10, 10, 255])
    );
    let select = Selection::Gesture {
        display: 1,
        start: point(20.0, 20.0),
        end: point(20.0, 20.0),
    };
    let mut stills = WindowStills {
        window: Window {
            id: 3,
            frame,
            layer: 0,
            alpha: 1.0,
            visible: true,
        },
        before: Some(rect(15.5, 15.0, 40.0, 40.0)),
        after: Some(frame),
        composite: Some(composite),
        isolated: Some(solid(40, 40, 1.0, [80, 20, 20, 255])),
    };
    let stable = Frozen::new(vec![display.clone()], vec![stills.clone()]).unwrap();
    assert_eq!(stable.select(select).unwrap().unwrap().rgba()[0], 50);
    stills.after = Some(rect(15.6, 15.0, 40.0, 40.0));
    let moved = Frozen::new(vec![display.clone()], vec![stills.clone()]).unwrap();
    assert_eq!(moved.select(select).unwrap().unwrap().rgba()[0], 80);
    stills.isolated = Some(solid(38, 40, 1.0, [80, 20, 20, 255]));
    let clipped = Frozen::new(vec![display], vec![stills]).unwrap();
    assert!(matches!(
        clipped.select(select),
        Err(Error::WindowUnavailable)
    ));
}

fn screen(capture: &mut Capture, system: &Fake) -> Result<Output, Error> {
    let Start::Screen(job, sharing, cancellation) = capture.run(Command::Screen, system)? else {
        panic!("expected direct capture")
    };
    let Output::Encode(active, image) =
        capture.finish_screen(job, system.screen(sharing, &cancellation))?
    else {
        panic!("expected PNG encoding")
    };
    capture.finish_still(active, image.png().map(|png| (image, png)), system)
}

fn edit(capture: &mut Capture, fake: &Fake) -> (Job, Image) {
    let Start::Edit(job, editor) = capture.run(Command::Edit, fake).unwrap() else {
        panic!("expected editor")
    };
    (job, editor.image().clone())
}

#[test]
fn last_screenshot_holds_no_png_bytes_and_still_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let mut capture = Capture::new(Store::open(dir.path()).unwrap()).unwrap();
    let fake = Fake::default();
    assert!(capture.last_screenshot().is_none());
    screen(&mut capture, &fake).unwrap();
    let shot = capture.last_screenshot().unwrap().to_owned();
    let image = solid(100, 100, 2.0, [40, 80, 120, 255]);
    assert_eq!(fs::read(&shot).unwrap(), image.png().unwrap());
    assert_eq!(edit(&mut capture, &fake).1, image);
    drop(capture);
    assert!(!shot.exists(), "the file goes with the session");
}

#[test]
fn file_output_uses_density_and_never_clobbers_or_copies_after_write_failure() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut capture = Capture::new(store).unwrap();
    let fake = Fake {
        downloads: Some(dir.path().to_owned()),
        ..Fake::default()
    };
    assert!(matches!(
        capture.run(Command::Edit, &fake),
        Err(Error::NoOriginal)
    ));
    let mut preferences = capture.preferences().clone();
    preferences.destination = Destination::Both;
    preferences.screenshot_folder = Some(dir.path().join("missing"));
    capture.update_preferences(preferences.clone()).unwrap();
    assert!(matches!(screen(&mut capture, &fake), Err(Error::Save(_))));
    assert!(fake.events.borrow().is_empty());
    let (job, original) = edit(&mut capture, &fake);
    assert_eq!(original.size(), (100, 100));
    assert!(matches!(
        capture.save_edit(job, &original, None, &fake),
        Err(Error::Save(_))
    ));
    assert!(capture.is_active(job));
    capture.cancel(job);

    preferences.screenshot_folder = None;
    capture.update_preferences(preferences.clone()).unwrap();
    fake.deny_copy.set(true);
    assert!(matches!(
        screen(&mut capture, &fake).unwrap(),
        Output::Silent
    ));
    let initial = dir.path().join("Screenshot 2026-01-02 at 03.04.05.png");
    let existing = fs::read(&initial).unwrap();
    let png = png::Decoder::new(Cursor::new(&existing))
        .read_info()
        .unwrap();
    assert_eq!(png.info().pixel_dims.unwrap().xppu, 5669);
    assert_eq!(fake.events.borrow().as_slice(), ["png"]);
    preferences.destination = Destination::File;
    capture.update_preferences(preferences.clone()).unwrap();
    screen(&mut capture, &fake).unwrap();
    assert_eq!(fs::read(initial).unwrap(), existing);
    assert!(
        dir.path()
            .join("Screenshot 2026-01-02 at 03.04.05 (1).png")
            .is_file()
    );
    assert_eq!(fake.events.borrow().as_slice(), ["png"]);

    let (job, _) = edit(&mut capture, &fake);
    assert!(matches!(
        capture.run(Command::Area, &fake).unwrap(),
        Start::Busy
    ));
    preferences.screenshots = false;
    capture.update_preferences(preferences.clone()).unwrap();
    assert!(!capture.is_active(job));
    assert!(matches!(
        capture.run(Command::Screen, &fake),
        Err(Error::Off(Command::Screen))
    ));
    preferences.screenshots = true;
    capture.update_preferences(preferences).unwrap();
    assert!(matches!(
        capture.run(Command::Edit, &fake),
        Err(Error::NoOriginal)
    ));
}

fn text_capture(capture: &mut Capture, system: &Fake) -> Job {
    let Start::Freeze(job, sharing, cancellation) = capture.run(Command::Text, system).unwrap()
    else {
        panic!("expected OCR freeze")
    };
    let frozen = capture
        .accept_frozen(job, system.freeze(sharing, &cancellation), system)
        .unwrap();
    let Output::Recognize(active, _, _) = capture
        .select(job, &frozen, Selection::Display(point(0.0, 0.0)))
        .unwrap()
    else {
        panic!("expected OCR task")
    };
    assert_eq!(active, job);
    job
}

fn obs(text: &str, x: f64, y: f64, height: f64) -> Observation {
    Observation {
        text: text.into(),
        bounds: rect(x, y, 0.1, height),
    }
}

#[test]
fn recognition_sorts_observations_and_hints_with_source_order() {
    let lines = vec![
        obs("  right ", 0.5, 0.08, 0.07),
        obs(" left", 0.1, 0.1, 0.08),
        obs("again", 0.2, 0.21, 0.04),
        obs(" ", 0.1, 0.3, 0.05),
        obs("again", 0.2, 0.37, 0.04),
    ];
    assert_eq!(order_text(lines), "left right\nagain\n\nagain");
    let preferred = ["en-CA", "pl-PL", "en-US", "zz"].map(str::to_owned);
    let supported = ["en-US", "en-CA", "pl", "ja-JP"].map(str::to_owned);
    assert_eq!(preferred_languages(&preferred, &supported), ["en-US", "pl"]);
}

#[test]
fn ocr_failure_cancel_and_success_preserve_last_original() {
    let dir = tempfile::tempdir().unwrap();
    let mut capture = Capture::new(Store::open(dir.path()).unwrap()).unwrap();
    let fake = Fake::default();
    screen(&mut capture, &fake).unwrap();
    let Start::Freeze(job, _, _) = capture.run(Command::Text, &fake).unwrap() else {
        panic!("expected OCR freeze")
    };
    assert!(matches!(
        capture.accept_frozen(job, Err(Error::Permission), &fake),
        Err(Error::Permission)
    ));
    assert_eq!(fake.events.borrow().as_slice(), ["png", "privacy"]);
    fake.deny_screen.set(true);
    assert!(matches!(
        capture.run(Command::Screen, &fake),
        Err(Error::Permission)
    ));
    assert_eq!(fake.events.borrow().as_slice(), ["png", "privacy"]);
    assert!(matches!(
        capture.run(Command::Text, &fake),
        Err(Error::Permission)
    ));
    assert_eq!(
        fake.events.borrow().as_slice(),
        ["png", "privacy", "privacy"]
    );
    fake.deny_screen.set(false);

    let Start::Freeze(job, sharing, cancellation) = capture.run(Command::Area, &fake).unwrap()
    else {
        panic!("expected selector")
    };
    let frozen = capture
        .accept_frozen(job, fake.freeze(sharing, &cancellation), &fake)
        .unwrap();
    assert!(matches!(
        capture.select(job, &frozen, Selection::Cancel),
        Ok(Output::Silent)
    ));
    for (result, message) in [
        (
            Err(Error::Recognize),
            "Could not read text from the selection.",
        ),
        (Ok(vec![]), "No text found in the selected area."),
    ] {
        let job = text_capture(&mut capture, &fake);
        assert!(matches!(
            capture.run(Command::Edit, &fake).unwrap(),
            Start::Busy
        ));
        assert_eq!(
            capture
                .finish_text(job, result, &fake)
                .unwrap_err()
                .to_string(),
            message
        );
    }
    fake.deny_copy.set(true);
    let job = text_capture(&mut capture, &fake);
    assert!(matches!(
        capture.finish_text(job, Ok(vec![obs("first", 0.1, 0.1, 0.1)]), &fake),
        Err(Error::Clipboard)
    ));
    fake.deny_copy.set(false);
    let job = text_capture(&mut capture, &fake);
    let output = capture
        .finish_text(
            job,
            Ok(vec![
                obs("first", 0.1, 0.1, 0.1),
                obs("next", 0.1, 0.5, 0.1),
            ]),
            &fake,
        )
        .unwrap();
    assert!(matches!(output, Output::Notice(Notice::Text(ref first)) if first == "first"));
    assert_eq!(
        fake.events.borrow().as_slice(),
        ["png", "privacy", "privacy", "first\n\nnext"]
    );
    let (_, original) = edit(&mut capture, &fake);
    assert_eq!(original.rgba()[..4], [40, 80, 120, 255]);
}

#[test]
fn sampler_ignores_stale_results_and_records_only_successful_picks() {
    let dir = tempfile::tempdir().unwrap();
    let mut capture = Capture::new(Store::open(dir.path()).unwrap()).unwrap();
    let fake = Fake::default();
    let mut settings = capture.preferences().clone();
    assert!(matches!(
        capture.run(Command::PickColor, &fake),
        Err(Error::Off(Command::PickColor))
    ));
    settings.color_picker = true;
    capture.update_preferences(settings.clone()).unwrap();
    let Start::Sample(job) = capture.run(Command::PickColor, &fake).unwrap() else {
        panic!("expected sampler")
    };
    assert!(matches!(
        capture.run(Command::PickColor, &fake).unwrap(),
        Start::Busy
    ));
    assert!(matches!(
        capture.finish_color(job, Ok(None), &fake).unwrap(),
        Output::Silent
    ));
    assert!(capture.store().recent_colors().unwrap().is_empty());
    let colors = [
        "#081018", "#123456", "#226688", "#885522", "#444444", "#12A4EF",
    ]
    .map(|value| Color::from_hex(value).unwrap());
    for color in colors {
        let Start::Sample(job) = capture.run(Command::PickColor, &fake).unwrap() else {
            panic!("expected sampler")
        };
        capture.finish_color(job, Ok(Some(color)), &fake).unwrap();
    }
    let latest = colors[5];
    assert_eq!(
        capture.store().recent_colors().unwrap(),
        colors[1..].iter().rev().copied().collect::<Vec<_>>()
    );
    assert_eq!(latest.format(ColorFormat::Rgb), "rgb(18, 164, 239)");
    assert_eq!(
        latest.format(ColorFormat::Hsl),
        "hsl(200.4deg, 87.4%, 50.4%)"
    );
    assert_eq!(
        latest.format(ColorFormat::SwiftUi),
        "Color(red: 0.071, green: 0.643, blue: 0.937)"
    );

    let near_white = Color::from_srgb([1.0, 1.0, f64::from_bits(1.0_f64.to_bits() - 1)]).unwrap();
    assert_eq!(near_white.format(ColorFormat::Hsl), "hsl(0deg, 0%, 100%)");

    let repeat = colors[3];
    let Start::Sample(job) = capture.run(Command::PickColor, &fake).unwrap() else {
        panic!("expected sampler")
    };
    capture.finish_color(job, Ok(Some(repeat)), &fake).unwrap();
    let history = capture.store().recent_colors().unwrap();
    assert_eq!(history.first(), Some(&repeat));
    assert_eq!(history.len(), 5);
    settings.color_format = ColorFormat::Hsl;
    capture.update_preferences(settings.clone()).unwrap();
    capture.copy_recent(latest, &fake).unwrap();
    assert_eq!(capture.store().recent_colors().unwrap(), history);

    let Start::Sample(job) = capture.run(Command::PickColor, &fake).unwrap() else {
        panic!("expected sampler")
    };
    fake.deny_copy.set(true);
    assert!(matches!(
        capture.finish_color(job, Ok(Some(colors[0])), &fake),
        Err(Error::Clipboard)
    ));
    assert_eq!(capture.store().recent_colors().unwrap(), history);
    let Start::Sample(job) = capture.run(Command::PickColor, &fake).unwrap() else {
        panic!("expected sampler")
    };
    settings.color_picker = false;
    capture.update_preferences(settings).unwrap();
    assert!(matches!(
        capture.finish_color(job, Ok(Some(latest)), &fake),
        Err(Error::Inactive)
    ));
}

#[test]
fn disabling_screenshots_cancels_the_worker_and_rejects_late_results() {
    let dir = tempfile::tempdir().unwrap();
    let mut capture = Capture::new(Store::open(dir.path()).unwrap()).unwrap();
    let fake = Fake::default();
    let mut settings = capture.preferences().clone();
    settings.show_own_windows = false;
    capture.update_preferences(settings.clone()).unwrap();
    let Start::Screen(job, WindowSharing::Hide, cancellation) =
        capture.run(Command::Screen, &fake).unwrap()
    else {
        panic!("expected direct capture");
    };
    assert!(!cancellation.is_cancelled());
    settings.screenshots = false;
    capture.update_preferences(settings).unwrap();
    assert!(cancellation.is_cancelled());
    assert!(matches!(
        capture.finish_screen(job, Ok(solid(40, 40, 1.0, [0; 4]))),
        Err(Error::Inactive)
    ));
    assert!(fake.events.borrow().is_empty());
}

#[test]
fn a_late_png_cannot_publish_after_screenshots_are_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let mut capture = Capture::new(Store::open(dir.path()).unwrap()).unwrap();
    let fake = Fake::default();
    let Start::Screen(job, sharing, cancellation) = capture.run(Command::Screen, &fake).unwrap()
    else {
        panic!("expected direct capture");
    };
    let Output::Encode(active, image) = capture
        .finish_screen(job, fake.screen(sharing, &cancellation))
        .unwrap()
    else {
        panic!("expected PNG encoding");
    };
    assert!(fake.events.borrow().is_empty());
    assert!(matches!(
        capture.run(Command::Screen, &fake),
        Ok(Start::Busy)
    ));
    let mut settings = capture.preferences().clone();
    settings.screenshots = false;
    capture.update_preferences(settings.clone()).unwrap();
    settings.screenshots = true;
    capture.update_preferences(settings).unwrap();
    assert!(matches!(
        capture.finish_still(active, image.png().map(|png| (image, png)), &fake),
        Err(Error::Inactive)
    ));
    assert!(fake.events.borrow().is_empty());
    assert!(matches!(
        capture.run(Command::Edit, &fake),
        Err(Error::NoOriginal)
    ));
}

#[test]
fn edit_after_capture_retains_original_without_writing_until_export() {
    let dir = tempfile::tempdir().unwrap();
    let mut capture = Capture::new(Store::open(dir.path()).unwrap()).unwrap();
    let mut preferences = capture.preferences().clone();
    preferences.edit_after_capture = true;
    capture.update_preferences(preferences).unwrap();
    let fake = Fake::default();
    let Output::Edit(job, editor) = screen(&mut capture, &fake).unwrap() else {
        panic!("edit after capture opens the editor")
    };
    assert!(
        fake.events.borrow().is_empty(),
        "opening the editor must not publish the still"
    );
    capture.cancel(job);
    let (_, original) = edit(&mut capture, &fake);
    assert_eq!(
        original,
        *editor.image(),
        "manual editing reopens the same original"
    );
}

#[test]
fn recording_preferences_enable_the_record_commands_and_survive_restart() {
    use islandcast_core::capture::{Codec, Container};

    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path()).unwrap();
    let mut preferences = store.preferences().unwrap();
    assert!(store.search("record").unwrap().is_empty());
    assert!(preferences.recording.system_audio);
    assert!(!preferences.recording.microphone);

    preferences.recording.enabled = true;
    preferences.recording.system_audio = false;
    preferences.recording.microphone = true;
    preferences.recording.codec = Codec::Hevc;
    preferences.recording.container = Container::Mp4;
    preferences.recording.folder = Some(folder.path().join("Movies"));
    store.save_preferences(&preferences).unwrap();
    drop(store);

    let store = Store::open(folder.path()).unwrap();
    assert_eq!(store.preferences().unwrap(), preferences);
    assert_eq!(
        store.search("record").unwrap(),
        [
            Command::RecordArea,
            Command::RecordWindow,
            Command::RecordScreen,
        ]
    );
}
