use super::*;
use std::io::Write;

fn types(list: &[&str]) -> Vec<String> {
    list.iter().map(|t| (*t).to_owned()).collect()
}

#[test]
fn text_wins_over_images_and_markup() {
    assert_eq!(
        choose(&types(&[
            "text/html",
            "image/png",
            "UTF8_STRING",
            "text/plain;charset=utf-8"
        ])),
        Some(Choice::Text("text/plain;charset=utf-8".into()))
    );
    assert_eq!(
        choose(&types(&["STRING", "TEXT"])),
        Some(Choice::Text("STRING".into()))
    );
}

#[test]
fn an_offer_without_text_takes_its_preferred_image() {
    assert_eq!(
        choose(&types(&["image/bmp", "image/png", "text/html"])),
        Some(Choice::Image("image/png".into()))
    );
    assert_eq!(
        choose(&types(&["image/x-weird"])),
        Some(Choice::Image("image/x-weird".into()))
    );
}

#[test]
fn own_secret_and_unknown_offers_are_skipped() {
    assert_eq!(choose(&types(&[SELF_MARKER, "text/plain"])), None);
    assert_eq!(
        choose(&types(&["x-kde-passwordManagerHint", "text/plain"])),
        None
    );
    assert_eq!(choose(&types(&["application/x-foo"])), None);
    assert_eq!(choose(&[]), None);
}

#[test]
fn decode_drops_empty_payloads_and_keeps_text_and_images() {
    let text = Choice::Text("text/plain".into());
    assert_eq!(decode(&text, Vec::new()), None);
    assert_eq!(
        decode(&text, "zażółć".as_bytes().to_vec()),
        Some(Clip::Text("zażółć".into()))
    );
    assert_eq!(
        decode(&text, vec![b'a', 0xff]),
        Some(Clip::Text("a\u{fffd}".into()))
    );
    assert_eq!(
        decode(&Choice::Image("image/png".into()), vec![1, 2]),
        Some(Clip::Image {
            mime: "image/png".into(),
            bytes: vec![1, 2],
        })
    );
}

fn transfer(limit: usize) -> (Transfer, std::fs::File) {
    let (read, write) = std::io::pipe().unwrap();
    let transfer = Transfer::new(read.into(), Choice::Text("text/plain".into()), limit).unwrap();
    (
        transfer,
        std::fs::File::from(std::os::fd::OwnedFd::from(write)),
    )
}

#[test]
fn a_transfer_reads_without_blocking_until_the_source_closes() {
    let (mut transfer, mut write) = transfer(16);
    assert_eq!(transfer.step().unwrap(), Step::Pending);
    write.write_all(b"hel").unwrap();
    assert_eq!(transfer.step().unwrap(), Step::Pending);
    write.write_all(b"lo").unwrap();
    drop(write);
    assert_eq!(
        transfer.step().unwrap(),
        Step::Done(Some(Clip::Text("hello".into())))
    );
}

#[test]
fn a_transfer_over_the_limit_is_dropped() {
    let (mut transfer, mut write) = transfer(4);
    write.write_all(b"12345").unwrap();
    assert_eq!(transfer.step().unwrap(), Step::Oversized);
    let (mut unbounded, mut write) = self::transfer(usize::MAX);
    write.write_all(b"ok").unwrap();
    drop(write);
    assert_eq!(
        unbounded.step().unwrap(),
        Step::Done(Some(Clip::Text("ok".into())))
    );
    let (mut empty, write) = self::transfer(4);
    drop(write);
    assert_eq!(empty.step().unwrap(), Step::Done(None));
    assert_eq!(MAX_PAYLOAD, 16 * 1024 * 1024);
}

#[test]
fn markers_match_in_any_case() {
    assert_eq!(
        choose(&types(&["APPLICATION/X-ISLANDCAST-SOURCE", "text/plain"])),
        None
    );
    assert_eq!(
        choose(&types(&["X-KDE-PasswordManagerHint", "text/plain"])),
        None
    );
    assert_eq!(
        choose(&types(&["IMAGE/X-WEIRD"])),
        Some(Choice::Image("IMAGE/X-WEIRD".into()))
    );
}

