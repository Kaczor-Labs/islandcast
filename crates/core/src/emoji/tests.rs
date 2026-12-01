// Ported from Tinycast, Tests/EmojiTests.swift and Tests/EmojiSearchTests.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::HashSet;
#[cfg(feature = "storage")]
use std::convert::Infallible;

#[cfg(feature = "storage")]
use super::{Action, Paste, PinMove, Preferences, Store};
use super::{
    Catalog, Category, Columns, Direction, Entry, Filter, Group, Library, Results, SelectionAnchor,
    Tone, Usage, Zoom, move_selection, reconcile_selection, results,
};

fn glyphs(entries: &[&Entry]) -> Vec<&'static str> {
    entries.iter().map(|entry| entry.glyph()).collect()
}

fn tally(glyph: &str, count: i64, last_used: i64) -> Usage {
    Usage {
        glyph: glyph.to_owned(),
        count,
        last_used,
    }
}

fn strings(input: &[&str]) -> Vec<String> {
    input.iter().map(ToString::to_string).collect()
}

fn parse(data: &'static str) -> Catalog {
    Catalog::parse(data, std::iter::empty())
}

#[test]
fn catalog_order_categories_and_tones() {
    let catalog = Catalog::load(&[]);
    let entries = catalog.entries();
    assert!(entries.len() > 1_900);
    let unique: HashSet<_> = entries.iter().map(Entry::glyph).collect();
    assert_eq!(unique.len(), entries.len());
    for category in Category::ALL {
        assert!(
            entries.iter().any(|entry| entry.category() == category),
            "{category:?}"
        );
    }
    assert_eq!(Filter::choices().count(), Category::ALL.len() + 3);
    assert_eq!(Filter::choices().next(), Some(Filter::All));
    assert!(Category::Symbols.is_symbol());
    assert!(!Category::Flags.is_symbol());

    for (glyph, category) in [
        ("€", Category::Currency),
        ("※", Category::CjkSymbols),
        ("⌘", Category::KeysAndTechnical),
    ] {
        assert_eq!(catalog.entry(glyph).unwrap().category(), category);
    }
    assert!(glyphs(&catalog.search("apple", &[])).contains(&""));
    assert!(catalog.entry("🫪").is_some(), "includes Emoji 17.0");
    assert_eq!(catalog.entry("👋").unwrap().name(), "waving hand");
    assert!(catalog.entry("👋").unwrap().supports_tone());
    assert!(glyphs(&catalog.search("hello", &[])).contains(&"👋"));
    assert_eq!(catalog.entry("👋").unwrap().display(Tone::Dark), "👋🏿");
    let victory = catalog.entry("✌️").unwrap();
    assert_eq!(victory.display(Tone::Default), "✌️");
    assert_eq!(victory.display(Tone::Light), "✌🏻");
    let holding_hands = catalog.entry("🧑‍🤝‍🧑").unwrap();
    assert!(!holding_hands.supports_tone());
    assert_eq!(holding_hands.display(Tone::Dark), "🧑‍🤝‍🧑");
}

