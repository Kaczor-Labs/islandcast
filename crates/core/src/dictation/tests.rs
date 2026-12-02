use super::*;

#[test]
fn toggle_and_hold_have_distinct_release_behavior() {
    let mut session = Session::default();
    let toggle = session.start().unwrap();
    assert!(session.start().is_none());
    assert_eq!(session.phase(), Some(Phase::Recording));
    assert!(!session.release(Mode::Toggle));
    assert!(session.finish());
    assert_eq!(session.phase(), Some(Phase::Transcribing));
    assert!(session.complete(toggle));

    let hold = session.start().unwrap();
    assert!(session.release(Mode::Hold));
    assert!(!session.release(Mode::Hold));
    assert!(session.complete(hold));
    assert_eq!(session.phase(), None);
}

#[test]
fn a_missed_release_does_not_block_the_next_press() {
    let mut session = Session::default();
    assert_eq!(session.press(Mode::Hold), Some(Press::Start));
    let token = session.start().unwrap();
    assert_eq!(session.press(Mode::Hold), None);
    // The release never arrives, as when the microphone prompt takes the keyboard. The pill finishes.
    assert!(session.finish());
    assert_eq!(session.press(Mode::Toggle), Some(Press::Cancel));
    assert!(session.complete(token));
    assert_eq!(session.press(Mode::Hold), Some(Press::Start));
    session.start().unwrap();
    assert_eq!(session.press(Mode::Toggle), Some(Press::Finish));
}

#[test]
fn cancelled_result_cannot_complete_a_replacement_session() {
    let mut session = Session::default();
    let old = session.start().unwrap();
    assert!(session.finish());
    session.cancel();
    let new = session.start().unwrap();
    assert!(session.finish());
    assert!(!session.complete(old));
    assert_eq!(session.phase(), Some(Phase::Transcribing));
    assert!(session.complete(new));
}

#[test]
fn capture_keeps_only_five_minutes_and_signals_the_limit_once() {
    let mut audio = Audio::default();
    assert!(!audio.push(&vec![0.25; MAX_SAMPLES - 1]));
    assert!(audio.push(&[0.5, 0.75]));
    assert!(!audio.push(&[1.0]));
    let samples = audio.into_samples();
    assert_eq!(samples.len(), 16_000 * 60 * 5);
    assert_eq!(samples.last(), Some(&0.5));
}

#[test]
fn long_audio_cuts_inside_the_quiet_passage_without_gaps() {
    let mut samples = vec![1.0; 250_000];
    samples[210_000..215_000].fill(0.0);
    let cuts: Vec<_> = chunk_ranges(&samples, 240_000).collect();
    assert_eq!(cuts.len(), 2);
    assert!((211_600..=213_400).contains(&cuts[0].end));
    assert_eq!(cuts[0].start, 0);
    assert_eq!(cuts[0].end, cuts[1].start);
    assert_eq!(cuts[1].end, samples.len());
}

#[test]
fn transcript_adapts_to_the_caret_when_available() {
    assert_eq!(
        format_text("  Hello world. \n", Some(("Say", "next"))),
        " hello world. "
    );
    assert_eq!(format_text(" hello ", Some(("Done. ", "."))), "Hello");
    assert_eq!(format_text("  Hello world.  ", None), "Hello world.");
    assert_eq!(format_text("  ", Some(("Say", "next"))), "");
}

#[test]
fn recovery_matches_only_the_recorded_device_and_volume() {
    let saved = VolumeSnapshot {
        device_uid: "output".into(),
        original: 0.6,
        ducked: 0.06,
    };
    let json = serde_json::to_vec(&saved).unwrap();
    let saved: VolumeSnapshot = serde_json::from_slice(&json).unwrap();
    assert_eq!(saved.restore_volume("output", 0.063), Some(0.6));
    assert_eq!(saved.restore_volume("headphones", 0.06), None);
    assert_eq!(saved.restore_volume("output", 0.2), None);
    assert_eq!(
        VolumeSnapshot {
            original: f32::NAN,
            ..saved
        }
        .restore_volume("output", 0.06),
        None
    );
}

#[test]
fn missing_preferences_never_arm_mic_or_shortcut() {
    let preferences = Preferences::from_json("{}");
    assert_eq!(Preferences::from_json(&preferences.to_json()), preferences);
    assert_eq!(preferences, Preferences::default());
    assert!(!preferences.enabled);
    assert_eq!(preferences.shortcut, None);
    assert_eq!(preferences.mode, Mode::Toggle);
    assert_eq!(preferences.destination, Destination::Paste);
}