use std::cell::RefCell;
use std::rc::Rc;

type Log = Rc<RefCell<Vec<u32>>>;

/// An offer that records when it is destroyed.
#[derive(Clone, Debug)]
struct Fake(u32, Log);

impl OfferHandle for Fake {
    type Key = u32;
    fn key(&self) -> u32 {
        self.0
    }
    fn destroy(&self) {
        self.1.borrow_mut().push(self.0);
    }
}

fn ledger() -> (Ledger<Fake>, impl Fn(u32) -> Fake, Log) {
    let destroyed = Rc::new(RefCell::new(Vec::new()));
    let log = destroyed.clone();
    (
        Ledger::default(),
        move |id| Fake(id, log.clone()),
        destroyed,
    )
}

fn taken(ledger: &mut Ledger<Fake>) -> Option<(u32, Option<Choice>)> {
    ledger
        .take_selection()
        .expect("a selection event")
        .map(|(offer, offered)| (offer.0, offered.choice()))
}

#[test]
fn pipelined_selections_keep_the_newest_offer() {
    let (mut ledger, fake, destroyed) = ledger();
    ledger.offered(fake(1));
    ledger.offered(fake(2));
    ledger.typed(&1, "text/plain".into());
    ledger.typed(&2, "image/png".into());
    ledger.selected(Some(fake(1)));
    ledger.selected(Some(fake(2)));
    assert_eq!(*destroyed.borrow(), vec![1]);
    assert_eq!(
        taken(&mut ledger),
        Some((2, Some(Choice::Image("image/png".into()))))
    );
    assert!(ledger.take_selection().is_none());
}

#[test]
fn a_primary_selection_never_takes_the_clipboard_offer_with_it() {
    let (mut ledger, fake, destroyed) = ledger();
    ledger.offered(fake(1));
    ledger.offered(fake(2));
    ledger.typed(&1, "text/plain".into());
    ledger.typed(&2, "text/plain".into());
    ledger.selected(Some(fake(1)));
    ledger.primary(Some(fake(2)));
    assert_eq!(*destroyed.borrow(), vec![2]);
    assert_eq!(
        taken(&mut ledger),
        Some((1, Some(Choice::Text("text/plain".into()))))
    );
    ledger.selected(None);
    assert!(matches!(ledger.take_selection(), Some(None)));
}

#[test]
fn a_secret_or_own_marker_after_many_types_still_skips_the_offer() {
    for marker in [SECRET_HINT, SELF_MARKER, "X-KDE-PASSWORDMANAGERHINT"] {
        let (mut ledger, fake, _) = ledger();
        ledger.offered(fake(1));
        for index in 0..200 {
            ledger.typed(&1, format!("text/x-type-{index}"));
        }
        ledger.typed(&1, "text/plain".into());
        ledger.typed(&1, marker.into());
        ledger.selected(Some(fake(1)));
        assert_eq!(taken(&mut ledger), Some((1, None)), "{marker}");
    }
}

#[test]
fn unselected_offers_are_bounded_and_clear_destroys_everything() {
    let (mut ledger, fake, destroyed) = ledger();
    for id in 0..40 {
        ledger.offered(fake(id));
    }
    assert_eq!(
        *destroyed.borrow(),
        (0..40 - MAX_PENDING as u32).collect::<Vec<_>>()
    );
    ledger.selected(Some(fake(39)));
    ledger.selected(Some(fake(99)));
    destroyed.borrow_mut().clear();
    ledger.clear();
    let mut left = destroyed.borrow().clone();
    left.sort_unstable();
    let mut expected: Vec<u32> = (40 - MAX_PENDING as u32..39).collect();
    expected.push(99);
    assert_eq!(left, expected);
}
