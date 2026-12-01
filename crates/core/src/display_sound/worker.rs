// Ported shutdown serialization from Vorssaint Utils,
// Sources/Vorssaint/Services/Display/BrightnessService.swift, 89d2626, GPL-3.0-or-later.

use std::{
    sync::{
        Mutex, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::{Brightness, DisplayHardware};

/// Serializes brightness and DDC speaker operations on the same display backend.
#[derive(Debug)]
pub struct DisplayWorker<H: DisplayHardware> {
    state: Mutex<(Brightness, H)>,
    closed: AtomicBool,
}

impl<H: DisplayHardware + Default> Default for DisplayWorker<H> {
    fn default() -> Self {
        Self::new(H::default())
    }
}

impl<H: DisplayHardware> DisplayWorker<H> {
    /// Creates a worker with the supplied hardware backend.
    pub fn new(hardware: H) -> Self {
        Self {
            state: Mutex::new((Brightness::default(), hardware)),
            closed: AtomicBool::new(false),
        }
    }

    /// Runs one display transaction. Work that was in flight at quit gives back its gamma curves.
    pub fn transact<T>(&self, action: impl FnOnce(&mut Brightness, &mut H) -> T) -> Option<T> {
        let mut state = self.state.lock().ok()?;
        let (brightness, hardware) = &mut *state;
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        let result = action(brightness, hardware);
        if self.closed.load(Ordering::Acquire) {
            brightness.restore_all(hardware);
            return None;
        }
        Some(result)
    }

    /// Closes the worker and restores gamma, waiting at most the source's quit interval for a lock.
    pub fn restore_before_exit(&self) {
        let deadline = Instant::now() + Brightness::QUIT_WAIT;
        self.close(|| {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
            true
        });
    }

    pub(super) fn close(&self, mut wait: impl FnMut() -> bool) {
        self.closed.store(true, Ordering::Release);
        loop {
            match self.state.try_lock() {
                Ok(mut state) => {
                    let (brightness, hardware) = &mut *state;
                    brightness.restore_all(hardware);
                    return;
                }
                Err(TryLockError::WouldBlock) if wait() => {}
                Err(_) => return,
            }
        }
    }

    #[cfg(test)]
    pub(super) fn inspect_hardware(&self, inspect: impl FnOnce(&H)) {
        inspect(&self.state.lock().unwrap().1);
    }
}

impl<H: DisplayHardware> Drop for DisplayWorker<H> {
    fn drop(&mut self) {
        // Exclusive access means no transaction is in flight.
        if let Ok((brightness, hardware)) = self.state.get_mut()
            && brightness.has_restore_debt()
        {
            brightness.restore_all(hardware);
        }
    }
}
