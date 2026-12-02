use std::num::NonZeroU32;
use std::time::Duration;

use crate::dictation::{Destination, Mode, Press, Session};
use crate::transcription_server::{MAX_CLIENTS, Response};

use super::{Busy, Client, Coordinator, Lease, PasteTarget};

struct FakeWorker(Lease);

impl FakeWorker {
    fn finish(&self, speech: &mut Coordinator) -> Option<super::Completion> {
        speech.completed(self.0)
    }

    fn exit(&self, speech: &mut Coordinator) -> bool {
        speech.worker_stopped(self.0)
    }
}

fn pid(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

#[test]
fn dictation_preempts_download_and_invalidates_preparation() {
    let mut speech = Coordinator::default();
    let preparation = speech.prepare_download().unwrap();
    let download = FakeWorker(speech.grant_download(preparation, pid(1)).unwrap());
    let token = Session::default().start().unwrap();

    assert_eq!(download.0.client(), Client::Download);
    assert_eq!(download.0.worker_pid(), pid(1));
    assert_eq!(speech.prepare_download(), Err(Busy));
    let rejected = speech.queue_http().unwrap_err();
    assert_eq!(Response::from(rejected).status(), 503);
    assert_eq!(speech.reserve_dictation(token), Ok(Some(download.0)));
    assert_eq!(speech.grant_dictation(token, pid(2)), Err(Busy));
    assert!(download.finish(&mut speech).is_none(), "drop late text");

    let dictation = FakeWorker(speech.grant_dictation(token, pid(2)).unwrap());
    assert_eq!(dictation.0.client(), Client::Dictation(token));
    assert_ne!(dictation.0.id(), download.0.id());
    assert!(dictation.0.generation() > download.0.generation());
    assert_eq!(speech.grant_dictation(token, pid(3)), Err(Busy));
    assert!(dictation.finish(&mut speech).is_some());
    assert_eq!(speech.grant_dictation(token, pid(3)), Err(Busy));
    assert_eq!(speech.grant_download(preparation, pid(3)), Err(Busy));
    let fresh = speech.prepare_download().unwrap();
    assert!(speech.grant_download(fresh, pid(3)).is_ok());
}

#[test]
fn http_is_bounded_fifo_and_dictation_can_interrupt_it() {
    let mut speech = Coordinator::default();
    let first = speech.queue_http().unwrap();
    let active = FakeWorker(speech.grant_http(pid(1)).unwrap());
    assert_eq!(active.0.id(), first);
    assert_eq!(active.0.client(), Client::Http);
    let mut waiting: Vec<_> = (0..MAX_CLIENTS)
        .map(|_| speech.queue_http().unwrap())
        .collect();
    let busy = Response::from(speech.queue_http().unwrap_err());
    assert_eq!(busy.status(), 503);
    assert!(
        String::from_utf8(busy.encode())
            .unwrap()
            .contains("Retry-After: 5\r\n")
    );
    assert_eq!(speech.prepare_download(), Err(Busy));
    assert!(speech.grant_http(pid(2)).is_none());
    assert!(speech.withdraw_http(waiting.remove(1)));
    waiting.push(speech.queue_http().unwrap());

    let token = Session::default().start().unwrap();
    assert_eq!(speech.reserve_dictation(token), Ok(Some(active.0)));
    assert_eq!(speech.queue_http(), Err(Busy));
    assert_eq!(speech.grant_dictation(token, pid(2)), Err(Busy));
    assert!(active.exit(&mut speech));
    assert!(speech.grant_http(pid(2)).is_none());
    let dictation = FakeWorker(speech.grant_dictation(token, pid(2)).unwrap());
    assert!(dictation.finish(&mut speech).is_some());

    for expected in waiting {
        assert_eq!(speech.prepare_download(), Err(Busy));
        let next = FakeWorker(speech.grant_http(pid(1)).unwrap());
        assert_eq!(next.0.id(), expected);
        assert!(next.finish(&mut speech).is_some());
    }
    assert!(speech.grant_http(pid(1)).is_none());
    speech.queue_http().unwrap();
    let disconnected = FakeWorker(speech.grant_http(pid(1)).unwrap());
    assert_eq!(speech.cancel(disconnected.0), Some(disconnected.0));
    assert_eq!(speech.cancel(disconnected.0), None);
    assert_eq!(speech.prepare_download(), Err(Busy));
    assert!(disconnected.finish(&mut speech).is_none());
}

#[test]
fn lost_release_holds_the_lease_until_confirmed_death() {
    let mut speech = Coordinator::default();
    let mut session = Session::default();
    let preparation = speech.prepare_download().unwrap();
    let lost = FakeWorker(speech.grant_download(preparation, pid(1)).unwrap());
    let token = session.start().unwrap();
    assert_eq!(speech.reserve_dictation(token), Ok(Some(lost.0)));

    let fake_clock = [
        (Duration::ZERO, None),
        (Duration::from_secs(300), None),
        (Duration::from_secs(301), Some(&lost)),
    ];
    for (now, event) in fake_clock {
        assert_eq!(
            speech.grant_dictation(token, pid(2)),
            Err(Busy),
            "at {now:?}"
        );
        if let Some(worker) = event {
            assert!(worker.exit(&mut speech));
        }
    }
    // The key release was lost as well. Finishing from the pill still permits the next press.
    assert!(session.finish());
    let current = FakeWorker(speech.grant_dictation(token, pid(1)).unwrap());
    assert!(
        !lost.exit(&mut speech),
        "an old exit cannot release a reused PID"
    );
    assert!(lost.finish(&mut speech).is_none());
    assert_eq!(speech.prepare_download(), Err(Busy));
    assert!(current.exit(&mut speech));
    session.cancel();
    assert_eq!(session.press(Mode::Hold), Some(Press::Start));
    assert!(speech.reserve_dictation(session.start().unwrap()).is_ok());
}

#[test]
fn delivery_rechecks_session_and_target() {
    let mut speech = Coordinator::default();
    let mut session = Session::default();
    let old = session.start().unwrap();
    assert_eq!(speech.reserve_dictation(old), Ok(None));
    assert!(session.finish());
    let old_worker = FakeWorker(speech.grant_dictation(old, pid(1)).unwrap());
    let old_result = old_worker.finish(&mut speech).unwrap();
    assert_eq!(
        speech.dictation_delivery(
            &old_result,
            &session,
            Destination::Paste,
            PasteTarget::Matches
        ),
        Some(Destination::Paste),
    );
    assert_eq!(
        speech.dictation_delivery(
            &old_result,
            &session,
            Destination::Paste,
            PasteTarget::Changed
        ),
        None,
    );
    assert_eq!(
        speech.dictation_delivery(
            &old_result,
            &session,
            Destination::PasteAndCopy,
            PasteTarget::Changed,
        ),
        Some(Destination::Copy),
    );

    session.cancel();
    let token = session.start().unwrap();
    assert!(session.finish());
    speech.reserve_dictation(token).unwrap();
    let worker = FakeWorker(speech.grant_dictation(token, pid(2)).unwrap());
    let result = worker.finish(&mut speech).unwrap();
    session.cancel();
    let _next = session.start().unwrap();
    assert!(session.finish());
    assert!(result.is_current(&speech));
    assert_eq!(
        speech.dictation_delivery(&result, &session, Destination::Copy, PasteTarget::Matches),
        None,
    );
    assert_eq!(speech.cancel_dictation(token), None);
    assert!(!result.is_current(&speech));
}

#[test]
fn completion_rejects_old_dictation_with_reused_token() {
    let mut speech = Coordinator::default();
    let mut original = Session::default();
    let token = original.start().unwrap();
    speech.reserve_dictation(token).unwrap();
    assert!(original.finish());
    let worker = FakeWorker(speech.grant_dictation(token, pid(1)).unwrap());
    let old_result = worker.finish(&mut speech).unwrap();
    assert!(old_result.is_current(&speech));

    let mut replacement = Session::default();
    let reused = replacement.start().unwrap();
    assert_eq!(reused, token);
    speech.reserve_dictation(reused).unwrap();
    assert!(replacement.finish());
    let worker = FakeWorker(speech.grant_dictation(reused, pid(2)).unwrap());
    let new_result = worker.finish(&mut speech).unwrap();

    let deliver = |result| {
        speech.dictation_delivery(
            result,
            &replacement,
            Destination::Paste,
            PasteTarget::Matches,
        )
    };
    assert_eq!(deliver(&new_result), Some(Destination::Paste));
    assert_eq!(
        (old_result.is_current(&speech), deliver(&old_result)),
        (false, None)
    );
}

#[test]
fn completion_rejects_http_after_generation_advances() {
    let mut speech = Coordinator::default();
    speech.queue_http().unwrap();
    let worker = FakeWorker(speech.grant_http(pid(1)).unwrap());
    let result = worker.finish(&mut speech).unwrap();
    assert!(result.is_current(&speech));

    let mut session = Session::default();
    assert_eq!(speech.reserve_dictation(session.start().unwrap()), Ok(None));
    assert!(
        !result.is_current(&speech),
        "the HTTP result predates Dictation"
    );
}

#[test]
fn cancelled_dictation_must_acknowledge_before_the_next_job_and_discards_late_text() {
    let mut speech = Coordinator::default();
    let mut session = Session::default();
    let cancelled = session.start().unwrap();
    assert!(session.finish());
    speech.reserve_dictation(cancelled).unwrap();
    let worker = FakeWorker(speech.grant_dictation(cancelled, pid(1)).unwrap());
    session.cancel();
    assert_eq!(speech.cancel_dictation(cancelled), Some(worker.0));
    assert_eq!(speech.cancel_dictation(cancelled), None);
    let next = session.start().unwrap();
    assert!(session.finish());
    assert_eq!(speech.reserve_dictation(next), Ok(None));
    assert_eq!(speech.grant_dictation(next, pid(2)), Err(Busy));
    assert!(worker.finish(&mut speech).is_none());
    assert!(worker.finish(&mut speech).is_none());
    assert!(speech.grant_dictation(next, pid(2)).is_ok());
}

#[test]
fn granted_worker_audio_is_bounded_to_five_minutes_at_capture_rate() {
    let mut speech = Coordinator::default();
    let request = speech.queue_http().unwrap();
    let lease = speech.grant_http(pid(1)).unwrap();
    let samples = vec![0.0_f32; 4_800_001];
    assert_eq!(lease.id(), request);
    assert!(lease.accepts_audio(&samples[..4_800_000]));
    assert!(!lease.accepts_audio(&samples));
}
