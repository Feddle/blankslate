//! Progress events (PRD §6.2): per-phase `bytes_done`/`total`, at every phase change and at least every
//! 250 ms between. A dropped receiver never aborts the wipe.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::clock::Clock;
use super::{Event, PROGRESS_EVERY, Phase, Progress};

/// Speed and ETA are computed over roughly this much recent time.
const SPEED_WINDOW: Duration = Duration::from_secs(2);

pub struct Tracker {
    tx: Sender<Event>,
    clock: Arc<dyn Clock>,
    pub phase: Option<Phase>,
    pub bytes_done: u64,
    total: u64,
    last_emit: Duration,
    window: VecDeque<(Duration, u64)>,
}

impl Tracker {
    pub fn new(tx: Sender<Event>, clock: Arc<dyn Clock>) -> Self {
        Self {
            tx,
            clock,
            phase: None,
            bytes_done: 0,
            total: 0,
            last_emit: Duration::ZERO,
            window: VecDeque::new(),
        }
    }

    pub fn begin(&mut self, phase: Phase, total: u64) {
        self.phase = Some(phase);
        self.bytes_done = 0;
        self.total = total;
        self.window.clear();
        self.emit();
    }

    pub fn advance(&mut self, n: u64) {
        self.bytes_done += n;
        self.tick();
    }

    /// Emits when 250 ms have passed since the last event.
    pub fn tick(&mut self) {
        if self.clock.now().saturating_sub(self.last_emit) >= PROGRESS_EVERY {
            self.emit();
        }
    }

    /// Emits the final state of the phase.
    pub fn end(&mut self) {
        self.emit();
    }

    fn emit(&mut self) {
        let Some(phase) = self.phase else { return };
        let now = self.clock.now();
        self.last_emit = now;
        self.window.push_back((now, self.bytes_done));
        while self.window.len() > 2 && now.saturating_sub(self.window[1].0) >= SPEED_WINDOW {
            self.window.pop_front();
        }
        let (t0, b0) = self.window[0];
        let dt = now.saturating_sub(t0).as_secs_f64();
        let moved = self.bytes_done.saturating_sub(b0);
        let speed = if dt > 0.0 {
            // Display-grade arithmetic: precision loss above 2^52 bytes is irrelevant.
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss
            )]
            let v = (moved as f64 / dt) as u64;
            v
        } else {
            0
        };
        let eta_s = (speed > 0).then(|| self.total.saturating_sub(self.bytes_done) / speed);
        // Ignored on purpose: a dropped receiver must not stop the wipe.
        let _ = self.tx.send(Event::Progress(Progress {
            bytes_done: self.bytes_done,
            total: self.total,
            phase,
            speed_bps: speed,
            eta_s,
        }));
    }
}