#[test]
fn localized_fields_merge_after_english() {
    let catalog = Catalog::parse(
        "A|alpha|ob|0|red\nB|beta|ob|0|",
        ["A|rouge,vif\nbad line\nB|bleu", "A|rot"].into_iter(),
    );
    for (query, expected) in [
        ("red", "A"),
        ("rouge", "A"),
        ("vif", "A"),
        ("rot", "A"),
        ("bleu", "B"),
    ] {
        assert_eq!(glyphs(&catalog.search(query, &[]))[0], expected, "{query}");
    }
    let english = Catalog::load(&[]);
    let english_only = Catalog::load(&strings(&["en", "pl"]));
    let native = Catalog::load(&strings(&["fr", "ja", "en"]));
    for (query, glyph) in [
        ("poulet", "🐔"),
        ("gateau", "🎂"),
        ("gâteau d'anniversaire", "🎂"),
        ("allemagne", "🇩🇪"),
        ("ねこ", "🐱"),
        ("ネコ", "🐱"),
        ("寿司", "🍣"),
    ] {
        assert!(
            native
                .search(query, &[])
                .iter()
                .take(3)
                .any(|entry| entry.glyph() == glyph),
            "{query}"
        );
    }
    assert!(glyphs(&native.search("poulet", &[])).contains(&"🍗"));
    for query in [
        "chicken",
        "birthday",
        "party",
        "pray",
        "red heart",
        "hand waving",
        "cat",
    ] {
        let expected = glyphs(&english.search(query, &[]));
        assert_eq!(
            glyphs(&english_only.search(query, &[])),
            expected,
            "{query}"
        );
        assert_eq!(
            native
                .search(query, &[])
                .iter()
                .take(5)
                .map(|entry| entry.glyph())
                .collect::<Vec<_>>(),
            expected.into_iter().take(5).collect::<Vec<_>>(),
            "{query}"
        );
    }

    for (language, query, glyph) in [
        ("de", "hähnchen", "🍗"),
        ("es", "corazón rojo", "❤️"),
        ("ko", "빨간 사과", "🍎"),
        ("pt", "coração vermelho", "❤️"),
        ("ru", "алое сердце", "❤️"),
        ("zh-Hans", "猫", "🐱"),
        ("zh-Hans", "汉堡", "🍔"),
        ("zh-Hans", "cat", "🐱"),
    ] {
        let catalog = Catalog::load(&strings(&[language]));
        assert!(
            catalog
                .search(query, &[])
                .iter()
                .take(3)
                .any(|entry| entry.glyph() == glyph),
            "{language} {query} should find {glyph}"
        );
    }
}

#[test]
fn search_known_names_and_keyword_phrases() {
    let catalog = Catalog::load(&[]);
    for (query, glyph, max_rank) in [
        ("pray", "🙏", 5),
        (":+1:", "👍", 1),
        (":-1:", "👎", 1),
        (":rocket:", "🚀", 1),
        ("hand waving", "👋", 1),
        ("face joy", "😂", 1),
        ("tears joy", "😂", 1),
        ("birthday", "🎂", 1),
        ("party", "🎉", 1),
        ("states united", "🇺🇸", 1),
        ("face screaming in fear", "😱", 1),
        ("leaf fluttering in wind", "🍃", 1),
        ("family: man boy", "👨‍👦", 1),
        ("family: man  girl", "👨‍👧", 1),
        ("couple with heart: woman man", "👩‍❤️‍👨", 1),
    ] {
        let actual = catalog.search(query, &[]);
        assert!(
            actual
                .iter()
                .take(max_rank)
                .any(|entry| entry.glyph() == glyph),
            "{query} ranked {:?}",
            glyphs(&actual.iter().copied().take(5).collect::<Vec<_>>())
        );
    }

    for (query, absent) in [("and waving", "👋"), ("hello missing", "👋"), ("🚀", "🚀")] {
        assert!(
            !glyphs(&catalog.search(query, &[])).contains(&absent),
            "{query}"
        );
    }
    for query in ["", " ", "quuxxyz"] {
        assert!(catalog.search(query, &[]).is_empty(), "{query}");
    }
    assert_eq!(
        catalog.search("  RED\t HEART\n", &[]),
        catalog.search("red heart", &[])
    );
    assert_eq!(
        catalog.search("piñata", &[]),
        catalog.search("ＰＩＮＡＴＡ", &[])
    );
    assert_eq!(
        catalog.search("pin\u{303}ata", &[]),
        catalog.search("piñata", &[])
    );
}

