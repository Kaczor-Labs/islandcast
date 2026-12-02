// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5, Tests/FuzzTests.swift. AGPL-3.0-or-later.
//
// Changed in the port: the cases that read Han or kana need the system's ICU, which this crate
// does not link; they run in the `app` crate's tests, where the transform is installed.

//! The root-search scorer and comparator, so a ranking change is caught here.

use std::collections::HashSet;

use super::naming::{self, SearchProfile, Sources};
use super::order::{self, CategoryQuery, Query, Signals};
use super::ranking::{self, LauncherUsage, LauncherVisit};
use super::search_text::{Outcome, SearchSensitivity, SearchText, match_in};
use super::suggestions::{self, Traits};
use crate::fuzzy;

fn outcome(query: &str, target: &str) -> Option<Outcome> {
    match_in(
        &SearchText::transliterated(query),
        &SearchText::transliterated(target),
    )
}

fn score(query: &str, target: &str) -> Option<i64> {
    match outcome(query, target)? {
        Outcome::Scored { score, .. } => Some(score),
        Outcome::Exact => None,
    }
}

#[test]
fn scorer() {
    let pinned = [
        ("s", "Safari", 4),
        ("s", "Clipboard History", 2),
        ("sa", "Safari", 6),
        ("sa", "Slack", 5),
        ("vsc", "Visual Studio Code", 8),
        ("gc", "Google Chrome", 6),
        ("ss", "System Settings", 6),
        ("settings", "System Settings", 17),
        ("settings", "Tinycast Settings", 17),
        ("sett", "System Settings", 9),
        ("chrome", "Google Chrome", 13),
        ("chrome", "Chrome Remote Desktop", 14),
        ("olu", "Set Volume", 6),
        ("code", "Xcode", 8),
        ("code", "Visual Studio Code", 9),
        ("sfr", "Safari", 6),
        ("notes", "Search Notes", 11),
        ("google chrome", "Google-Chrome", 28),
        ("vs code", "Visual Studio Code", 16),
    ];
    for (query, target, expected) in pinned {
        assert_eq!(
            score(query, target),
            Some(expected),
            "'{query}' on {target}"
        );
    }
    assert_eq!(outcome("brew", "Brew"), Some(Outcome::Exact));
    assert_eq!(outcome("xyz", "Safari"), None);
    assert_eq!(outcome("safarix", "Safari"), None);
    assert_eq!(outcome("", "Safari"), None);
    assert_eq!(
        outcome("vs-code", "vscode"),
        Some(Outcome::Scored {
            score: 14,
            skipped: 1
        }),
        "a query separator with nothing to land on is skipped"
    );
    assert_eq!(
        outcome("a--", "a---"),
        Some(Outcome::Scored {
            score: 8,
            skipped: 0
        }),
        "matched separators never push a row past the name"
    );
    assert_eq!(
        score("p", "TablePlus"),
        Some(3),
        "a camelCase hump starts a word"
    );
    assert_eq!(
        score("p", "1Password"),
        Some(3),
        "as does a letter after a digit"
    );
    assert_eq!(
        score("e", "HTMLEditor"),
        Some(3),
        "and an acronym's last capital"
    );
    assert_eq!(
        score("l", "HTMLEditor"),
        Some(2),
        "never the capital before it"
    );
    assert_eq!(
        SearchText::transliterated("Search")
            .joined(&SearchText::transliterated("OrbStack"))
            .humps(),
        [10],
        "and survives a join"
    );
    assert_eq!(
        score("s", "CaféStack"),
        Some(2),
        "but not in a name the fold can shift"
    );
}

fn passes(query: &str, target: &str, sensitivity: SearchSensitivity) -> bool {
    outcome(query, target).is_some_and(|outcome| {
        sensitivity.accepts(outcome, SearchText::transliterated(query).units().len())
    })
}

