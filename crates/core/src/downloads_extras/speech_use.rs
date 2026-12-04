//! Exclusive speech access and a handoff to user-initiated speech.

use std::sync::{Arc, Condvar, Mutex};

use super::Cancellation;
use super::media::Error;

#[derive(Debug, Default)]
struct State {
    generation: u64,
    user: bool,
    worker: Option<Cancellation>,
}

#[derive(Debug, Default)]
struct Gate {
    state: Mutex<State>,
    released: Condvar,
}

/// Shares one recognizer between download workers and an app-owned speech action.
#[derive(Clone, Debug, Default)]
pub struct SpeechUse(Arc<Gate>);

impl SpeechUse {
    /// Checks availability before any model download or preparation begins.
    pub fn before_preparing(&self) -> Result<u64, Error> {
        let state = self
            .0
            .state
            .lock()
            .expect("speech access state lock poisoned");
        if state.user || state.worker.is_some() {
            return Err(Error::Busy);
        }
        Ok(state.generation)
    }

    /// Acquires the worker slot if no user speech started during preparation.
    pub fn acquire(&self, generation: u64) -> Result<SpeechLease, Error> {
        let mut state = self
            .0
            .state
            .lock()
            .expect("speech access state lock poisoned");
        if state.user || state.worker.is_some() || state.generation != generation {
            return Err(Error::Busy);
        }
        let interrupted = Cancellation::default();
        state.worker = Some(interrupted.clone());
        Ok(SpeechLease {
            gate: self.clone(),
            interrupted,
        })
    }

    /// Gives user speech priority and invalidates any in-flight recognition result.
    pub fn yield_to_user(&self) -> Option<UserSpeech> {
        let mut state = self
            .0
            .state
            .lock()
            .expect("speech access state lock poisoned");
        if state.user {
            return None;
        }
        state.user = true;
        state.generation = state.generation.wrapping_add(1);
        if let Some(worker) = &state.worker {
            worker.cancel();
        }
        Some(UserSpeech(self.clone()))
    }
}

/// A worker's reservation, returned to the gate at the end of one job.
#[derive(Debug)]
pub struct SpeechLease {
    gate: SpeechUse,
    interrupted: Cancellation,
}

impl SpeechLease {
    /// Rejects text that overlapped the start of user speech.
    pub fn check(&self, cancellation: &Cancellation) -> Result<(), Error> {
        if cancellation.is_cancelled() {
            Err(Error::Cancelled)
        } else if self.interrupted.is_cancelled() {
            Err(Error::Busy)
        } else {
            Ok(())
        }
    }
}

impl Drop for SpeechLease {
    fn drop(&mut self) {
        self.gate
            .0
            .state
            .lock()
            .expect("speech access state lock poisoned")
            .worker = None;
        self.gate.0.released.notify_all();
    }
}

/// Keeps new download recognition out while user speech is active.
#[derive(Debug)]
pub struct UserSpeech(SpeechUse);

impl UserSpeech {
    /// Blocks a background caller until the preempted worker has released the model.
    pub fn wait_for_worker(&self) {
        let gate = &*self.0.0;
        let state = gate
            .state
            .lock()
            .expect("speech access state lock poisoned");
        drop(
            gate.released
                .wait_while(state, |state| state.worker.is_some())
                .expect("speech access state lock poisoned"),
        );
    }

    /// User speech can enter the model once the cancelled worker releases it.
    pub fn ready(&self) -> bool {
        self.0
            .0
            .state
            .lock()
            .expect("speech access state lock poisoned")
            .worker
            .is_none()
    }
}

impl Drop for UserSpeech {
    fn drop(&mut self) {
        self.0
            .0
            .state
            .lock()
            .expect("speech access state lock poisoned")
            .user = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_preparation_if_user_speech_started_while_waiting() {
        let gate = SpeechUse::default();
        let pending = gate.before_preparing().unwrap();
        let user = gate.yield_to_user().unwrap();
        assert!(user.ready());
        assert!(matches!(gate.before_preparing(), Err(Error::Busy)));
        drop(user);
        assert!(matches!(gate.acquire(pending), Err(Error::Busy)));
        assert!(gate.acquire(gate.before_preparing().unwrap()).is_ok());
    }

    #[test]
    fn user_gets_priority_and_invalidates_overlapping_recognition() {
        let gate = SpeechUse::default();
        let generation = gate.before_preparing().unwrap();
        let worker = gate.acquire(generation).unwrap();
        assert!(matches!(gate.before_preparing(), Err(Error::Busy)));
        let user = gate.yield_to_user().unwrap();
        assert!(!user.ready());
        assert!(matches!(
            worker.check(&Cancellation::default()),
            Err(Error::Busy)
        ));
        drop(worker);
        assert!(user.ready());
        assert!(matches!(gate.acquire(generation), Err(Error::Busy)));
        drop(user);
        assert!(matches!(gate.acquire(generation), Err(Error::Busy)));
        let next = gate.before_preparing().unwrap();
        assert!(gate.acquire(next).is_ok());
    }
}
