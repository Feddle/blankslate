//! The read-only first version of the safety gate (PRD §5.1). Pure over a snapshot; the UI renders its verdicts
//! and never decides (invariant 3).
//!
//! `Candidate` needs positive evidence: a USB or SD transport, media present, writable, and no essential mount.
//! Anything else, including anything not understood, is `Protected`.
//!
//! **Known gap, closed in M1:** device-mapper, LVM, LUKS and md stacks are not walked (the holders are in the
//! snapshot, unused). A USB stick that carries a LUKS/LVM root, or part of one, is still `Candidate` here; the
//! `luks-root-on-usb` fixture pins that result and M1's holder walk must flip it.

use crate::model::{Device, Reason, Transport, Verdict};
use crate::snapshot::SystemSnapshot;

/// Classifies a whole disk returned by [`crate::discover`]. Partitions are never classified separately.
#[must_use]
pub fn classify(snapshot: &SystemSnapshot, device: &Device) -> Verdict {
    let protect = |reason| Verdict::Protected { reason };
    let transport = &device.fingerprint.transport;

    if let Some(mounts) = snapshot.system_disks().remove(&device.platform.kernel_name) {
        return protect(Reason::SystemDisk { mounts });
    }
    if let Transport::Virtual { virtual_kind } = transport {
        return protect(Reason::Virtual {
            virtual_kind: virtual_kind.clone(),
        });
    }
    if !transport.is_removable_class() {
        return protect(Reason::NotRemovable {
            transport: transport.clone(),
        });
    }
    if device.fingerprint.capacity_bytes == 0 {
        return protect(Reason::NoMedium);
    }
    if device.read_only {
        return protect(Reason::ReadOnly);
    }
    Verdict::Candidate
}
