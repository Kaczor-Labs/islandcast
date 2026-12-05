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
    let (mut empty, write) = self::transfer(4);
    drop(write);
    assert_eq!(empty.step().unwrap(), Step::Done(None));
    assert_eq!(MAX_PAYLOAD, 16 * 1024 * 1024);
}
