//! The helper's device layer and wipe engine (PRD §3.3, §5.4, §6.1, §6.2).
//!
//! `raw` is the only place that touches a block device (invariants 1 and 2); `engine` is pure logic over
//! the `raw::RawDevice` trait, so every wipe path runs against the fakes in `testkit`.

// Constructors and getters here are used for their value by construction; per-item `#[must_use]` adds noise.
#![allow(clippy::must_use_candidate, clippy::return_self_not_must_use)]

pub mod engine;
pub mod gate;
pub mod raw;
pub mod session;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
pub mod wire;
