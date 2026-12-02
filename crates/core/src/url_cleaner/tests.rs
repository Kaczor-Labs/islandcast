use super::{Outcome, clean, clean_with};
use crate::clipboard::LinkRules;

fn cleaned(input: &str) -> String {
    match clean(input) {
        Outcome::Cleaned(url) => url,
        Outcome::AlreadyClean | Outcome::NotUrl => input.to_owned(),
    }
}

fn cleans(input: &str, expected: &str) {
    assert_eq!(
        clean(input),
        Outcome::Cleaned(expected.to_owned()),
        "{input}"
    );
    assert_eq!(clean(expected), Outcome::AlreadyClean, "{expected}");
}

#[test]
fn strips_campaign_and_click_identifiers() {
    cleans(
        "https://example.com/a?utm_source=news&utm_medium=mail&UTM_Campaign=x",
        "https://example.com/a",
    );
    cleans("https://example.com/?fbclid=abc", "https://example.com/");
    cleans(
        "http://example.com/p?gclid=1&yclid=2&msclkid=3",
        "http://example.com/p",
    );
    cleans(
        "https://example.com/p?mc_cid=1&mc_eid=2&_ga=3&_gl=4&spm=5&ref_src=6&ref_url=7",
        "https://example.com/p",
    );
    cleans(
        "https://www.instagram.com/p/x/?igshid=1&igsh=2",
        "https://www.instagram.com/p/x/",
    );
    cleans(
        "https://example.com/p?utm%5Fsource=x",
        "https://example.com/p",
    );
}

#[test]
fn strips_share_identifiers_where_they_track() {
    cleans(
        "https://youtu.be/abc?si=xyz&t=42",
        "https://youtu.be/abc?t=42",
    );
    cleans(
        "https://www.youtube.com/watch?v=abc&si=xyz&feature=share&pp=1",
        "https://www.youtube.com/watch?v=abc",
    );
    cleans(
        "https://open.spotify.com/track/1?si=2",
        "https://open.spotify.com/track/1",
    );
    assert_eq!(
        clean("https://example.com/find?si=2"),
        Outcome::AlreadyClean
    );
}

#[test]
fn keeps_functional_keys_order_fragment_port_and_encoding() {
    cleans(
        "https://example.com:8443/s?q=a%20b&utm_source=x&page=2&t=10#part-2",
        "https://example.com:8443/s?q=a%20b&page=2&t=10#part-2",
    );
    cleans(
        "https://example.com/?utm_source=x#frag?utm_medium=y",
        "https://example.com/#frag?utm_medium=y",
    );
    cleans(
        "https://example.com/p?&utm_source=x&&",
        "https://example.com/p",
    );
    assert_eq!(
        clean("https://example.com/p?v=1&ref=home&q=%E2%9C%93#top"),
        Outcome::AlreadyClean
    );
}

#[test]
fn cleans_amazon_paths_and_keys() {
    cleans(
        "https://www.amazon.com/dp/B000TEST/ref=sr_1_1?crid=X&keywords=lamp&qid=1&sr=8-1&th=1",
        "https://www.amazon.com/dp/B000TEST?keywords=lamp&th=1",
    );
    cleans(
        "https://www.amazon.co.uk/gp/product/B000TEST/ref=ppx_yo_dt_b_asin_title?ie=UTF8&psc=1",
        "https://www.amazon.co.uk/gp/product/B000TEST?ie=UTF8&psc=1",
    );
    cleans(
        "https://amazon.de/s?k=lamp&ref=nb_sb_noss&pf_rd_r=1&pd_rd_w=2&tag=x-21&linkCode=ll1",
        "https://amazon.de/s?k=lamp",
    );
    cleans(
        "https://www.amazon.com/ref=nav_logo",
        "https://www.amazon.com/",
    );
    assert_eq!(
        clean("https://example.com/dp/X/ref=y?ref=z"),
        Outcome::AlreadyClean
    );
}