#[test]
fn sensitivity() {
    use SearchSensitivity::{High, Low, Medium};
    assert!(
        !passes("olu", "Set Volume", High),
        "High turns away letter soup"
    );
    assert!(passes("olu", "Set Volume", Medium));
    assert!(
        !passes("code", "Xcode", High),
        "High turns away a mid-word hit"
    );
    assert!(passes("code", "Xcode", Medium));
    assert!(passes(
        "pec",
        "Accessibility Inspector",
        SearchSensitivity::default()
    ));
    assert!(
        passes("vsc", "Visual Studio Code", High),
        "High still finds initials"
    );
    assert!(passes("chrome", "Google Chrome", High));
    assert!(passes("stack", "OrbStack", High));
    assert!(passes("password", "1Password", High));
    assert!(passes("edit", "BBEdit", High));
    assert!(
        !passes("s", "Clipboard History", Medium),
        "one letter must start a word"
    );
    assert!(passes("s", "Clipboard History", Low));
    assert!(
        High.accepts(Outcome::Exact, 99),
        "an exact hit passes every level"
    );
    assert!(passes("sfr", "Safari", Low));
}

fn latin(raw: &str) -> String {
    SearchText::transliterated(raw).string()
}

#[test]
fn transliteration() {
    assert_eq!(outcome("微信", "微信"), Some(Outcome::Exact));
    assert_eq!(
        latin("Телеграм"),
        "telegram",
        "Cyrillic reads the way users type it"
    );
    assert_eq!(latin("Café Noir"), "cafe noir");
    assert_eq!(latin("ｃａｆｅ"), "cafe");
    assert_eq!(latin("Visual Studio Code"), "visual studio code");
    assert_eq!(
        latin("\u{200E}Safari"),
        "safari",
        "invisible format scalars never reach the scorer"
    );
}

fn profile(
    name: &str,
    alternates: &[&str],
    subtitle: Option<&str>,
    keywords: &[&str],
) -> SearchProfile {
    let owned = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
    naming::profile(&Sources {
        name: name.to_owned(),
        alternate_titles: owned(alternates),
        subtitle: subtitle.map(str::to_owned),
        keywords: owned(keywords),
    })
}

#[test]
fn naming_rules() {
    let strings = |texts: &[SearchText]| texts.iter().map(SearchText::string).collect::<Vec<_>>();
    let settings = profile(
        "System Settings",
        &["System Settings", "系统设置"],
        None,
        &["ALTERNATE_NAME_1", "System Settings", "Preferences"],
    );
    assert_eq!(strings(&settings.alternate_titles), ["系统设置"]);
    assert_eq!(strings(&settings.keywords), ["preferences"]);
    let command = profile("Search", &[], Some("Brew"), &[]);
    assert_eq!(
        command.subtitle.as_ref().map(SearchText::string).as_deref(),
        Some("brew")
    );
    assert_eq!(strings(&command.keywords), ["search brew", "brew search"]);
    assert_eq!(profile("Zed", &[], Some("zed"), &[]).subtitle, None);
    assert!(
        SearchProfile::default().title.is_empty(),
        "an unbuilt entry matches nothing"
    );
}

#[derive(Clone, Default)]
struct Item {
    name: &'static str,
    alternates: Vec<&'static str>,
    subtitle: Option<&'static str>,
    keywords: Vec<&'static str>,
    alias: Option<&'static str>,
    frecency: f64,
    /// Most recent last, as the store keeps them.
    terms: Vec<String>,
    priority: i32,
    boosted: Vec<&'static str>,
}

fn item(name: &'static str) -> Item {
    Item {
        name,
        frecency: 1.0,
        priority: 3,
        ..Item::default()
    }
}

