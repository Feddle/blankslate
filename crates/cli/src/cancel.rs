//! Ctrl-C (and SIGTERM, SIGHUP) as a counter the wipe loop polls. Only `main` installs the handler; tests build a
//! token and trip it from a hook, so no test raises a signal.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicUsize>);

impl CancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// One more request to cancel.
    pub fn trip(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    /// How many times cancelling was requested.
    #[must_use]
    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn is_set(&self) -> bool {
        self.count() > 0
    }

    /// Trips the token on SIGINT, SIGTERM and SIGHUP. Call once, from `main`.
    ///
    /// # Errors
    /// If a handler is already installed or the OS refuses.
    pub fn install(&self) -> Result<(), ctrlc::Error> {
        let token = self.clone();
        ctrlc::set_handler(move || token.trip())
    }
}
