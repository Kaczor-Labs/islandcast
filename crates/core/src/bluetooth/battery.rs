//! When a low battery shows a notice: at or under the threshold, gone again only at
//! [`CLEAR_MARGIN`] above it, and away for [`SNOOZE`] once dismissed unless the battery
//! recovers first.

use std::collections::BTreeMap;
use std::time::Duration;

use super::{Accessory, CLEAR_MARGIN, SNOOZE, Settings};

/// The notice an accessory's low battery shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LowBattery {
    pub id: String,
    pub name: String,
    pub level: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Low,
    /// Dismissed until the given time.
    Snoozed(Duration),
}

/// Each accessory's low-battery state, by id. An accessory that is not low has none.
#[derive(Clone, Debug, Default)]
pub struct Watch(BTreeMap<String, State>);

impl Watch {
    /// Takes in what the accessories report at `now` and returns the notice to show: the
    /// connected accessory with the lowest battery among those that are low and not dismissed.
    pub fn update(
        &mut self,
        accessories: &[Accessory],
        settings: &Settings,
        now: Duration,
    ) -> Option<LowBattery> {
        // A due snooze ends here, even for an accessory that reports no level or has left, so
        // its timer is not due again.
        for state in self.0.values_mut() {
            if matches!(state, State::Snoozed(until) if now >= *until) {
                *state = State::Low;
            }
        }
        let threshold = settings.threshold();
        let mut shown: Option<LowBattery> = None;
        for accessory in accessories {
            let Some(level) = accessory.levels.lowest() else {
                continue;
            };
            let state = if level >= threshold.saturating_add(CLEAR_MARGIN) {
                None
            } else {
                match self.0.get(&accessory.id) {
                    Some(State::Snoozed(until)) if now < *until => Some(State::Snoozed(*until)),
                    Some(_) => Some(State::Low),
                    None => (level <= threshold).then_some(State::Low),
                }
            };
            match state {
                Some(state) => self.0.insert(accessory.id.clone(), state),
                None => self.0.remove(&accessory.id),
            };
            if state == Some(State::Low)
                && accessory.connected
                && shown.as_ref().is_none_or(|shown| level < shown.level)
            {
                shown = Some(LowBattery {
                    id: accessory.id.clone(),
                    name: accessory.name.clone(),
                    level,
                });
            }
        }
        shown.filter(|_| settings.bluetooth_battery_notice_enabled)
    }

    /// Dismisses the accessory's notice at `now` for [`SNOOZE`].
    pub fn dismiss(&mut self, id: &str, now: Duration) {
        if let Some(state @ State::Low) = self.0.get_mut(id) {
            *state = State::Snoozed(now + SNOOZE);
        }
    }

    /// When the first dismissed notice may come back, so one timer can look again then.
    pub fn next_wake(&self) -> Option<Duration> {
        self.0
            .values()
            .filter_map(|state| match state {
                State::Snoozed(until) => Some(*until),
                State::Low => None,
            })
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Levels, SNOOZE};
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn mouse(level: u8, connected: bool) -> Accessory {
        Accessory {
            id: "aa:bb:cc:dd:ee:01".into(),
            name: "Mouse".into(),
            connected,
            levels: Levels::from_reported(level, 0, 0, 0),
        }
    }

    fn level(notice: Option<LowBattery>) -> Option<u8> {
        notice.map(|notice| notice.level)
    }

    #[test]
    fn a_notice_shows_at_the_threshold_and_goes_only_five_points_above_it() {
        let (mut watch, settings) = (Watch::default(), Settings::default());
        assert_eq!(
            level(watch.update(&[mouse(21, true)], &settings, HOUR)),
            None
        );
        assert_eq!(
            level(watch.update(&[mouse(20, true)], &settings, HOUR)),
            Some(20)
        );
        // Charging a little hovers around the threshold without clearing.
        assert_eq!(
            level(watch.update(&[mouse(24, true)], &settings, HOUR)),
            Some(24)
        );
        assert_eq!(
            level(watch.update(&[mouse(25, true)], &settings, HOUR)),
            None
        );
        assert_eq!(
            level(watch.update(&[mouse(22, true)], &settings, HOUR)),
            None
        );
        assert_eq!(
            level(watch.update(&[mouse(19, true)], &settings, HOUR)),
            Some(19)
        );
    }