#[test]
fn search_respects_word_boundaries_and_match_tiers() {
    let boundaries = parse("A|zebra|ob|0|red,blue\nB|ladybug bug|ob|0|red");
    assert!(!glyphs(&boundaries.search("db", &[])).contains(&"A"));
    assert_eq!(glyphs(&boundaries.search("red blue", &[])), ["A"]);
    assert!(!glyphs(&boundaries.search("red,blue zebra", &[])).contains(&"A"));
    assert_eq!(glyphs(&boundaries.search("bug red", &[])), ["B"]);

    let ordered = parse("A|zebra|ob|0|red blue\nB|blue red|ob|0|\nC|zebra|ob|0|red,blue");
    assert_eq!(glyphs(&ordered.search("red blue", &[])), ["A", "B", "C"]);
    assert_eq!(glyphs(&ordered.search("blue red", &[]))[0], "B");

    let tiered = parse("A|red balloon|ob|0|\nB|zebra|ob|0|red\nC|redwood|ob|0|\nD|red|ob|0|");
    assert_eq!(
        glyphs(&tiered.search("red", &[tally("B", 2, 1)])),
        ["D", "A", "B", "C"]
    );
}

#[test]
fn usage_breaks_text_ties_by_count_then_recency() {
    let catalog = parse("A|alpha|ob|0|red\nB|beta|ob|0|red,alpha");
    let rank = |usage: &[Usage]| glyphs(&catalog.search("red", usage));
    assert_eq!(rank(&[]), ["A", "B"]);
    assert_eq!(rank(&[tally("B", 1, 200), tally("A", 2, 100)]), ["A", "B"]);
    assert_eq!(rank(&[tally("A", 2, 100), tally("B", 2, 200)]), ["B", "A"]);
    assert_eq!(rank(&[tally("B", 1, 1)]), ["B", "A"]);
    assert_eq!(rank(&[]), ["A", "B"]);
    assert_eq!(
        glyphs(&catalog.search("alpha", &[tally("B", 1, 1)])),
        ["A", "B"]
    );

    let frequent = Catalog::load(&[]);
    assert_eq!(
        glyphs(&frequent.search("pray", &[tally("🙏", 1, 1)]))[0],
        "🙏"
    );
}

#[test]
fn grid_navigation_and_density() {
    use Direction::{Down, Left, Right, Up};
    let lengths = [16, 10, 3];
    for (direction, from, expected) in [
        (Down, 0, Some(8)),
        (Up, 8, Some(0)),
        (Down, 8, Some(16)),
        (Down, 15, Some(23)),
        (Down, 20, Some(25)),
        (Down, 16, Some(24)),
        (Down, 25, Some(27)),
        (Down, 28, None),
        (Up, 26, Some(24)),
        (Up, 28, Some(25)),
        (Up, 3, None),
        (Up, 18, Some(10)),
        (Up, 23, Some(15)),
        (Left, 0, None),
        (Right, 28, None),
        (Left, 16, Some(15)),
        (Right, 15, Some(16)),
    ] {
        assert_eq!(
            move_selection(from, direction, &lengths, Columns::Eight),
            expected,
            "{direction:?} from {from}"
        );
    }
    for direction in [Down, Up] {
        assert_eq!(move_selection(2, direction, &[5], Columns::Eight), None);
    }
    assert_eq!(move_selection(0, Down, &[], Columns::Eight), None);
    assert_eq!(move_selection(0, Left, &[1], Columns::Eight), None);
    assert_eq!(move_selection(0, Right, &[1], Columns::Eight), None);
    assert_eq!(move_selection(0, Down, &[1, 0, 1], Columns::Eight), Some(1));
    assert_eq!(move_selection(2, Down, &[12, 8], Columns::Six), Some(8));
    assert_eq!(move_selection(7, Down, &[20], Columns::Ten), Some(17));

    assert_eq!(Columns::ALL.map(Columns::count), [6, 7, 8, 9, 10]);
    assert_eq!(Columns::default(), Columns::Eight);
    for (columns, command, expected) in [
        (Columns::Six, Zoom::In, Columns::Six),
        (Columns::Ten, Zoom::Out, Columns::Ten),
        (Columns::Eight, Zoom::In, Columns::Seven),
        (Columns::Eight, Zoom::Out, Columns::Nine),
        (Columns::Six, Zoom::ActualSize, Columns::Nine),
        (Columns::Nine, Zoom::ActualSize, Columns::Nine),
    ] {
        assert_eq!(columns.zoom(command, Columns::Nine), expected);
    }
}

