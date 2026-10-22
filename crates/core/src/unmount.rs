//! Unmounting a removable device (PRD §5.2). [`Platform::unmount`] knows no verdicts, so the one rule lives here: a
//! protected device (the system disk, swap, the disk blankslate runs from) is never touched, whoever asks.

use std::fmt;

use crate::classify::classify;
use crate::error::Error;
use crate::model::{Device, Reason, Verdict};
use crate::platform::Platform;
use crate::snapshot::SystemSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnmountError {
    /// The gate calls the device protected, so nothing is unmounted.
    Refused(Reason),
    /// The platform failed; `Error::NotAuthorised` means polkit said no.
    Platform(Error),
}

impl fmt::Display for UnmountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnmountError::Refused(reason) => write!(f, "refused: the device is protected ({reason:?})"),
            UnmountError::Platform(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for UnmountError {}

/// Unmounts `device` (found in `snapshot`) unless its verdict is `Protected`. Returns the mount points released; an
/// empty list means nothing was mounted.
///
/// # Errors
/// [`UnmountError::Refused`] for a protected device, [`UnmountError::Platform`] when the platform fails.
pub fn unmount_device<P: Platform>(
    platform: &P,
    snapshot: &SystemSnapshot,
    device: &Device,
) -> Result<Vec<String>, UnmountError> {
    if let Verdict::Protected { reason } = classify(snapshot, device) {
        return Err(UnmountError::Refused(reason));
    }
    platform.unmount(device).map_err(UnmountError::Platform)
}