    #[test]
    fn a_dismissed_notice_returns_after_four_hours_or_clears_when_the_battery_recovers() {
        let (mut watch, settings) = (Watch::default(), Settings::default());
        let start = HOUR;
        assert!(watch.update(&[mouse(15, true)], &settings, start).is_some());
        watch.dismiss("aa:bb:cc:dd:ee:01", start);
        assert_eq!(watch.next_wake(), Some(start + SNOOZE));
        assert_eq!(
            watch.update(&[mouse(12, true)], &settings, start + HOUR),
            None
        );
        assert_eq!(
            level(watch.update(&[mouse(10, true)], &settings, start + SNOOZE)),
            Some(10)
        );
        assert_eq!(watch.next_wake(), None);

        watch.dismiss("aa:bb:cc:dd:ee:01", start + SNOOZE);
        // Charged past the margin: the snooze is over, and the next low shows at once.
        assert_eq!(
            watch.update(&[mouse(30, true)], &settings, start + SNOOZE),
            None
        );
        assert_eq!(watch.next_wake(), None);
        let later = start + SNOOZE + HOUR;
        assert_eq!(
            level(watch.update(&[mouse(18, true)], &settings, later)),
            Some(18)
        );
    }

    #[test]
    fn only_connected_accessories_show_the_lowest_first_and_none_while_switched_off() {
        let mut watch = Watch::default();
        let mut settings = Settings::default();
        let buds = Accessory {
            id: "aa:bb:cc:dd:ee:02".into(),
            name: "Buds".into(),
            connected: true,
            levels: Levels::from_reported(0, 30, 8, 2),
        };
        let shown = watch.update(&[mouse(5, false), buds.clone()], &settings, HOUR);
        assert_eq!(
            shown,
            Some(LowBattery {
                id: "aa:bb:cc:dd:ee:02".into(),
                name: "Buds".into(),
                level: 8
            })
        );
        assert_eq!(
            level(watch.update(&[mouse(5, true), buds.clone()], &settings, HOUR)),
            Some(5)
        );
        // Dismissed while away, still dismissed when it connects again.
        watch.dismiss("aa:bb:cc:dd:ee:01", HOUR);
        assert_eq!(
            level(watch.update(&[mouse(5, false), buds.clone()], &settings, HOUR)),
            Some(8)
        );
        assert_eq!(
            level(watch.update(&[mouse(5, true), buds.clone()], &settings, HOUR)),
            Some(8)
        );
        settings.bluetooth_battery_notice_enabled = false;
        assert_eq!(watch.update(&[buds], &settings, HOUR), None);
    }

    #[test]
    fn a_snooze_ends_on_time_for_an_accessory_that_reports_no_level_or_left() {
        let (mut watch, settings) = (Watch::default(), Settings::default());
        assert!(watch.update(&[mouse(15, true)], &settings, HOUR).is_some());
        watch.dismiss("aa:bb:cc:dd:ee:01", HOUR);
        let away = Accessory {
            levels: Levels::default(),
            ..mouse(0, false)
        };
        assert_eq!(watch.update(&[away], &settings, HOUR + SNOOZE), None);
        assert_eq!(watch.next_wake(), None, "a fired timer is not due again");
        watch.dismiss("aa:bb:cc:dd:ee:01", HOUR + SNOOZE);
        assert_eq!(watch.update(&[], &settings, HOUR + SNOOZE * 2), None);
        assert_eq!(
            watch.next_wake(),
            None,
            "an unpaired accessory's timer ends too"
        );
        // Still low when it comes back, so the notice returns.
        assert_eq!(
            level(watch.update(&[mouse(15, true)], &settings, HOUR + SNOOZE * 2)),
            Some(15)
        );
    }

    #[test]
    fn a_raised_threshold_catches_a_level_the_old_one_let_pass() {
        let mut watch = Watch::default();
        let mut settings = Settings::default();
        assert_eq!(watch.update(&[mouse(28, true)], &settings, HOUR), None);
        settings.bluetooth_battery_notice_threshold = 30;
        assert_eq!(
            level(watch.update(&[mouse(28, true)], &settings, HOUR)),
            Some(28)
        );
    }
}