#[test]
fn selection_uses_pin_slots_or_tracks_recent_glyphs() {
    let catalog = parse("a|aye|ob|0|\nb|bee|ob|0|\nx|ex|ob|0|\nd|dee|ob|0|\nn|en|ob|0|");
    let [alpha, bravo, selected, delta, newest] =
        ["a", "b", "x", "d", "n"].map(|glyph| catalog.entry(glyph).unwrap());
    assert_eq!(
        reconcile_selection(
            1,
            0,
            &[alpha, bravo, selected, delta],
            &[alpha, selected, delta],
            SelectionAnchor::Slot
        ),
        1
    );
    assert_eq!(
        reconcile_selection(
            2,
            0,
            &[alpha, bravo, selected],
            &[alpha, bravo],
            SelectionAnchor::Slot
        ),
        1
    );
    assert_eq!(
        reconcile_selection(0, 0, &[alpha], &[], SelectionAnchor::Slot),
        0
    );
    let past = &[alpha, bravo, selected, delta];
    assert_eq!(
        reconcile_selection(
            3,
            1,
            past,
            &[selected, alpha, bravo, delta],
            SelectionAnchor::Glyph
        ),
        1
    );
    assert_eq!(
        reconcile_selection(
            6,
            1,
            past,
            &[newest, alpha, bravo, selected, delta],
            SelectionAnchor::Glyph
        ),
        7
    );
    assert_eq!(
        reconcile_selection(4, 1, past, &[alpha, bravo], SelectionAnchor::Glyph),
        2
    );
    assert_eq!(
        reconcile_selection(0, 1, past, &[], SelectionAnchor::Glyph),
        0
    );
}

#[test]
fn browse_and_search_report_picker_states_and_filter_after_the_cap() {
    let catalog = Catalog::load(&[]);
    let library = Library::default();
    let view =
        |catalog, query, filter, library| results(catalog, query, filter, Columns::Six, library);
    assert_eq!(view(None, "", Filter::All, &library), Results::Loading);
    assert_eq!(
        view(Some(&catalog), "quuxxyz", Filter::All, &library),
        Results::Empty
    );
    assert_eq!(
        view(Some(&catalog), "", Filter::Pinned, &library),
        Results::Empty
    );

    let mut usage = vec![tally("uncatalogued", 500, 300)];
    usage.extend(
        catalog
            .entries()
            .iter()
            .take(20)
            .map(|entry| tally(entry.glyph(), 1, 100)),
    );
    let library = Library {
        pins: strings(&["unknown", "👋"]),
        usage,
    };
    let Results::Sections(sections) = view(Some(&catalog), "", Filter::All, &library) else {
        panic!("browse should have sections");
    };
    assert_eq!(sections[0].group, Group::Pinned);
    assert_eq!(glyphs(&sections[0].entries), ["👋"]);
    assert_eq!(sections[1].group, Group::FrequentlyUsed);
    assert_eq!(sections[1].entries.len(), 12);
    assert_eq!(sections[2].start, 13);
    assert!(
        sections
            .iter()
            .skip(2)
            .any(|section| glyphs(&section.entries).contains(&"👋"))
    );

    let Results::Sections(sections) = view(Some(&catalog), "wave", Filter::Pinned, &library) else {
        panic!("waving hand should match");
    };
    assert_eq!(glyphs(&sections[0].entries), ["👋"]);

    let ranked = glyphs(&catalog.search("a", &[]));
    assert_eq!(ranked.len(), 320);
    let outside = catalog
        .entries()
        .iter()
        .find(|entry| entry.name().contains('a') && !ranked.contains(&entry.glyph()))
        .unwrap();
    let pins = Library {
        pins: strings(&[outside.glyph()]),
        usage: vec![],
    };
    assert_eq!(
        view(Some(&catalog), "a", Filter::Pinned, &pins),
        Results::Empty
    );
}