#[test]
fn leaves_other_input_alone() {
    for input in [
        "",
        "hello world",
        "example.com/?utm_source=x",
        "ftp://example.com/?utm_source=x",
        "mailto:a@example.com?utm_source=x",
        "https://exa mple.com/?utm_source=x",
        "https://example.com/?utm_source=x more",
        "https:///?utm_source=x",
        "https://[::1/?utm_source=x",
    ] {
        assert_eq!(clean(input), Outcome::NotUrl, "{input}");
    }
    assert_eq!(clean("https://example.com/"), Outcome::AlreadyClean);
}

#[test]
fn trims_surrounding_whitespace() {
    assert_eq!(
        clean("  https://example.com/?fbclid=1\n"),
        Outcome::Cleaned("https://example.com/".into())
    );
    assert_eq!(clean(" https://example.com/\n"), Outcome::AlreadyClean);
}

#[test]
fn cleaning_twice_changes_nothing_more() {
    for input in [
        "https://example.com/a?utm_source=x&q=1#f",
        "https://www.amazon.com/dp/B0/ref=a/ref=b?ref_=c&qid=1",
        "https://youtu.be/abc?si=1",
        "https://example.com/?a=1&&b=2&gclid=3",
        "not a url",
        "https://example.com/",
    ] {
        let once = cleaned(input);
        assert_eq!(cleaned(&once), once, "{input}");
        assert_ne!(clean(&once), Outcome::Cleaned(once.clone()), "{input}");
    }
}

#[test]
fn leaves_non_retail_amazon_hosts_alone() {
    for host in [
        "amazon.dev",
        "amazon.io",
        "amazon.app",
        "amazon.foo.com",
        "amazon.org.pl",
        "aws.amazon.com",
        "docs.aws.amazon.com",
        "developer.amazon.com",
    ] {
        let input = format!("https://{host}/a/ref=x?ref=1&sr=2&tag=3&qid=4");
        assert_eq!(clean(&input), Outcome::AlreadyClean, "{input}");
    }
    cleans(
        "https://www.amazon.co.uk/dp/B001/ref=foo?tag=x&qid=1",
        "https://www.amazon.co.uk/dp/B001",
    );
    cleans(
        "https://smile.amazon.com.au/dp/B001/ref=x?sr=1&psc=1",
        "https://smile.amazon.com.au/dp/B001?psc=1",
    );
}

#[test]
fn shares_built_in_rules_with_copied_link_cleanup() {
    cleans(
        "https://x.com/a/status/1?s=20&t=abc",
        "https://x.com/a/status/1",
    );
    cleans(
        "https://www.reddit.com/r/a/?share_id=1&rdt=2",
        "https://www.reddit.com/r/a/",
    );
    cleans(
        "https://example.com/?fb_source=1&__twitter_impression=true&id=2",
        "https://example.com/?id=2",
    );
    assert_eq!(
        LinkRules::default().clean("https://www.amazon.com/dp/B0/ref=x?tag=a&spm=1&q=2"),
        Some("https://www.amazon.com/dp/B0?q=2".into())
    );
}

#[test]
fn honours_copied_link_rules() {
    let rules = LinkRules {
        keep: "tag, utm_*".into(),
        extra: "trace".into(),
        sites: "example.com=sid".into(),
    };
    assert_eq!(
        clean_with(
            "https://www.amazon.com/dp/B0/ref=x?tag=a&qid=1&utm_source=n",
            &rules
        ),
        Outcome::Cleaned("https://www.amazon.com/dp/B0?tag=a&utm_source=n".into())
    );
    assert_eq!(
        rules.clean("https://www.amazon.com/dp/B0?tag=a&utm_source=n"),
        None
    );
    assert_eq!(
        clean_with("https://a.example.com/?trace=1&sid=2&q=3", &rules),
        Outcome::Cleaned("https://a.example.com/?q=3".into())
    );
    let keep_ref = LinkRules {
        keep: "ref".into(),
        ..LinkRules::default()
    };
    assert_eq!(
        clean_with("https://www.amazon.com/dp/B0/ref=x?ref=y", &keep_ref),
        Outcome::AlreadyClean
    );
}
