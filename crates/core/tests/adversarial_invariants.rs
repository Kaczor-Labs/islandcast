//! Seeded adversarial input for every core parser: no panic, no stack overflow, no path that
//! leaves home when the input stayed under it, and search and calculator latency in budget.

use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path};
use std::time::{Duration, Instant};

use islandcast_core::downloads_extras::inline::{
    Environment, NumberFormat, Rates, Swatch, WeekRules, answer, calculate,
};
use islandcast_core::file_search::{Policy, Preferences, abbreviate, expand, typed_location};
use islandcast_core::fuzzy;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::launcher::order::{CategoryQuery, Query, Signals, ranked};
use islandcast_core::launcher::ranking::LauncherUsage;
use islandcast_core::launcher::search_scopes;
use islandcast_core::launcher::search_text::SearchSensitivity;
use islandcast_core::text_items::placeholders::{
    Arguments, BlankArgument, DateRequest, DynamicValues, Template, TextContext,
};

/// SplitMix64: a fixed seed gives the same cases on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

const FRAGMENTS: &[&str] = &[
    "",
    "0",
    "1",
    "9",
    "-0.0",
    "NaN",
    "nan",
    "inf",
    "-Infinity",
    "1e308",
    "1e-324",
    "9223372036854775807",
    "-9223372036854775808",
    "18446744073709551616",
    "0x",
    "0xFFFFFFFFFFFFFFFFFF",
    "+",
    "-",
    "*",
    "/",
    "^",
    "**",
    "%",
    "!",
    "<<",
    ">>",
    "(",
    ")",
    "[",
    "]",
    ".",
    ",",
    " ",
    "\t",
    "\n",
    "\0",
    "\u{FFFD}",
    "\u{0301}\u{0301}\u{0301}",
    "\u{202E}",
    "\u{200F}",
    "\u{200D}",
    "\u{FEFF}",
    "👩\u{200D}👩\u{200D}👧",
    "🇵🇱",
    "ﷺ",
    "ß",
    "İ",
    "Ⅻ",
    "١٢٣",
    "€",
    "$",
    "usd",
    " to ",
    " in ",
    "km",
    "°C",
    "now",
    "today",
    "tomorrow",
    "UTC",
    "Europe/Warsaw",
    "+14:00",
    "-12:00",
    "1970-01-01",
    "9999-12-31",
    "0000-00-00",
    "T25:61:61",
    "#",
    "#fff",
    "#ffffffff",
    "rgb(",
    "hsl(1e308,",
    "rgba(NaN,NaN,NaN,NaN)",
    "{",
    "}",
    "{clipboard offset=-1}",
    "{clipboard offset=9223372036854775807}",
    "{argument name=\"",
    "{date offset=+2147483647y}",
    "{date offset=-2147483648d format=\"",
    "{cursor}",
    "{uuid | uppercase}",
    "{selection | trim | percent-encode}",
    "|",
    "\"",
    "\\",
    "~",
    "~/",
    "//",
    "..",
    "../",
    "./",
    "/etc/passwd",
    "%2e%2e%2f",
];

fn random_text(rng: &mut Rng) -> String {
    let length = rng.below(48);
    let mut text = String::new();
    for _ in 0..length {
        if rng.below(16) == 0 {
            let bytes: Vec<u8> = (0..rng.below(8)).map(|_| rng.next() as u8).collect();
            text.push_str(&String::from_utf8_lossy(&bytes));
        } else {
            text.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        }
    }
    text
}

fn deep(open: &str, middle: &str, close: &str, depth: usize) -> String {
    format!("{}{middle}{}", open.repeat(depth), close.repeat(depth))
}