impl Item {
    fn alternates(mut self, alternates: &[&'static str]) -> Self {
        self.alternates = alternates.to_vec();
        self
    }

    fn subtitle(mut self, subtitle: &'static str) -> Self {
        self.subtitle = Some(subtitle);
        self
    }

    fn keywords(mut self, keywords: &[&'static str]) -> Self {
        self.keywords = keywords.to_vec();
        self
    }

    fn alias(mut self, alias: &'static str) -> Self {
        self.alias = Some(alias);
        self
    }

    fn frecency(mut self, frecency: f64) -> Self {
        self.frecency = frecency;
        self
    }

    fn terms(mut self, terms: &[&str]) -> Self {
        self.terms = terms.iter().map(|&term| term.to_owned()).collect();
        self
    }

    fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    fn boosted(mut self, boosted: &[&'static str]) -> Self {
        self.boosted = boosted.to_vec();
        self
    }

    fn profile(&self) -> SearchProfile {
        profile(self.name, &self.alternates, self.subtitle, &self.keywords)
    }

    fn signals(&self) -> Signals {
        Signals {
            alias: self.alias.map(SearchText::folded),
            usage: LauncherUsage {
                frecency: self.frecency,
                search_terms: self.terms.clone(),
            },
            priority: self.priority,
            title: self.name.to_owned(),
            boosted_terms: self.boosted.iter().map(|&term| term.to_owned()).collect(),
        }
    }
}

fn rank_at(query: &str, items: &[Item], sensitivity: SearchSensitivity) -> Vec<&'static str> {
    let items: Vec<&Item> = items.iter().collect();
    order::ranked(
        &items,
        &Query::new(query),
        sensitivity,
        200,
        Item::profile,
        Item::signals,
    )
    .into_iter()
    .map(|item| item.name)
    .collect()
}

fn rank(query: &str, items: &[Item]) -> Vec<&'static str> {
    rank_at(query, items, SearchSensitivity::High)
}

fn first(query: &str, items: &[Item]) -> Option<&'static str> {
    rank(query, items).first().copied()
}

