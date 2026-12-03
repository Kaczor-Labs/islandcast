use std::io::{self, Cursor, Read};

use islandcast_core::worker::{Flow, Frame, Kind, MAX_PAYLOAD, Message, Replies, StagedFile};

fn frame(sequence: u64, message: Message, payload: &[u8]) -> Frame {
    Frame {
        job: 41,
        sequence,
        message,
        payload: payload.to_vec(),
    }
}

struct ByteByByte(Cursor<Vec<u8>>);

impl Read for ByteByByte {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = output.len().min(1);
        self.0.read(&mut output[..count])
    }
}

#[test]
fn binary_frames_bound_lengths_and_distinguish_eof_from_truncation() {
    let mut bytes = Vec::new();
    for kind in [
        Kind::Index,
        Kind::Speech,
        Kind::Web,
        Kind::Media,
        Kind::Tools,
    ] {
        let start = frame(1, Message::Start, &[kind as u8, 0xff, 0]);
        bytes.clear();
        start.write(&mut bytes).unwrap();
        assert_eq!(
            Frame::read(&mut ByteByByte(Cursor::new(bytes.clone()))).unwrap(),
            Some(start)
        );
    }
    assert!(Frame::read(&mut Cursor::new(&bytes[..bytes.len() - 1])).is_err());
    assert!(Frame::read(&mut Cursor::new(u32::MAX.to_be_bytes())).is_err());
    assert_eq!(Frame::read(&mut Cursor::new([])).unwrap(), None);
    assert!(
        frame(1, Message::Done, &vec![0; MAX_PAYLOAD + 1])
            .write(&mut Vec::new())
            .is_err()
    );
}

#[test]
fn sessions_reject_wrong_jobs_duplicates_unsolicited_answers_and_restarts() {
    let mut flow = Flow::new(41);
    flow.host(&frame(1, Message::Start, &[Kind::Media as u8]))
        .unwrap();
    assert!(
        flow.host(&frame(2, Message::Start, &[Kind::Media as u8]))
            .is_err()
    );
    assert!(flow.worker(&frame(1, Message::Progress, b"early")).is_err());
    flow.worker(&frame(1, Message::Hello, b"")).unwrap();
    assert!(flow.worker(&frame(1, Message::Hello, b"")).is_err());
    assert!(
        flow.worker(&Frame {
            job: 42,
            ..frame(2, Message::Done, b"")
        })
        .is_err()
    );
    assert!(
        flow.host(&frame(2, Message::Answer, &2_u64.to_be_bytes()))
            .is_err()
    );
    flow.worker(&frame(2, Message::Question, b"next block"))
        .unwrap();
    assert!(
        flow.host(&frame(2, Message::Answer, &1_u64.to_be_bytes()))
            .is_err()
    );
    flow.host(&frame(2, Message::Answer, &2_u64.to_be_bytes()))
        .unwrap();
    flow.host(&frame(3, Message::Cancel, b"")).unwrap();
    flow.worker(&frame(3, Message::Error, b"cancelled"))
        .unwrap();
    assert!(flow.worker(&frame(4, Message::Done, b"")).is_err());
}

#[test]
fn stalled_consumer_gets_latest_progress_then_one_terminal_after_drain() {
    let mut replies = Replies::default();
    for value in 0..10_000_u32 {
        assert!(replies.progress(value.to_be_bytes().to_vec()));
    }
    assert!(replies.finish(Ok(b"result".to_vec())));
    assert!(!replies.finish(Err(b"late failure".to_vec())));
    assert!(!replies.progress(vec![0]));
    assert_eq!(
        replies.take(),
        Some((Message::Progress, 9_999_u32.to_be_bytes().to_vec()))
    );
    assert_eq!(replies.take(), Some((Message::Done, b"result".to_vec())));
    assert_eq!(replies.take(), None);
}

#[test]
fn stale_and_abandoned_attempts_cannot_replace_the_destination() {
    use std::fs;
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("result");
    let mut stale = StagedFile::new(&destination).unwrap();
    stale.write_all(b"stale").unwrap();
    let mut abandoned = StagedFile::new(&destination).unwrap();
    abandoned.write_all(b"incomplete").unwrap();
    drop(abandoned);
    assert!(!destination.exists());

    let mut retry = StagedFile::new(&destination).unwrap();
    retry.write_all(b"current").unwrap();
    retry.publish().unwrap();
    assert!(stale.publish().is_err());
    assert_eq!(fs::read(destination).unwrap(), b"current");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn private_staging_publishes_to_a_numbered_sibling_without_overwriting() {
    use std::fs;
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("output");
    let staging = dir.path().join("staging");
    fs::create_dir(&output).unwrap();
    fs::create_dir(&staging).unwrap();
    let destination = output.join("result.png");
    fs::write(&destination, b"existing").unwrap();

    let mut attempt = StagedFile::new_in(&destination, &staging).unwrap();
    attempt.write_all(b"new").unwrap();
    let pending = fs::read_dir(&staging)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(fs::read(&pending).unwrap(), b"new");
    assert_eq!(fs::read_dir(&output).unwrap().count(), 1);

    let published = attempt.publish_unique().unwrap();
    assert_eq!(published, output.join("result (1).png"));
    assert_eq!(fs::read(published).unwrap(), b"new");
    assert_eq!(fs::read(destination).unwrap(), b"existing");
    assert!(!pending.exists());
}