/// The fixed pathological inputs plus `count` seeded random ones.
fn corpus(seed: u64, count: usize) -> Vec<String> {
    let mut inputs: Vec<String> = [
        "",
        " ",
        "\0",
        "\0\0\0",
        "NaN",
        "inf",
        "-inf",
        "-0.0",
        "1/0",
        "0/0",
        "-0 * -0",
        "9223372036854775807 + 1",
        "-9223372036854775808 - 1",
        "-9223372036854775808 / -1",
        "9223372036854775807 * 9223372036854775807",
        "2^9223372036854775807",
        "10^-9223372036854775808",
        "1e308 * 1e308",
        "999999999999999999999999999999 days from now",
        "-999999999999999999999 seconds ago",
        "9223372036854775807 to date",
        "@-9223372036854775808",
        "~/////../etc/passwd",
        "~/../../../../etc/passwd",
        "~//etc/passwd",
        "~/./../.ssh",
        "~root/.ssh",
        "/../../../../",
        "\u{202E}gpj.exe",
        "e\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307}\u{0308}",
        "\u{FEFF}\u{200B}\u{200C}\u{200D}",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    inputs.push(
        String::from_utf8_lossy(b"\xff\xfe\xc0\xaf\xed\xa0\x80\xf4\x90\x80\x80").into_owned(),
    );
    inputs.push("\u{0301}".repeat(10_000));
    inputs.push("a".repeat(100_000));
    inputs.push("9".repeat(5_000));
    inputs.push("1+".repeat(5_000) + "1");
    inputs.push("-".repeat(10_000) + "1");
    inputs.push("~/".to_owned() + &"../".repeat(1_000) + "etc/passwd");
    for depth in [64, 1_000, 10_000, 100_000] {
        inputs.push(deep("(", "1", ")", depth));
        inputs.push("(".repeat(depth));
        inputs.push(")".repeat(depth));
        inputs.push(deep("{", "cursor", "}", depth));
    }
    let mut rng = Rng(seed);
    inputs.extend((0..count).map(|_| random_text(&mut rng)));
    inputs
}

/// Runs `parse` on every input and names the first one that panics.
fn survives<T: Debug>(name: &str, inputs: &[String], parse: impl Fn(&str) -> T) {
    for input in inputs {
        if catch_unwind(AssertUnwindSafe(|| parse(input))).is_err() {
            let shown: String = input.chars().take(200).collect();
            panic!("{name} panicked on {shown:?} ({} bytes)", input.len());
        }
    }
}

/// Inputs short enough for the parsers whose cost still grows faster than their input; see
/// https://github.com/Kaczor-Labs/islandcast/issues/148.
fn short(inputs: &[String]) -> Vec<String> {
    inputs
        .iter()
        .filter(|input| input.len() <= 4_096)
        .cloned()
        .collect()
}

fn environment(zone: &str) -> Environment {
    Environment {
        unix_seconds: 1_785_000_000,
        time_zone: zone.to_owned(),
        region: Some("USD".into()),
        twelve_hour_clock: false,
        meridiem: None,
        calendar_names: None,
        week_rules: WeekRules::default(),
        numbers: NumberFormat::default(),
    }
}

fn rates() -> Rates {
    Rates {
        as_of: 1_785_000_000,
        per_base: [
            ("USD", 1.0),
            ("EUR", 0.92),
            ("PLN", 4.0),
            ("BTC", 1.0 / 60000.0),
        ]
        .into_iter()
        .map(|(code, rate)| (code.to_owned(), rate))
        .collect(),
    }
}

#[test]
fn calculator_dates_and_colors_never_panic() {
    let inputs = corpus(0xC0FF_EE00, 250);
    let rates = rates();
    // Every fixed case up to 4 KiB comes before the random ones, so the first 80 keep them all.
    let few = &short(&inputs)[..80];
    for (zone, cases) in [("Pacific/Kiritimati", &inputs[..]), ("Not/AZone", few)] {
        let env = environment(zone);
        survives("calculate", cases, |query| {
            calculate(query, &env, Some(&rates)).map(|card| card.localized(env.numbers))
        });
    }
    let mut extreme = environment("Europe/Warsaw");
    for instant in [i64::MIN, i64::MAX] {
        extreme.unix_seconds = instant;
        survives("calculate at extreme instant", few, |query| {
            answer(query, &extreme, None)
        });
    }
    survives("Swatch::parse", &inputs, Swatch::parse);
    survives("Rates::from_feeds", &inputs, |feed| {
        Rates::from_feeds(feed.as_bytes(), Some(feed.as_bytes()), 0)
    });
}

#[test]
fn search_text_never_panics() {
    let inputs = corpus(0x5EA2_C400, 200);
    let mut rng = Rng(7);
    let short = short(&inputs);
    let mut fuzzed = short.clone();
    fuzzed.push("\u{0301}".repeat(5_000));
    survives("fuzzy", &fuzzed, |text| {
        let other = &fuzzed[rng_index(text, fuzzed.len())];
        let query = fuzzy::Query::new(text);
        let candidate = fuzzy::Candidate::new(other);
        let word_starts = text
            .char_indices()
            .map(|(index, _)| index)
            .take(64)
            .chain([text.len()])
            .filter(|&index| fuzzy::is_word_start(text, index))
            .count();
        (
            fuzzy::matching(&query, &candidate),
            fuzzy::score(&query, other),
            fuzzy::fold(text),
            fuzzy::normalized(text),
            word_starts,
        )
    });
    survives("launcher query", &inputs, |text| {
        (Query::new(text), CategoryQuery::new(text).name)
    });
    let names: Vec<&String> = (0..10).map(|_| &short[rng.below(short.len())]).collect();
    let entries = index(names.iter().map(|name| name.as_str()));
    survives("launcher ranking", &short[..60], |text| {
        rank(&entries, text).len()
    });
}

fn rng_index(text: &str, bound: usize) -> usize {
    Rng(text.len() as u64).below(bound)
}

struct Clock;

impl DynamicValues for Clock {
    fn format_date(&self, request: &DateRequest) -> String {
        format!("{request:?}")
    }

    fn uuid(&self) -> String {
        "00000000-0000-4000-8000-000000000000".into()
    }
}

#[test]
fn placeholders_never_panic() {
    let inputs = short(&corpus(0x7E47_1735, 500));
    let history: Vec<String> = inputs.iter().take(30).cloned().collect();
    survives("quicklink template", &inputs, |source| {
        let template = Template::quicklink(source);
        let mut arguments = Arguments::new();
        for (position, field) in template.arguments().into_iter().enumerate() {
            arguments.insert(field.name, inputs[position % inputs.len()].clone());
        }
        let context = TextContext::new(Some(source.to_owned()), &history, source.to_owned());
        (
            template.reads_selection(),
            template.expand(&context, &arguments, BlankArgument::UseDefault, &Clock),
            template.expand(&context, &Arguments::new(), BlankArgument::Keep, &Clock),
        )
    });
}

/// True when `path` is `home` or below it, read lexically.
fn under(path: &Path, home: &Path) -> bool {
    path.starts_with(home)
}

fn climbs(tail: &str) -> bool {
    Path::new(tail)
        .components()
        .any(|component| component == Component::ParentDir)
}

#[test]
fn tilde_paths_stay_home_unless_they_climb() {
    let directory = tempfile::tempdir().expect("temp dir");
    let home = directory.path().join("home");
    std::fs::create_dir_all(home.join("etc")).expect("home tree");
    std::fs::write(home.join("etc/passwd"), "").expect("home file");
    let home = home.canonicalize().expect("canonical home");
    let home_text = home.to_str().expect("UTF-8 temp dir");
    let mut inputs = corpus(0x7117_DE00, 1_000);
    let tilded: Vec<String> = inputs.iter().map(|input| format!("~/{input}")).collect();
    inputs.extend(tilded);
    inputs.extend(
        [
            "~//etc/passwd",
            "~/////etc/passwd",
            "~/////../etc/passwd",
            "~/.//./etc",
            "~///",
        ]
        .map(str::to_owned),
    );
    let checked = std::cell::Cell::new(0);
    survives("tilde expansion", &inputs, |input| {
        let expanded = expand(input, &home);
        let scope = search_scopes::expand(input, Some(home_text));
        let located = typed_location(input, &home);
        if let Some(tail) = input.strip_prefix("~/")
            && !climbs(tail)
        {
            checked.set(checked.get() + 1);
            assert!(
                under(&expanded, &home),
                "{input:?} expanded to {expanded:?}"
            );
            assert!(
                under(Path::new(&scope), &home),
                "{input:?} scoped to {scope:?}"
            );
            if let Some((path, _)) = &located {
                assert!(under(path, &home), "{input:?} located {path:?}");
            }
        }
        let mut preferences = Preferences::default();
        preferences.add_scope(Path::new(input), &home);
        preferences.add_ignore(input);
        let policy = Policy::new(&preferences, home.clone());
        (
            abbreviate(&expanded, &home),
            policy.prior(&expanded),
            search_scopes::abbreviate(input, Some(home_text)),
        )
    });
    let checked = checked.get();
    assert!(
        checked > 100,
        "only {checked} home-relative inputs were checked"
    );
}

fn index<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<Entry> {
    names
        .into_iter()
        .enumerate()
        .map(|(position, name)| {
            let mut entry = Entry::new(format!("id.{position}"), name, Kind::Application);
            entry.keywords = vec![format!("keyword{position}")];
            entry.build_search_profile();
            entry
        })
        .collect()
}

fn rank(entries: &[Entry], text: &str) -> Vec<usize> {
    let all: Vec<usize> = (0..entries.len()).collect();
    ranked(
        &all,
        &Query::new(text),
        SearchSensitivity::Medium,
        50,
        |position| &entries[position].search,
        |position| Signals {
            alias: None,
            usage: LauncherUsage::unused(),
            priority: 0,
            title: entries[position].name.clone(),
            boosted_terms: Default::default(),
        },
    )
}

/// Fastest of `passes` timings of `work`: preemption on a busy runner only ever adds time, so
/// the minimum is the steadiest estimate of the code's own cost.
fn fastest(passes: usize, mut work: impl FnMut()) -> Duration {
    (0..passes)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .min()
        .expect("at least one pass")
}

/// Debug builds run several times slower than the shipped release build.
const BUDGET_SCALE: u32 = if cfg!(debug_assertions) { 25 } else { 1 };

#[test]
fn search_and_calculator_stay_within_latency_budget() {
    let words = [
        "Safari", "Mail", "Notes", "Terminal", "Xcode", "Finder", "Photos", "Music", "Calendar",
        "Preview", "Studio", "Code", "Pro", "Editor", "Viewer", "Manager", "Hub", "Lite",
    ];
    let mut rng = Rng(2_000);
    let names: Vec<String> = (0..2_000)
        .map(|position| {
            let first = words[rng.below(words.len())];
            let second = words[rng.below(words.len())];
            format!("{first} {second} {position}")
        })
        .collect();
    let entries = index(names.iter().map(String::as_str));
    let queries: Vec<String> = (0..25)
        .map(|_| {
            let word = words[rng.below(words.len())];
            word[..1 + rng.below(word.len())].to_lowercase()
        })
        .collect();
    let search = fastest(3, || {
        for query in &queries {
            assert!(rank(&entries, query).len() <= 50);
        }
    }) / queries.len() as u32;
    assert!(
        search < Duration::from_millis(4) * BUDGET_SCALE,
        "search over 2,000 entries took {search:?} per query"
    );

    let env = environment("Europe/Warsaw");
    let rates = rates();
    let operators = ["+", "-", "*", "/", "^", " mod "];
    let sums: Vec<String> = (0..100)
        .map(|_| {
            let mut sum = format!("{}", rng.below(1_000));
            for _ in 0..rng.below(6) {
                sum.push_str(operators[rng.below(operators.len())]);
                sum.push_str(&format!("({}.{})", rng.below(1_000), rng.below(100)));
            }
            if rng.below(4) == 0 {
                sum.push_str(" usd to eur");
            }
            sum
        })
        .collect();
    let calculator = fastest(3, || {
        for sum in &sums {
            let _ = calculate(sum, &env, Some(&rates));
        }
    }) / sums.len() as u32;
    assert!(
        calculator < Duration::from_millis(1) * BUDGET_SCALE,
        "calculator took {calculator:?} per query"
    );
}
