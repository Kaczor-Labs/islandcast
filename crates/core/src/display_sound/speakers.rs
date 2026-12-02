// Ported from Vorssaint Utils, Sources/Vorssaint/Services/Display/BrightnessSupport.swift,
// 7ef0b3c, GPL-3.0-or-later.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use super::{
    AudioAction, Brightness, Ddc, Direction, Fraction, Level, Screen, Vcp, ddc, ddc_share,
    ddc_value, ddc_write,
};

/// A monitor's remembered speaker volume and mute state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeakerLevel {
    pub volume: Fraction,
    pub muted: bool,
}

impl SpeakerLevel {
    /// Converts the monitor level to the island's volume feedback.
    pub fn feedback(self) -> Level {
        Level::Volume {
            volume: Some(self.volume),
            muted: self.muted,
        }
    }
}

/// A successful speaker operation to persist by display UUID.
#[derive(Debug, PartialEq)]
pub struct SpeakerChange {
    pub uuid: String,
    pub level: SpeakerLevel,
}

/// Chooses the unique matching external display, or the only external display when none matches.
pub fn speaker_target<'a>(output_name: &str, screens: &'a [Screen]) -> Option<&'a str> {
    let output_name = output_name.trim().to_lowercase();
    let mut external = screens.iter().filter(|screen| !screen.built_in);
    let only = external
        .clone()
        .next()
        .filter(|_| external.clone().nth(1).is_none());
    let mut matching = external.by_ref().filter(|screen| {
        !output_name.is_empty() && screen.name.trim().to_lowercase() == output_name
    });
    let target = match (matching.next(), matching.next()) {
        (Some(target), None) => Some(target),
        (None, None) => only,
        _ => None,
    };
    target.map(|screen| screen.id.uuid.as_str())
}

fn mute_value(muted: bool) -> u16 {
    if muted { 1 } else { 2 }
}