#[test]
fn comparator() {
    assert_eq!(
        first("fig", &[item("Fig"), item("Figma").alias("fig")]),
        Some("Figma"),
        "an exact alias beats an exact title"
    );
    assert_eq!(
        first(
            "chat",
            &[item("ChatGPT"), item("AI Chat").boosted(&["ai", "chat"])]
        ),
        Some("AI Chat"),
        "a boosted term beats a stronger alignment"
    );
    assert_eq!(
        first(
            "chat",
            &[
                item("ChatGPT").frecency(300.0),
                item("AI Chat").frecency(101.0).boosted(&["chat"])
            ]
        ),
        Some("ChatGPT"),
        "until the other entry is the one the user opens more"
    );
    assert_eq!(
        first(
            "notes",
            &[
                item("Search Notes").frecency(900.0).terms(&["notes"]),
                item("Notes")
            ]
        ),
        Some("Notes"),
        "past three letters an exact title beats any habit"
    );
    assert_eq!(
        first(
            "not",
            &[item("Not"), item("Notes").frecency(200.0).terms(&["not"])]
        ),
        Some("Notes"),
        "at three letters an exact search term beats an exact title"
    );
    assert_eq!(
        first(
            "sa",
            &[item("Safari"), item("Slack").frecency(150.0).terms(&["sa"])]
        ),
        Some("Slack"),
        "an exact search term beats a stronger alignment"
    );
    assert_eq!(
        first("brew", &[item("Brewer"), item("Search").subtitle("Brew")]),
        Some("Search"),
        "an exact subtitle lists an extension's commands first"
    );
    assert_eq!(
        first("sp", &[item("Spotify"), item("Arc").alias("spaces")]),
        Some("Arc"),
        "an alias prefix beats a stronger alignment"
    );
    let appearance = item("Toggle System Appearance").alias("toggle light / dark");
    assert_eq!(
        rank("dark", &[item("Safari"), appearance.clone()]),
        ["Toggle System Appearance"],
        "a later word of an alias finds its entry"
    );
    assert_eq!(
        rank("dark", &[appearance, item("Darkroom")]),
        ["Darkroom", "Toggle System Appearance"],
        "ranked by its score, so a title prefix still wins"
    );
    assert!(
        rank("term", &[item("Ghostty").alias("myterm")]).is_empty(),
        "a mid-word alias hit stays under the sensitivity"
    );
    assert_eq!(
        first(
            "s",
            &[
                item("Slack").frecency(400.0),
                item("Safari").frecency(101.0).terms(&["safari"])
            ]
        ),
        Some("Safari"),
        "a term the query prefixes reaches back to shorter queries"
    );
    let fantastical = item("Fantastical")
        .keywords(&["calendar"])
        .frecency(150.0)
        .terms(&["cal"]);
    assert_eq!(
        first("cale", &[item("Calendar"), fantastical.clone()]),
        Some("Fantastical"),
        "a term a longer query runs past still counts, three letters or more"
    );
    assert_eq!(
        first("cale", &[item("Calendar"), fantastical.terms(&["ca"])]),
        Some("Calendar"),
        "but not from two"
    );
    assert_eq!(
        first(
            "chrome",
            &[
                item("Google Chrome").frecency(800.0),
                item("Chrome Remote Desktop")
            ]
        ),
        Some("Chrome Remote Desktop"),
        "the stronger alignment wins before usage"
    );
    assert_eq!(
        first("s", &[item("Safari"), item("Slack").frecency(200.0)]),
        Some("Slack"),
        "frecency breaks an equal alignment"
    );
    assert_eq!(
        first("ma", &[item("Search").subtitle("Maps"), item("Maps")]),
        Some("Maps"),
        "a title hit beats the same score on a subtitle"
    );
    assert_eq!(
        first("ap", &[item("AirPort Utility"), item("App Store")]),
        Some("App Store"),
        "a title the query starts beats the same score skipping to a later word"
    );
    assert_eq!(
        first(
            "dev",
            &[
                item("Desk View").priority(4),
                item("Device Hub").priority(1)
            ]
        ),
        Some("Device Hub"),
        "ahead of kind priority"
    );
    assert_eq!(
        first(
            "ap",
            &[item("App Store"), item("AirPort Utility").frecency(200.0)]
        ),
        Some("AirPort Utility"),
        "but behind frecency"
    );
    assert_eq!(
        first(
            "settings",
            &[
                item("Tinycast Settings").priority(3),
                item("System Settings").priority(4)
            ]
        ),
        Some("System Settings"),
        "an app wins the tie a command ties it on"
    );
    assert_eq!(
        rank("item", &[item("Item 10"), item("Item 2")]),
        ["Item 2", "Item 10"],
        "names compare numerically last"
    );
    assert_eq!(
        rank(
            "ical",
            &[item("Calendar").keywords(&["iCal"]), item("iCal Import")]
        ),
        ["iCal Import", "Calendar"],
        "a keyword finds an entry without ranking it"
    );
    assert_eq!(
        rank(
            "sys",
            &[
                item("Utility").keywords(&["sysadmin"]),
                item("系统设置").alternates(&["System Settings"])
            ]
        ),
        ["系统设置", "Utility"],
        "an alternate title ranks, where a keyword only finds"
    );
    let items = [
        item("Zed"),
        item("Arc").alias("a"),
        item("Maps").frecency(300.0),
        item("Mail").priority(4),
    ];
    let references: Vec<&Item> = items.iter().collect();
    let usage: Vec<&str> = order::by_usage(&references, Item::signals)
        .into_iter()
        .map(|item| item.name)
        .collect();
    assert_eq!(
        usage,
        ["Maps", "Arc", "Mail", "Zed"],
        "the empty list reads frecency, then aliases, then kind, then name"
    );
}

#[test]
fn categories() {
    let names: Vec<fuzzy::Candidate> = [
        "Window Management",
        "Window Command",
        "Window Layouts",
        "Window Layout",
    ]
    .into_iter()
    .map(fuzzy::Candidate::new)
    .collect();
    let matching = |raw: &str| -> Vec<&str> {
        let query = CategoryQuery::new(raw);
        names
            .iter()
            .filter(|name| query.matches(name))
            .map(fuzzy::Candidate::text)
            .collect()
    };
    for query in [
        "win",
        "window",
        "WINDOW",
        "ｗｉｎｄｏｗ",
        "wíndow",
        " \twindow\n",
    ] {
        assert_eq!(matching(query).len(), names.len(), "'{query}'");
    }
    assert_eq!(matching("window man"), ["window management"]);
    assert_eq!(matching("window \t\n man"), ["window management"]);
    assert_eq!(matching("manage"), ["window management"]);
    assert_eq!(matching("window com"), ["window command"]);
    assert_eq!(matching("lay"), ["window layouts", "window layout"]);
    for query in [
        "",
        " \t\n",
        "w",
        "wi",
        "ind",
        "wnd",
        "windowx",
        "window manager",
    ] {
        assert!(
            matching(query).is_empty(),
            "'{query}' expands no categories"
        );
    }
    assert!(CategoryQuery::new("AI").matches(&fuzzy::Candidate::new("AI")));
    assert_eq!(
        CategoryQuery::new(" \nＳＹＳＴＥＭ\tSettings ").name,
        "system settings"
    );
}

