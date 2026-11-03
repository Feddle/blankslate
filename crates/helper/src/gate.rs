//! The helper's own gate (PRD §5.1.7): it never trusts the caller's verdict or path. It finds the job's device in its
//! own fresh discovery and decides again with the core's `classify`.
//!
//! [`admit`] is the one place that turns a verdict into yes or no. It is an exhaustive `match` with no wildcard arm,
//! so a verdict added to the core is a compile error here, never a silent pass.

use blankslate_core::protocol::Refusal;
use blankslate_core::{Block, Device, Fingerprint, Verdict};

/// Whether a job may proceed on a device with this verdict.
///
/// `Wipeable` passes. `Blocked` passes only when it has at least one block, every block is `LargeNeedsAck` and
/// `ack_large`, the caller's confirmation of a device over 512 GB (PRD §5.2), is true: a mounted or open device is
/// never wiped from under its users. `Protected` is always refused. This is the core's `jobs::admission`, pinned by
/// `tests/gate_agrees.rs`.
///
/// # Errors
/// [`Refusal::NotWipeable`] carrying the helper's own verdict.
pub fn admit(verdict: &Verdict, ack_large: bool) -> Result<(), Refusal> {
    let refuse = || {
        Err(Refusal::NotWipeable {
            verdict: verdict.clone(),
        })
    };
    match verdict {
        Verdict::Wipeable { .. } => Ok(()),
        Verdict::Blocked { blocks, .. } => {
            if ack_large && !blocks.is_empty() && blocks.iter().all(|b| matches!(b, Block::LargeNeedsAck { .. })) {
                Ok(())
            } else {
                refuse()
            }
        }
        Verdict::Protected { .. } => refuse(),
    }
}

/// Finds the device a fingerprint names among the helper's own freshly discovered ones: the index of the one device
/// whose fingerprint matches exactly.
///
/// Without an exact match, a device that is plainly the one meant (same kernel name as `hint`, else the same sysfs path,
/// serial or by-id link) yields [`Refusal::FingerprintDiffers`] naming the first field that differs: the stick was
/// replugged, or swapped, since the caller looked. Otherwise [`Refusal::NoSuchDevice`].
///
/// # Errors
/// [`Refusal::Ambiguous`] if more than one device matches exactly, [`Refusal::FingerprintDiffers`] or
/// [`Refusal::NoSuchDevice`] if none does.
pub fn bind(devices: &[Device], wanted: &Fingerprint, hint: Option<&str>) -> Result<usize, Refusal> {
    let mut exact = devices
        .iter()
        .enumerate()
        .filter(|(_, d)| wanted.matches(&d.fingerprint).is_ok())
        .map(|(i, _)| i);
    match (exact.next(), exact.next()) {
        (Some(i), None) => return Ok(i),
        (Some(_), Some(_)) => return Err(Refusal::Ambiguous),
        (None, _) => {}
    }
    let nearest = hint
        .and_then(|name| devices.iter().find(|d| d.platform.kernel_name == name))
        .or_else(|| devices.iter().find(|d| d.fingerprint.sysfs_path == wanted.sysfs_path))
        .or_else(|| {
            wanted
                .serial
                .as_ref()
                .and_then(|s| devices.iter().find(|d| d.fingerprint.serial.as_ref() == Some(s)))
        })
        .or_else(|| {
            wanted
                .by_id
                .as_ref()
                .and_then(|b| devices.iter().find(|d| d.fingerprint.by_id.as_ref() == Some(b)))
        });
    match nearest {
        Some(d) => match wanted.matches(&d.fingerprint) {
            Err(diff) => Err(Refusal::FingerprintDiffers {
                field: diff.field.to_string(),
            }),
            // Unreachable: an exact match was handled above. Refuse rather than guess.
            Ok(()) => Err(Refusal::Ambiguous),
        },
        None => Err(Refusal::NoSuchDevice),
    }
}