#[cfg(feature = "storage")]
#[test]
fn pins_reopen_in_authored_order_and_reorder_visible_neighbors() {
    let catalog = parse("A|aye|ob|0|\nB|bee|ob|0|\nC|see|ob|0|");
    let directory = tempfile::tempdir().unwrap();
    let mut stored = Store::open(directory.path()).unwrap();
    assert_eq!(stored.library().unwrap(), Library::default());
    stored
        .replace_pins(&strings(&["A", "", "A", "unknown", "B"]))
        .unwrap();
    let b = catalog.entry("B").unwrap();
    let c = catalog.entry("C").unwrap();
    assert!(stored.toggle_pin(c).unwrap());
    assert!(stored.move_pin(&catalog, b, PinMove::Up).unwrap());
    assert!(!stored.move_pin(&catalog, b, PinMove::Up).unwrap());
    assert_eq!(stored.library().unwrap().pins, ["B", "unknown", "A", "C"]);
    assert!(!stored.toggle_pin(c).unwrap());
    let mut reopened = Store::open(directory.path()).unwrap();
    assert_eq!(reopened.library().unwrap().pins, ["B", "unknown", "A"]);

    let imported: Vec<_> = (0..3_010).map(|i| i.to_string()).collect();
    stored.replace_pins(&imported).unwrap();
    assert_eq!(reopened.library().unwrap().pins, imported[..3_000]);
    assert!(stored.toggle_pin(c).unwrap());
    assert_eq!(stored.library().unwrap().pins.len(), 3_001);
    assert_eq!(
        Store::open(directory.path())
            .unwrap()
            .library()
            .unwrap()
            .pins,
        imported[..3_000]
    );
}

#[cfg(feature = "storage")]
#[test]
fn preferences_and_usage_round_trip_and_keep_latest_positive_tally() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    assert_eq!(store.preferences().unwrap(), Preferences::default());
    let preferences = Preferences {
        columns: Columns::Nine,
        tone: Tone::Dark,
    };
    store.set_preferences(preferences).unwrap();

    let mut initial: Vec<_> = (0..300).map(|i| tally(&i.to_string(), 100, i)).collect();
    initial.extend([
        tally("1", 10, 1_000),
        tally("1", 0, 2_000),
        tally("", 1, 3_000),
    ]);
    store.replace_usage(&initial).unwrap();
    let history = store.library().unwrap().usage;
    assert_eq!(history.len(), 300);
    assert_eq!(history[0], tally("1", 10, 1_000));

    let index = parse("A|alpha|ob|0|\n1|one|ob|0|");
    let dispatch = |_, _: &str| Ok::<_, Infallible>(());
    store
        .run(
            index.entry("A"),
            Tone::Default,
            Action::Copy,
            1_001,
            dispatch,
        )
        .unwrap();
    let mut reopened = Store::open(directory.path()).unwrap();
    reopened
        .run(
            index.entry("1"),
            Tone::Default,
            Action::Copy,
            1_001,
            dispatch,
        )
        .unwrap();
    assert_eq!(reopened.preferences().unwrap(), preferences);
    let history = store.library().unwrap().usage;
    assert_eq!(history.len(), 300);
    assert_eq!(history[..2], [tally("1", 11, 1_001), tally("A", 1, 1_001)]);
    assert!(!history.iter().any(|used| used.glyph == "0"));
    reopened.replace_usage(&[]).unwrap();
    assert_eq!(store.library().unwrap().usage, Vec::<Usage>::new());
}

