//! Grants one worker lease across Dictation, HTTP, and downloads.

use std::num::NonZeroU32;

use crate::{
    DictationDestination, DictationPhase, DictationSession, DictationToken, MAX_DICTATION_SAMPLES,
    PendingHttp,
};

/// Identifies a speech job from submission through its terminal event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobId(u64);

impl JobId {
    /// Returns the job number carried by the worker protocol.
    #[must_use]
    pub fn wire(self) -> u64 {
        self.0
    }
}

/// Changes when Dictation takes priority, invalidating earlier work.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Generation(u64);

impl Generation {
    /// Returns the generation carried by the worker protocol.
    #[must_use]
    pub fn wire(self) -> u64 {
        self.0
    }
}

/// Identifies the caller that owns a grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Client {
    /// A Dictation job for the given capture session.
    Dictation(DictationToken),
    /// A local transcription server request.
    Http,
    /// A download transcription.
    Download,
}

/// A grant for one inference job in one worker process.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lease {
    id: JobId,
    generation: Generation,
    client: Client,
    worker_pid: NonZeroU32,
}

impl Lease {
    /// Identifies the job this worker may run.
    #[must_use]
    pub fn id(self) -> JobId {
        self.id
    }

    /// Identifies the arbitration generation at the time of the grant.
    #[must_use]
    pub fn generation(self) -> Generation {
        self.generation
    }

    /// Identifies the grant's owner.
    #[must_use]
    pub fn client(self) -> Client {
        self.client
    }

    /// Identifies the process authorised to run this job.
    #[must_use]
    pub fn worker_pid(self) -> NonZeroU32 {
        self.worker_pid
    }

    /// Checks the 4,800,000-sample limit for one in-memory mono 16 kHz worker batch.
    ///
    /// The limit covers the whole Dictation capture. HTTP uploads can hold up to
    /// one hour of audio and are decoded in bounded batches.
    #[must_use]
    pub fn accepts_audio(self, samples: &[f32]) -> bool {
        samples.len() <= MAX_DICTATION_SAMPLES
    }
}

/// Speech is reserved, already in use, or has a full HTTP queue.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("speech is busy")]
pub struct Busy;

/// The host's paste target check immediately before delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PasteTarget {
    /// The current app and available focused element match the captured target.
    Matches,
    /// The original target is missing or has changed.
    Changed,
}

/// Authority to consider delivering the result of an acknowledged job.
#[derive(Debug)]
pub struct Completion(Lease);

