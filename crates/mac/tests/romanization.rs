// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5, Tests/FuzzTests.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the cases that read Han or kana through the system's ICU, which the
// `core` crate cannot run. The source also ranks these names in a whole index; here each is
// checked as a match.

use islandcast_core::launcher::search_text::{Outcome, SearchSensitivity, SearchText, match_in};

fn latin(raw: &str) -> String {
    SearchText::transliterated(raw).string()
}

fn outcome(query: &str, target: &str) -> Option<Outcome> {
    match_in(
        &SearchText::transliterated(query),
        &SearchText::transliterated(target),
    )
}

fn passes(query: &str, target: &str) -> bool {
    let length = SearchText::transliterated(query).units().len();
    outcome(query, target).is_some_and(|outcome| SearchSensitivity::High.accepts(outcome, length))
}

#[test]
fn names_in_other_scripts_are_found_by_the_letters_typed_for_them() {
    islandcast_mac::install_romanization();

    assert_eq!(latin("微信"), "wei xin", "Han reads as spaced pinyin");
    assert!(passes("wx", "微信"), "its initials hit word starts");
    assert!(passes("weixin", "微信"), "the joined reading hits too");
    assert_eq!(outcome("微信", "微信"), Some(Outcome::Exact));
    assert_eq!(latin("网易云音乐"), "wang yi yun yin le");
    assert!(passes("wyyyl", "网易云音乐"), "initials of a longer name");
    assert_eq!(latin("Safari浏览器"), "safari liu lan qi");
    assert_eq!(latin("Телеграм"), "telegram");
    assert_eq!(latin("メモ帳"), "memo", "the kana romanize, the kanji drop");
}