const NOW: f64 = 2_000_000_000.0;

/// Synthetic, and dense where names collide. A new complaint is a new case in `dense_index`.
fn index() -> Vec<Item> {
    let apps = [
        "Screen Sharing",
        "Calculator",
        "Xcode",
        "Google Chrome",
        "AirPort Utility",
        "Notes",
        "Телеграм",
        "Café Noir",
    ]
    .into_iter()
    .map(|name| item(name).priority(4));
    apps.chain([
        item("Safari").alternates(&["浏览器"]).priority(4),
        item("Slack").alternates(&["Work Chat"]).priority(4),
        item("System Settings")
            .alternates(&["System Preferences", "Preferences", "Settings"])
            .priority(4),
        item("Calendar").alternates(&["iCal"]).priority(4),
        item("Contacts").alternates(&["Address Book"]).priority(4),
        item("Visual Studio Code").keywords(&["Code"]).priority(4),
        item("Game Center").priority(1),
        item("Sound").priority(1),
        item("Tinycast Settings"),
        item("Calculator History"),
        item("AI Chat").boosted(&["ai", "chat"]),
        item("Search Files"),
        item("Switch Windows"),
        item("Search Notes"),
        item("Show Notes"),
        item("Set Volume"),
        item("Search").subtitle("Brew"),
        item("Upgrade").subtitle("Brew"),
        item("Signature Block").alternates(&["sig"]),
    ])
    .collect()
}

/// One pick, replayed through the shipped store's own arithmetic.
fn picking(name: &str, by: &str, days_ago: f64) -> Vec<Item> {
    let at = NOW - days_ago * 86_400.0;
    let visit = LauncherVisit {
        anchor: ranking::anchor(1.0, at),
        opened_at: at,
        search_terms: if by.is_empty() {
            Vec::new()
        } else {
            vec![ranking::normalize(by)]
        },
    };
    let usage = ranking::usage(Some(&visit), NOW);
    index()
        .into_iter()
        .map(|mut item| {
            if item.name == name {
                item.frecency = usage.frecency;
                item.terms.clone_from(&usage.search_terms);
            }
            item
        })
        .collect()
}