#[cfg(feature = "storage")]
#[test]
fn delivery_records_base_identity_for_all_actions_and_ignores_empty_selection() {
    let catalog = Catalog::load(&[]);
    let mut store = Store::in_memory().unwrap();
    let never = |_: Action, _: &str| -> Result<(), Infallible> {
        panic!("no selection should have no effect")
    };
    assert_eq!(
        store.run(None, Tone::Dark, Action::Paste(Paste::Close), 0, never),
        Ok(None)
    );
    assert_eq!(store.library().unwrap(), Library::default());

    for (clock, action) in [
        Action::Copy,
        Action::Paste(Paste::Close),
        Action::Paste(Paste::KeepOpen),
    ]
    .into_iter()
    .enumerate()
    {
        let failed = store.run(
            catalog.entry("👋"),
            Tone::Dark,
            action,
            i64::try_from(clock).unwrap(),
            |mode, text| {
                assert_eq!(mode, action);
                assert_eq!(text, "👋🏿");
                Err::<(), _>("fake delivery failure")
            },
        );
        assert_eq!(failed, Err("fake delivery failure"));
    }
    assert_eq!(store.library().unwrap().usage, [tally("👋", 3, 2)]);
    assert!(Action::Copy.closes_picker());
    assert!(Action::Paste(Paste::Close).closes_picker());
    assert!(!Action::Paste(Paste::KeepOpen).closes_picker());
    assert_eq!(Paste::Close.delay().as_millis(), 80);
    assert_eq!(Paste::KeepOpen.delay().as_millis(), 50);
}

#[cfg(feature = "storage")]
#[test]
fn bad_database_is_left_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let invalid = directory.path().join("emoji.sqlite3");
    let contents = b"not a database";
    std::fs::write(&invalid, contents).unwrap();
    assert!(Store::open(directory.path()).is_err());
    assert_eq!(std::fs::read(&invalid).unwrap(), contents);
}

#[cfg(feature = "storage")]
#[test]
fn command_shortcut_is_unbound_by_default_and_survives_reopening() {
    use crate::chord::{Chord, Modifiers};

    let folder = tempfile::tempdir().expect("create a local test directory");
    let mut store = Store::open(folder.path()).expect("open a fresh picker database");
    let shortcut = Chord {
        key_code: 14,
        modifiers: Modifiers {
            option: true,
            control: true,
            ..Modifiers::default()
        },
    };
    assert_eq!(store.shortcut().expect("read the initial binding"), None);
    store
        .set_shortcut(Some(shortcut))
        .expect("store the binding");
    drop(store);
    let mut store = Store::open(folder.path()).expect("reopen the picker database");
    assert_eq!(
        store.shortcut().expect("read the saved binding"),
        Some(shortcut)
    );
    store.set_shortcut(None).expect("clear the binding");
    assert_eq!(
        store.shortcut().expect("read after clearing the binding"),
        None
    );
}

/// Timing workloads from Tests/EmojiSearchPerformanceTests.swift. The Rust UI caches grid
/// results until the query or library changes, so this measures uncached catalog search.
#[test]
#[ignore = "diagnostic timings; run with --ignored --nocapture"]
fn measure_catalog_load_and_search_workloads() {
    use std::{hint::black_box, time::Instant};

    let languages = KEYWORD_PACKS_FOR_TIMING.map(str::to_owned);
    let load_start = Instant::now();
    let catalog = Catalog::load(&languages);
    eprintln!("Loaded {:?} in {:?}", languages, load_start.elapsed());
    let workloads = [
        (
            "review",
            &[
                "pray",
                ":+1:",
                "lol",
                "hand waving",
                "waving hand",
                "and waving",
                "dwa",
                "face joy",
                "tears joy",
                "red heart",
            ][..],
            100,
        ),
        (
            "typing",
            &[
                "p",
                "pr",
                "pra",
                "pray",
                "h",
                "ha",
                "han",
                "hand",
                "hand w",
                "hand wa",
                "hand wav",
                "hand wavi",
                "hand wavin",
                "hand waving",
            ][..],
            40,
        ),
    ];
    let mut checksum = 0;
    for (name, queries, rounds) in workloads {
        let start = Instant::now();
        for _ in 0..rounds {
            for query in queries {
                checksum += black_box(catalog.search(black_box(query), &[])).len();
            }
        }
        let searches = rounds * queries.len();
        eprintln!("{name}: {searches} searches in {:?}", start.elapsed());
    }
    assert!(checksum > 0, "the workloads returned matches");
}

const KEYWORD_PACKS_FOR_TIMING: [&str; 2] = ["fr", "ja"];
