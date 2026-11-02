//! Core of blankslate: device model, discovery and classification.
//!
//! Discovery is pure over a [`SystemSnapshot`] (invariant 4): [`platform::Platform::snapshot`] reads the OS,
//! [`discover`], [`empty_slots`] and [`classify`] do not.

pub mod classify;
pub mod confirm;
pub mod discover;
pub mod error;
pub mod history;
pub mod jobs;
pub mod model;
pub mod platform;
pub mod protocol;
pub mod run;
pub mod scrub;
pub mod snapshot;
pub mod unmount;
mod walk;

pub use classify::classify;
pub use discover::{discover, empty_slots};
pub use error::{Error, Result};
pub use model::{
    Block, Device, EmptySlot, Fingerprint, FingerprintDiff, Holder, HolderKind, Media, OpenProcess, Partition,
    PlatformDetail, Reason, Transport, Verdict, VirtualKind, Warning, display_tag, size_label,
};
pub use snapshot::{BtrfsFs, DmInfo, DmKind, MdInfo, MountEntry, OpenBy, SnapBlock, SystemSnapshot};