#[test]
fn dense_index() {
    let index = index();
    let cases = [
        (
            "settings",
            "System Settings",
            "Apple's alternate name beats Tinycast Settings",
        ),
        ("sett", "System Settings", "and so does its prefix"),
        (
            "preferences",
            "System Settings",
            "an old name Apple still declares",
        ),
        ("ical", "Calendar", "a vendor's old name for itself"),
        ("address book", "Contacts", "two words long"),
        (
            "work chat",
            "Slack",
            "a renamed bundle, by the name on disk",
        ),
        ("vsc", "Visual Studio Code", "initials of a three-word name"),
        (
            "code",
            "Visual Studio Code",
            "a last word, where Xcode only matches mid-word",
        ),
        ("gc", "Google Chrome", "initials, over a pane sharing them"),
        (
            "calcu",
            "Calculator",
            "an app wins the tie with the command named after it",
        ),
        ("ai", "AI Chat", "a boosted term over an app it ties"),
        ("notes", "Notes", "past three letters, an exact title wins"),
        ("cafe", "Café Noir", "an accent typed without it"),
        ("ｃａｆｅ", "Café Noir", "full-width"),
        ("telegram", "Телеграм", "a Cyrillic name typed in Latin"),
        ("sig", "Signature Block", "a snippet's keyword"),
        ("brew", "Search", "an extension's title lists its commands"),
        (
            "window",
            "Switch Windows",
            "an ordinary command still matches a category prefix",
        ),
    ];
    for (query, expected, why) in cases {
        let ranked = rank(query, &index);
        assert_eq!(ranked.first().copied(), Some(expected), "'{query}': {why}");
    }
    assert!(
        !rank("ll", &index).contains(&"Safari"),
        "an alternate title mints no pinyin"
    );
    assert!(
        !rank("olu", &index).contains(&"Set Volume"),
        "High keeps letter soup out"
    );
    assert_eq!(first("sa", &picking("Slack", "sa", 0.0)), Some("Slack"));
    assert_eq!(first("s", &picking("Slack", "sa", 0.0)), Some("Slack"));
    assert_eq!(
        first("sa", &picking("Slack", "sa", 18.0)),
        Some("Safari"),
        "a stale habit stops steering"
    );
    assert_eq!(
        first("ss", &picking("System Settings", "ss", 0.0)),
        Some("System Settings")
    );
    assert_eq!(
        first("c", &picking("Contacts", "", 0.0)),
        Some("Contacts"),
        "a launch from the empty list is use too"
    );
}

#[derive(Clone, Copy, Default)]
struct Suggested {
    name: &'static str,
    frecency: f64,
    alias: Option<&'static str>,
    hot_key: bool,
    priority: Option<i32>,
    installed_minutes_ago: Option<f64>,
}

fn candidate(name: &'static str) -> Suggested {
    Suggested {
        name,
        frecency: 1.0,
        ..Suggested::default()
    }
}

fn select(candidates: &[Suggested]) -> Vec<&'static str> {
    suggestions::select(candidates, NOW, |candidate| Traits {
        signals: Signals {
            alias: candidate.alias.map(SearchText::folded),
            usage: LauncherUsage {
                frecency: candidate.frecency,
                search_terms: Vec::new(),
            },
            priority: 3,
            title: candidate.name.to_owned(),
            boosted_terms: HashSet::new(),
        },
        installed_at: candidate
            .installed_minutes_ago
            .map(|minutes| NOW - minutes * 60.0),
        has_hot_key: candidate.hot_key,
        priority: candidate.priority,
    })
    .into_iter()
    .map(|candidate| candidate.name)
    .collect()
}

#[test]
fn suggested() {
    let built_in = |name, priority| Suggested {
        priority: Some(priority),
        ..candidate(name)
    };
    let used = |name, frecency| Suggested {
        frecency,
        ..candidate(name)
    };
    let commands = [
        built_in("Search Files", 70),
        built_in("Clipboard History", 80),
        built_in("My Schedule", 60),
        built_in("Search Emoji & Symbols", 50),
        built_in("Create Snippet", 30),
    ];
    assert_eq!(
        select(&commands),
        [
            "Clipboard History",
            "Search Files",
            "My Schedule",
            "Search Emoji & Symbols",
            "Create Snippet"
        ],
        "a new user gets the built-ins, highest priority first"
    );
    let habits = [used("Safari", 40.0), used("Slack", 300.0)];
    assert_eq!(
        select(&[&habits[..], &commands[..]].concat())[..3],
        ["Slack", "Safari", "Clipboard History"],
        "what the user opens comes first, most frecent first"
    );
    let names = [
        "App 1", "App 2", "App 3", "App 4", "App 5", "App 6", "App 7", "App 8",
    ];
    let many: Vec<Suggested> = names
        .into_iter()
        .zip(1..)
        .map(|(name, number)| used(name, 100.0 + f64::from(number)))
        .collect();
    assert_eq!(
        select(&[&many[..], &commands[..]].concat()).len(),
        suggestions::LIMIT
    );
    let bound = Suggested {
        hot_key: true,
        ..used("Slack", 300.0)
    };
    assert!(
        !select(&[&[bound][..], &commands[..]].concat()).contains(&"Slack"),
        "a bound shortcut keeps an entry out"
    );
    let aliased = Suggested {
        alias: Some("cb"),
        ..built_in("Clipboard History", 80)
    };
    assert!(
        select(&[aliased]).is_empty(),
        "the fill skips a built-in the user already aliased"
    );
    let installed = |name, minutes| Suggested {
        installed_minutes_ago: Some(minutes),
        ..candidate(name)
    };
    let fresh = [
        installed("New One", 1.0),
        installed("New Two", 2.0),
        installed("New Three", 3.0),
        installed("Old", 30.0),
    ];
    assert_eq!(
        select(&[&fresh[..], &habits[..]].concat()),
        ["New One", "New Three", "Slack", "Safari"],
        "up to two fresh installs lead, then the user's habits"
    );
}

