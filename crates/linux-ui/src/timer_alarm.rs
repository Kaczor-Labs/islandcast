use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use islandcast_core::alarm::{Alarm, Alarms, Clock as AlarmClock, Spec as AlarmSpec};
use islandcast_core::timer::{Spec as TimerSpec, State as TimerState, Timer};

use crate::settings_store::atomic_write_private;

pub struct SystemAlarmClock;

impl AlarmClock for SystemAlarmClock {
    fn now(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    }

    fn offset(&self, unix: i64) -> i32 {
        local_utc_offset(unix)
    }
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn local_utc_offset(unix: i64) -> i32 {
    glib::DateTime::from_unix_local(unix)
        .map(|dt| (dt.utc_offset().as_seconds()) as i32)
        .unwrap_or(0)
}

#[cfg(not(all(target_os = "linux", feature = "gtk")))]
pub fn local_utc_offset(_unix: i64) -> i32 {
    0
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdvanceEvents {
    pub timer_finished_label: Option<String>,
    pub alarm_rang_title: Option<String>,
}

/// Coordinates the countdown timer and wall-clock alarms on a single earliest deadline,
/// tracking wall-clock deltas across suspend/resume (`PrepareForSleep`).
pub struct TimerAlarmState {
    pub timer: Timer,
    pub alarms: Alarms,
    alarms_path: Option<PathBuf>,
    timer_clock_base: Duration,
    last_wall_secs: i64,
}

impl TimerAlarmState {
    pub fn open(alarms_path: PathBuf, clock: &impl AlarmClock) -> Self {
        Self::open_optional(Some(alarms_path), clock)
    }

    pub fn open_optional(alarms_path: Option<PathBuf>, clock: &impl AlarmClock) -> Self {
        let stored: Vec<Alarm> = alarms_path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let alarms = Alarms::new(stored, clock);
        Self {
            timer: Timer::default(),
            alarms,
            alarms_path,
            timer_clock_base: Duration::ZERO,
            last_wall_secs: clock.now(),
        }
    }

    /// Monotonic-plus-sleep clock in `Duration` so a timer keeps accurate time across suspend.
    pub fn timer_now(&mut self, clock: &impl AlarmClock) -> Duration {
        let wall = clock.now();
        let delta = wall.saturating_sub(self.last_wall_secs);
        if delta > 0 {
            self.timer_clock_base = self
                .timer_clock_base
                .saturating_add(Duration::from_secs(delta as u64));
        }
        self.last_wall_secs = wall;
        self.timer_clock_base
    }

    pub fn start_timer(&mut self, spec: TimerSpec, clock: &impl AlarmClock) {
        let now = self.timer_now(clock);
        self.timer.start(spec, now);
    }

    pub fn toggle_timer(&mut self, clock: &impl AlarmClock) {
        let now = self.timer_now(clock);
        self.timer.toggle(now);
    }

    pub fn add_minute(&mut self, clock: &impl AlarmClock) {
        let now = self.timer_now(clock);
        self.timer.add_minute(now);
    }

    pub fn reset_timer(&mut self, clock: &impl AlarmClock) {
        let now = self.timer_now(clock);
        self.timer.reset(now);
    }

    pub fn stop_timer(&mut self) {
        self.timer.stop();
    }

    pub fn add_alarm(&mut self, spec: AlarmSpec, clock: &impl AlarmClock) -> Result<u64, String> {
        let id = self.alarms.add(spec, clock).map_err(|e| e.to_string())?;
        let _ = self.save_alarms();
        Ok(id)
    }

    pub fn set_alarm_enabled(&mut self, id: u64, enabled: bool, clock: &impl AlarmClock) -> bool {
        let ok = self.alarms.set_enabled(id, enabled, clock);
        if ok {
            let _ = self.save_alarms();
        }
        ok
    }

    pub fn delete_alarm(&mut self, id: u64) -> bool {
        let ok = self.alarms.delete(id);
        if ok {
            let _ = self.save_alarms();
        }
        ok
    }

    pub fn snooze_alarm(&mut self, clock: &impl AlarmClock) -> bool {
        let ok = self.alarms.snooze(clock);
        if ok {
            let _ = self.save_alarms();
        }
        ok
    }

    pub fn dismiss_alarm(&mut self, clock: &impl AlarmClock) -> bool {
        let ok = self.alarms.dismiss(clock);
        if ok {
            let _ = self.save_alarms();
        }
        ok
    }

    /// Advances timer and alarms using `clock` (called at deadline or after `PrepareForSleep(false)`).
    pub fn advance(&mut self, clock: &impl AlarmClock) -> AdvanceEvents {
        let tnow = self.timer_now(clock);
        let mut events = AdvanceEvents::default();
        if self.timer.advance(tnow) {
            events.timer_finished_label = Some(
                self.timer
                    .label()
                    .map(str::to_owned)
                    .unwrap_or_else(|| "Timer finished".to_owned()),
            );
        }
        if self.alarms.advance(clock)
            && let Some(ringing) = self.alarms.ringing()
        {
            let title = match ringing.label() {
                Some(lbl) => format!("Alarm {} — {lbl}", ringing.time()),
                None => format!("Alarm {}", ringing.time()),
            };
            events.alarm_rang_title = Some(title);
            let _ = self.save_alarms();
        }
        events
    }

    /// Earliest deadline across both the running countdown timer and any enabled alarm.
    /// Returns `None` when nothing is running or armed (0 idle wakes!).
    pub fn next_deadline_delay(&mut self, clock: &impl AlarmClock) -> Option<Duration> {
        let tnow = self.timer_now(clock);
        let timer_delay = self.timer.next_expiry(tnow);
        let alarm_delay = self.alarms.next_deadline().map(|unix| {
            let wait = unix.saturating_sub(clock.now()).max(0) as u64;
            Duration::from_secs(wait)
        });
        match (timer_delay, alarm_delay) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    pub fn is_timer_running(&self) -> bool {
        matches!(self.timer.state(), TimerState::Running { .. })
    }

    pub fn pill_summary(&mut self, clock: &impl AlarmClock) -> Option<String> {
        if let Some(ringing) = self.alarms.ringing() {
            return Some(match ringing.label() {
                Some(l) => format!("{} · {l}", ringing.time()),
                None => format!("Alarm {}", ringing.time()),
            });
        }
        let tnow = self.timer_now(clock);
        self.timer.pill_text(tnow).map(|c| c.to_string())
    }

    pub fn next_timer_tick(&mut self, clock: &impl AlarmClock) -> Option<Duration> {
        let tnow = self.timer_now(clock);
        self.timer.next_tick(tnow).filter(|d| !d.is_zero())
    }

    pub fn save_alarms(&self) -> io::Result<()> {
        let Some(path) = self.alarms_path.as_ref() else {
            return Ok(());
        };
        let body = serde_json::to_vec_pretty(self.alarms.list())
            .map_err(|err| io::Error::other(err.to_string()))?;
        atomic_write_private(path, &body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakeClock(Cell<i64>);
    impl AlarmClock for FakeClock {
        fn now(&self) -> i64 {
            self.0.get()
        }
        fn offset(&self, _unix: i64) -> i32 {
            0
        }
    }

    #[test]
    fn single_deadline_and_suspend_resume_advance_accurately() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alarms.json");
        let clock = FakeClock(Cell::new(1_700_000_000));
        let mut state = TimerAlarmState::open(path.clone(), &clock);

        assert_eq!(state.next_deadline_delay(&clock), None);

        // Start a 5-minute timer.
        let spec: TimerSpec = "5m Coffee".parse().unwrap();
        state.start_timer(spec, &clock);
        assert_eq!(
            state.next_deadline_delay(&clock),
            Some(Duration::from_secs(300))
        );

        // Simulate 6 minutes of system suspend (PrepareForSleep(false) wake).
        clock.0.set(1_700_000_360);
        let ev = state.advance(&clock);
        assert_eq!(ev.timer_finished_label.as_deref(), Some("Coffee"));
        assert_eq!(state.next_deadline_delay(&clock), None);

        // Add an alarm and verify persistence on reload.
        let alarm_spec: AlarmSpec = "07:30 Standup".parse().unwrap();
        let id = state.add_alarm(alarm_spec, &clock).unwrap();
        assert!(state.next_deadline_delay(&clock).is_some());

        let reloaded = TimerAlarmState::open(path, &clock);
        assert_eq!(reloaded.alarms.list().len(), 1);
        assert_eq!(reloaded.alarms.list()[0].id(), id);
    }

    #[test]
    fn next_timer_tick_never_returns_zero_duration_at_expiry_boundary() {
        let clock = FakeClock(Cell::new(1_700_000_000));
        let mut state = TimerAlarmState::open_optional(None, &clock);
        let spec: TimerSpec = "5s Tea".parse().unwrap();
        state.start_timer(spec, &clock);
        assert_eq!(state.next_timer_tick(&clock), Some(Duration::from_secs(1)));

        // Advance right to the expiry boundary without calling advance(): must NEVER return 0ms!
        clock.0.set(1_700_000_005);
        assert_ne!(
            state.next_timer_tick(&clock),
            Some(Duration::ZERO),
            "next_timer_tick must never arm a 0ms spin loop at expiry"
        );
        assert_eq!(state.next_timer_tick(&clock), None);
    }
}