fn muted(value: u16) -> Option<bool> {
    match value {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

fn unmutes_leaving_zero((current, maximum): (u16, u16)) -> bool {
    current == 0 && maximum >= 2
}

#[derive(Debug)]
struct Plan {
    level: SpeakerLevel,
    packets: Vec<[u8; 6]>,
    landing: Option<u16>,
}

fn plan(
    action: AudioAction,
    (current, maximum): (u16, u16),
    mute: Option<(u16, u16)>,
    remembered: Option<SpeakerLevel>,
) -> Option<Plan> {
    let share = ddc_share(current, maximum);
    let reported = mute.and_then(|(current, _)| muted(current));
    let was_muted = reported
        .or(remembered.map(|level| level.muted))
        .unwrap_or(false);
    match action {
        AudioAction::MediaMute => {
            let muted = !reported?;
            Some(Plan {
                level: SpeakerLevel {
                    volume: Fraction(share as f32),
                    muted,
                },
                packets: vec![ddc_write(Vcp::Mute, mute_value(muted))],
                landing: None,
            })
        }
        AudioAction::Step(direction, step) => {
            let increasing = direction == Direction::Up;
            let grid = f64::from(step.grid());
            let start = (share * grid).round();
            let wanted = ((start + if increasing { 1.0 } else { -1.0 }) / grid).clamp(0.0, 1.0);
            let mut target = ddc_value(wanted, maximum);
            if target == current && wanted != share {
                target = if increasing {
                    target.saturating_add(1).min(maximum)
                } else {
                    target.saturating_sub(1)
                };
            }
            let mut packets = Vec::new();
            if target != current {
                packets.push(ddc_write(Vcp::Volume, target));
            }
            let leaves_zero = current == 0 && target > 0;
            let unmutes =
                increasing && (was_muted || leaves_zero && mute.is_some_and(unmutes_leaving_zero));
            if unmutes {
                packets.push(ddc_write(Vcp::Mute, mute_value(false)));
            }
            Some(Plan {
                level: SpeakerLevel {
                    volume: Fraction(ddc_share(target, maximum) as f32),
                    muted: was_muted && !increasing,
                },
                packets,
                landing: (leaves_zero && unmutes).then_some(target),
            })
        }
        _ => None,
    }
}

/// Tracks DDC speaker capabilities, persistent levels and reconnect restoration.
#[derive(Debug, Default)]
pub struct DisplaySpeakers {
    levels: BTreeMap<String, SpeakerLevel>,
    online: BTreeSet<String>,
    returning: BTreeSet<String>,
    answered: BTreeSet<String>,
    silent: BTreeSet<String>,
    deadline: Option<Duration>,
}

impl DisplaySpeakers {
    /// Starts tracking the current online external UUIDs and the saved speaker levels.
    pub fn new(levels: BTreeMap<String, SpeakerLevel>, online: BTreeSet<String>) -> Self {
        Self {
            levels,
            online,
            ..Self::default()
        }
    }

    /// Starts a fresh tracking session, keeping only saved levels.
    pub fn reset_tracking(&mut self, online: BTreeSet<String>) {
        self.online = online;
        self.returning.clear();
        self.answered.clear();
        self.silent.clear();
        self.deadline = None;
    }

    /// Arms a wake-settled restore for external displays with saved levels.
    pub fn displays_changed(&mut self, now: Duration, online: BTreeSet<String>) {
        self.returning.extend(
            online
                .difference(&self.online)
                .filter(|uuid| self.levels.contains_key(*uuid))
                .cloned(),
        );
        self.returning.retain(|uuid| online.contains(uuid));
        self.answered.retain(|uuid| online.contains(uuid));
        self.online = online;
        self.silent.clear();
        self.deadline =
            (!self.returning.is_empty()).then(|| now.saturating_add(Brightness::WAKE_SETTLE));
    }

    /// Pauses an armed speaker restore until the next display wake.
    pub fn pause_restore(&mut self) {
        self.deadline = None;
    }

    /// Returns the next speaker restore deadline, if any.
    pub fn next_deadline(&self) -> Option<Duration> {
        self.deadline
    }

    /// Restores returning monitors on the scale each one currently reports.
    pub fn recover(&mut self, now: Duration, bus: &mut impl Ddc) {
        self.recover_while_active(now, bus, &|| false);
    }

    /// Restores saved levels while speaker tracking still owns the operation.
    pub fn recover_while_active(
        &mut self,
        now: Duration,
        bus: &mut impl Ddc,
        cancelled: &impl Fn() -> bool,
    ) {
        if self.deadline.is_none_or(|deadline| deadline > now) {
            return;
        }
        self.deadline = None;
        if cancelled() {
            return;
        }
        bus.discover();
        for uuid in std::mem::take(&mut self.returning) {
            if cancelled() {
                break;
            }
            let Some(level) = self.levels.get(&uuid) else {
                continue;
            };
            let Some((_, maximum)) = ddc::read_while(bus, &uuid, Vcp::Volume, 3, cancelled).1
            else {
                continue;
            };
            let has_mute = ddc::read_while(bus, &uuid, Vcp::Mute, 1, cancelled)
                .1
                .is_some();
            if !cancelled()
                && bus.send(
                    &uuid,
                    &ddc_write(
                        Vcp::Volume,
                        ddc_value(f64::from(level.volume.get()), maximum),
                    ),
                )
                && has_mute
                && !cancelled()
            {
                bus.send(&uuid, &ddc_write(Vcp::Mute, mute_value(level.muted)));
            }
        }
    }

    /// Attempts the CoreAudio fallback on the matching external monitor.
    pub fn apply(
        &mut self,
        action: AudioAction,
        output_name: &str,
        screens: &[Screen],
        bus: &mut impl Ddc,
    ) -> Option<SpeakerChange> {
        self.apply_while_active(action, output_name, screens, bus, &|| false)
    }

    pub(super) fn apply_while_active(
        &mut self,
        action: AudioAction,
        output_name: &str,
        screens: &[Screen],
        bus: &mut impl Ddc,
        cancelled: &impl Fn() -> bool,
    ) -> Option<SpeakerChange> {
        if cancelled() {
            return None;
        }
        if !matches!(action, AudioAction::MediaMute | AudioAction::Step(..)) {
            return None;
        }
        let uuid = speaker_target(output_name, screens)?;
        if self.silent.contains(uuid) {
            return None;
        }
        if !bus.has_link(uuid) {
            bus.discover();
        }
        if !bus.has_link(uuid) {
            if !cancelled() {
                self.silent.insert(uuid.to_owned());
            }
            return None;
        }
        let Some(volume) = ddc::read_while(bus, uuid, Vcp::Volume, 3, cancelled).1 else {
            if !cancelled() && !self.answered.contains(uuid) {
                self.silent.insert(uuid.to_owned());
            }
            return None;
        };
        self.answered.insert(uuid.to_owned());
        let attempts = if action == AudioAction::MediaMute || volume.0 == 0 {
            3
        } else {
            1
        };
        let mute = ddc::read_while(bus, uuid, Vcp::Mute, attempts, cancelled).1;
        if cancelled() {
            return None;
        }
        let plan = plan(action, volume, mute, self.levels.get(uuid).copied())?;
        let wrote = |code: Vcp| plan.packets.iter().any(|packet| packet[2] == code as u8);
        if cancelled() {
            return None;
        }
        let mut did_write = false;
        let sent = plan.packets.iter().all(|packet| {
            let sent = !cancelled() && bus.send(uuid, packet);
            did_write |= sent;
            sent
        });
        let mut applied = plan.level;
        if let Some(landing) = plan.landing {
            let landed = sent && {
                let volume = ddc::read_while(bus, uuid, Vcp::Volume, 3, cancelled).1;
                let mute = ddc::read_while(bus, uuid, Vcp::Mute, 3, cancelled).1;
                volume.is_some_and(|(current, _)| current == landing)
                    && mute.is_some_and(|reply| {
                        muted(reply.0) == Some(false) || unmutes_leaving_zero(reply)
                    })
            };
            if !landed {
                if did_write && !bus.send(uuid, &ddc_write(Vcp::Mute, mute_value(true))) {
                    bus.send(uuid, &ddc_write(Vcp::Volume, 0));
                }
                return None;
            }
        } else {
            if !sent {
                return None;
            }
            if wrote(Vcp::Volume) {
                let (actual, maximum) = ddc::read_while(bus, uuid, Vcp::Volume, 3, cancelled).1?;
                if actual == volume.0 {
                    return None;
                }
                applied.volume = Fraction(ddc_share(actual, maximum) as f32);
            }
            if wrote(Vcp::Mute) {
                let (actual, _) = ddc::read_while(bus, uuid, Vcp::Mute, 3, cancelled).1?;
                if muted(actual) != Some(applied.muted) {
                    return None;
                }
            }
        }
        if cancelled() {
            return None;
        }
        self.levels.insert(uuid.to_owned(), applied);
        Some(SpeakerChange {
            uuid: uuid.to_owned(),
            level: applied,
        })
    }
}