#[test]
fn shared_fold() {
    let tier = |query: &str, candidate: &str| {
        fuzzy::matching(&fuzzy::Query::new(query), &fuzzy::Candidate::new(candidate))
            .map(|hit| hit.tier)
    };
    assert_eq!(tier("chess", "Chess"), Some(fuzzy::Tier::Exact));
    assert_eq!(tier("che", "Chess"), Some(fuzzy::Tier::Prefix));
    assert_eq!(tier("chr", "Google Chrome"), Some(fuzzy::Tier::WordStart));
    assert_eq!(tier("hes", "Chess"), Some(fuzzy::Tier::Substring));
    assert_eq!(tier("css", "Chess"), Some(fuzzy::Tier::Subsequence));
    assert_eq!(fuzzy::normalized("ｃａｆｅ"), "cafe");
    assert_eq!(
        fuzzy::normalized("I"),
        "i",
        "the fold is locale-independent"
    );
    assert_eq!(fuzzy::normalized("Straße İstanbul"), "strasse istanbul");
}

/// Seeded, so a failure reproduces on the next run instead of vanishing.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % bound as u64).expect("the bound fits")
    }
}

#[test]
fn properties() {
    let names = [
        "Safari",
        "System Settings",
        "Visual Studio Code",
        "Google Chrome",
        "Clipboard History",
        "Search Emoji & Symbols",
        "Tinycast Settings",
        "Activity Monitor",
        "Wi-Fi",
        "Date & Time",
        "Move to Next Display",
        "1Password 7",
        "Set Volume to 25%",
        "微信",
        "Телеграм",
    ];
    let alphabet: Vec<char> = "abcdefghijklmnopqrstuvwxyz -.".chars().collect();
    let mut generator = SplitMix64(0x5EED_1234_ABCD_0001);
    for _ in 0..20_000 {
        let name = names[generator.below(names.len())];
        let length = 1 + generator.below(6);
        let query: String = (0..length)
            .map(|_| alphabet[generator.below(alphabet.len())])
            .collect();
        let first = outcome(&query, name);
        assert_eq!(first, outcome(&query, name), "scoring is deterministic");
        // Extending a query can only narrow what it matches, once it holds a letter to match.
        if first.is_none() && query.chars().any(char::is_alphabetic) {
            assert_eq!(
                outcome(&format!("{query}a"), name),
                None,
                "typing more never widens a match: '{query}' on {name}"
            );
        }
        if let Some(Outcome::Scored { score, .. }) = first {
            let ceiling = 4 + 3 * (i64::try_from(query.len()).expect("a short query") - 1);
            assert!(
                (1..=ceiling).contains(&score),
                "a score stays within its alignment's bounds: '{query}' on {name}"
            );
        }
    }
}

#[test]
fn long_query_ranks_quickly() {
    let names: Vec<&'static str> = (0..200)
        .map(|n| &*Box::leak(format!("Entry ({n})").into_boxed_str()))
        .collect();
    let items: Vec<Item> = names.iter().map(|&name| item(name)).collect();
    let query = "(".repeat(100_000);
    let start = std::time::Instant::now();
    rank(&query, &items);
    assert!(
        start.elapsed() < std::time::Duration::from_millis(50),
        "{:?}",
        start.elapsed()
    );
}
