//! Cancel requests as a shared counter plus a queue of single jobs, which the run loop polls. Front ends trip it
//! (Ctrl-C, a Cancel button); tests trip it from a hook, so no test raises a signal.
//!
//! `trip` cancels every job and stays set: a front end uses a fresh token per batch. `cancel_job` queues one job id;
//! [`Session::run_batch`](super::Session::run_batch) empties the queue when it starts and when it ends, so a late
//! request for one batch's job never reaches the next batch's job with the same id.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::protocol::JobId;

#[derive(Debug, Default)]
struct Inner {
    count: AtomicUsize,
    jobs: Mutex<Vec<JobId>>,
}

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<Inner>);

impl CancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// One more request to cancel every job.
    pub fn trip(&self) {
        self.0.count.fetch_add(1, Ordering::SeqCst);
    }

    /// How many times cancelling everything was requested.
    #[must_use]
    pub fn count(&self) -> usize {
        self.0.count.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn is_set(&self) -> bool {
        self.count() > 0
    }

    /// Asks for one job to be cancelled. A job that already ended, or an id the batch does not have, is ignored.
    pub fn cancel_job(&self, id: JobId) {
        self.jobs().push(id);
    }

    /// Takes the queued job ids, oldest first, without duplicates.
    #[must_use]
    pub fn take_jobs(&self) -> Vec<JobId> {
        let mut taken: Vec<JobId> = Vec::new();
        for id in self.jobs().drain(..) {
            if !taken.contains(&id) {
                taken.push(id);
            }
        }
        taken
    }

    /// Drops every queued job id.
    pub fn clear_jobs(&self) {
        self.jobs().clear();
    }

    fn jobs(&self) -> std::sync::MutexGuard<'_, Vec<JobId>> {
        self.0.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trip_counts_and_stays_set() {
        let t = CancelToken::new();
        assert!(!t.is_set());
        t.trip();
        t.clone().trip();
        assert_eq!(t.count(), 2);
        assert!(t.is_set());
    }

    #[test]
    fn jobs_queue_in_order_without_duplicates_and_clear() {
        let t = CancelToken::new();
        t.cancel_job(3);
        t.clone().cancel_job(1);
        t.cancel_job(3);
        assert_eq!(t.take_jobs(), [3, 1]);
        assert_eq!(t.take_jobs(), Vec::<JobId>::new());
        t.cancel_job(2);
        t.clear_jobs();
        assert_eq!(t.take_jobs(), Vec::<JobId>::new());
        assert!(!t.is_set(), "a job cancel is not a cancel of everything");
    }
}
