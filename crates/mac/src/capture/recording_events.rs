use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const MINIMUM_CONTINUE: u64 = 500_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StopReason {
    #[default]
    Completed,
    LowDiskSpace,
}

pub(super) fn disk_stop(free_bytes: Option<u64>) -> Option<StopReason> {
    free_bytes
        .filter(|free| *free < MINIMUM_CONTINUE)
        .map(|_| StopReason::LowDiskSpace)
}

pub(super) enum NativeEvent {
    Started,
    Finished,
    OutputFailed,
    StreamFailed,
    Stop,
    MicrophoneAccess(bool),
}

pub(super) fn wait_for_microphone(events: &Receiver<NativeEvent>) -> Option<bool> {
    while let Ok(event) = events.recv() {
        match event {
            NativeEvent::Stop => return None,
            NativeEvent::MicrophoneAccess(granted) => return Some(granted),
            _ => {}
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Output {
    Finished,
    Failed,
    Unconfirmed,
}

pub(super) fn wait_for_output(events: &Receiver<NativeEvent>, timeout: Duration) -> Output {
    let deadline = Instant::now() + timeout;
    while let Ok(event) = events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        match event {
            NativeEvent::Finished => return Output::Finished,
            NativeEvent::OutputFailed => return Output::Failed,
            _ => {}
        }
    }
    Output::Unconfirmed
}

pub(super) fn decode_filmstrip<T>(
    times: impl Iterator<Item = f64>,
    mut active: impl FnMut() -> bool,
    decode: impl FnMut(f64) -> Option<T>,
) -> Vec<T> {
    times.take_while(|_| active()).filter_map(decode).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_review_stops_decoding_the_remaining_thumbnails() {
        let decoded = std::cell::Cell::new(0);
        let frames = decode_filmstrip(
            [0.5, 1.5, 2.5, 3.5].into_iter(),
            || decoded.get() < 2,
            |time| {
                decoded.set(decoded.get() + 1);
                Some(time)
            },
        );
        assert_eq!(frames, [0.5, 1.5]);
    }

    #[test]
    fn disk_floor_stops_with_a_distinct_reason() {
        assert_eq!(disk_stop(Some(499_999_999)), Some(StopReason::LowDiskSpace));
        assert_eq!(disk_stop(Some(500_000_000)), None);
        assert_eq!(disk_stop(None), None);
    }

    #[test]
    fn stopping_invalidates_microphone_consent_even_when_grant_arrives() {
        let (sender, events) = std::sync::mpsc::channel();
        sender.send(NativeEvent::Stop).unwrap();
        sender.send(NativeEvent::MicrophoneAccess(true)).unwrap();
        assert_eq!(wait_for_microphone(&events), None);
        assert!(matches!(
            events.try_recv(),
            Ok(NativeEvent::MicrophoneAccess(true))
        ));
    }

    #[test]
    fn output_requires_a_successful_finalization_event() {
        let (sender, events) = std::sync::mpsc::channel();
        sender.send(NativeEvent::Started).unwrap();
        sender.send(NativeEvent::StreamFailed).unwrap();
        sender.send(NativeEvent::Finished).unwrap();
        assert_eq!(wait_for_output(&events, Duration::ZERO), Output::Finished);
        assert_eq!(
            wait_for_output(&events, Duration::ZERO),
            Output::Unconfirmed
        );
        sender.send(NativeEvent::OutputFailed).unwrap();
        assert_eq!(wait_for_output(&events, Duration::ZERO), Output::Failed);
    }
}