impl Completion {
    /// Checks whether this result still belongs to the current speech generation.
    #[must_use]
    pub fn is_current(&self, speech: &Coordinator) -> bool {
        self.0.generation == speech.generation
            && match self.0.client {
                Client::Dictation(token) => {
                    speech.dictation == Some((token, DictationJob::Complete))
                }
                Client::Http | Client::Download => true,
            }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DictationJob {
    Reserved,
    Running,
    Complete,
}

#[derive(Debug)]
struct Active {
    lease: Lease,
    cancelled: bool,
}

/// Host-owned arbitration for one speech worker at a time. Workers receive only a grant.
#[derive(Debug, Default)]
pub struct Coordinator {
    generation: Generation,
    next_job: u64,
    dictation: Option<(DictationToken, DictationJob)>,
    active: Option<Active>,
    http: PendingHttp<JobId>,
}

impl Coordinator {
    /// Reserves speech at capture start and returns the grant the host must cancel, if any.
    ///
    /// # Errors
    ///
    /// Returns [Busy] when another Dictation session is recording or transcribing.
    pub fn reserve_dictation(&mut self, token: DictationToken) -> Result<Option<Lease>, Busy> {
        if self.dictation_reserved() {
            return Err(Busy);
        }
        self.generation.0 = self.generation.0.wrapping_add(1);
        self.dictation = Some((token, DictationJob::Reserved));
        let active = self.active.as_ref().map(|job| job.lease);
        Ok(active.and_then(|lease| self.cancel(lease)))
    }

    /// Checks whether this session still owns the right to start one job.
    #[must_use]
    pub fn dictation_waiting(&self, token: DictationToken) -> bool {
        self.dictation == Some((token, DictationJob::Reserved))
    }

    /// Checks whether this capture can start a worker without displacing another grant.
    #[must_use]
    pub fn ready_for_dictation(&self, token: DictationToken) -> bool {
        self.active.is_none() && self.dictation_waiting(token)
    }

    /// Grants the captured session one job after any preempted worker has stopped.
    ///
    /// # Errors
    ///
    /// Returns [Busy] while a worker holds the lease or if the session has no reservation.
    pub fn grant_dictation(
        &mut self,
        token: DictationToken,
        worker_pid: NonZeroU32,
    ) -> Result<Lease, Busy> {
        if !self.ready_for_dictation(token) {
            return Err(Busy);
        }
        self.dictation = Some((token, DictationJob::Running));
        let id = self.next_id();
        Ok(self.grant(id, Client::Dictation(token), worker_pid))
    }

    /// Ends the session's reservation or delivery and returns any worker to cancel.
    pub fn cancel_dictation(&mut self, token: DictationToken) -> Option<Lease> {
        if self.dictation.is_none_or(|(current, _)| current != token) {
            return None;
        }
        self.dictation = None;
        let lease = self.active.as_ref()?.lease;
        if lease.client == Client::Dictation(token) && lease.generation == self.generation {
            return self.cancel(lease);
        }
        None
    }

    /// Queues a validated HTTP request and returns its job ID.
    ///
    /// # Errors
    ///
    /// Returns [Busy] if the queue is full or Dictation or downloads own speech.
    pub fn queue_http(&mut self) -> Result<JobId, Busy> {
        if self.dictation_reserved()
            || self
                .active
                .as_ref()
                .is_some_and(|job| job.lease.client != Client::Http)
        {
            return Err(Busy);
        }
        let id = self.next_id();
        self.http.push(id).map_err(|_| Busy)?;
        Ok(id)
    }

    /// Withdraws a queued HTTP request. For an active request, the host cancels its grant.
    pub fn withdraw_http(&mut self, id: JobId) -> bool {
        self.http.remove(|job| *job == id).is_some()
    }

    /// Checks whether this request is next and can start a worker.
    #[must_use]
    pub fn ready_for_http(&self, id: JobId) -> bool {
        !self.dictation_reserved() && self.active.is_none() && self.http.front() == Some(&id)
    }

    /// Grants the oldest waiting HTTP request when speech is free.
    pub fn grant_http(&mut self, worker_pid: NonZeroU32) -> Option<Lease> {
        if self.dictation_reserved() || self.active.is_some() {
            return None;
        }
        let id = self.http.pop()?;
        Some(self.grant(id, Client::Http, worker_pid))
    }

    /// Checks speech availability before a download starts preparing its model.
    ///
    /// # Errors
    ///
    /// Returns [Busy] while speech is reserved or HTTP work is waiting.
    pub fn prepare_download(&self) -> Result<Generation, Busy> {
        if self.dictation_reserved() || self.active.is_some() || !self.http.is_empty() {
            return Err(Busy);
        }
        Ok(self.generation)
    }

    /// Grants a download if its preparation is still current and speech is free.
    ///
    /// # Errors
    ///
    /// Returns [Busy] if the preparation was superseded or speech is taken.
    pub fn grant_download(
        &mut self,
        prepared: Generation,
        worker_pid: NonZeroU32,
    ) -> Result<Lease, Busy> {
        if self.prepare_download()? != prepared {
            return Err(Busy);
        }
        let id = self.next_id();
        Ok(self.grant(id, Client::Download, worker_pid))
    }

    /// Marks the grant cancelled and returns it once for the host to signal its worker.
    pub fn cancel(&mut self, lease: Lease) -> Option<Lease> {
        let active = self.active.as_mut()?;
        if active.lease != lease || active.cancelled {
            return None;
        }
        active.cancelled = true;
        Some(lease)
    }

    /// Releases a grant on a terminal success acknowledgement and discards stale results.
    pub fn completed(&mut self, lease: Lease) -> Option<Completion> {
        let active = self.release(lease)?;
        if active.cancelled || lease.generation != self.generation {
            return None;
        }
        if let Client::Dictation(token) = lease.client {
            self.dictation = Some((token, DictationJob::Complete));
        }
        Some(Completion(lease))
    }

    /// Releases only the matching grant on a terminal stop acknowledgement or confirmed death.
    pub fn worker_stopped(&mut self, lease: Lease) -> bool {
        self.release(lease).is_some()
    }

    /// Checks the session, generation and current paste target at the point of delivery.
    #[must_use]
    pub fn dictation_delivery(
        &self,
        result: &Completion,
        session: &DictationSession,
        destination: DictationDestination,
        target: PasteTarget,
    ) -> Option<DictationDestination> {
        let Client::Dictation(token) = result.0.client else {
            return None;
        };
        if !result.is_current(self)
            || !session.current(token)
            || session.phase() != Some(DictationPhase::Transcribing)
        {
            return None;
        }
        if target == PasteTarget::Changed {
            return destination.copies().then_some(DictationDestination::Copy);
        }
        Some(destination)
    }

    fn dictation_reserved(&self) -> bool {
        self.dictation
            .is_some_and(|(_, job)| job != DictationJob::Complete)
    }

    fn next_id(&mut self) -> JobId {
        self.next_job = self.next_job.wrapping_add(1);
        JobId(self.next_job)
    }

    fn grant(&mut self, id: JobId, client: Client, worker_pid: NonZeroU32) -> Lease {
        let lease = Lease {
            id,
            generation: self.generation,
            client,
            worker_pid,
        };
        self.active = Some(Active {
            lease,
            cancelled: false,
        });
        lease
    }

    fn release(&mut self, lease: Lease) -> Option<Active> {
        if self.active.as_ref()?.lease != lease {
            return None;
        }
        if matches!(lease.client, Client::Dictation(_)) && self.generation == lease.generation {
            self.dictation = None;
        }
        self.active.take()
    }
}

#[cfg(test)]
mod tests;
