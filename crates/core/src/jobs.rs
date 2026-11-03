//! Turning a confirmed selection into the jobs the helper is asked to run (PRD §5.3, §6.1).
//!
//! Which devices may be wiped is the gate's verdict; this module only reads it ([`admission`]) and never compares a
//! size. The helper re-checks everything on its own snapshot.

use crate::model::{Block, Device, Fingerprint, Verdict};
use crate::protocol::{JobId, JobRequest, Method, Verify};
use serde::{Deserialize, Serialize};
use specta::Type;

/// The verify level a method gets when none is chosen (PRD §13.3): full for the methods that write everything,
/// sampled for the rest. The CLI and the app both take it from here.
#[must_use]
pub fn default_verify(method: Method) -> Verify {
    match method {
        Method::Zero | Method::Random => Verify::Full,
        _ => Verify::Sampled,
    }
}

/// What a verdict means for a wipe request. Also on the wire (`DeviceEntry.admission` in the app), so the UI renders
/// this answer and never derives it from the verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Admission {
    /// Nothing stands in the way.
    Ready,
    /// Only the over-512 GB acknowledgement is missing (PRD §5.2).
    NeedsLargeAck,
    /// A block the user must resolve first (mounted, open), or protected: refused before any confirmation.
    Refused,
}

/// `Blocked` is admitted only when every block is [`Block::LargeNeedsAck`]; any other block, or `Protected`, is refused.
#[must_use]
pub fn admission(verdict: &Verdict) -> Admission {
    match verdict {
        Verdict::Wipeable { .. } => Admission::Ready,
        Verdict::Blocked { blocks, .. }
            if !blocks.is_empty() && blocks.iter().all(|b| matches!(b, Block::LargeNeedsAck { .. })) =>
        {
            Admission::NeedsLargeAck
        }
        Verdict::Blocked { .. } | Verdict::Protected { .. } => Admission::Refused,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// The device does not advertise hardware discard (`queue/discard_max_bytes` is 0).
    DiscardUnsupported { display_tag: String },
    /// A device the gate does not admit was passed to [`plan`].
    NotAdmitted { display_tag: String },
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DiscardUnsupported { display_tag } => {
                write!(f, "{display_tag} does not support hardware discard")
            }
            Self::NotAdmitted { display_tag } => write!(f, "{display_tag} is not wipeable"),
        }
    }
}

impl std::error::Error for PlanError {}

/// One device to wipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub job_id: JobId,
    pub display_tag: String,
    pub fingerprint: Fingerprint,
    pub method: Method,
    pub verify: Verify,
    /// The device needs (and, once planned, has) the large-device acknowledgement.
    pub large: bool,
}

impl Job {
    /// The protocol request. `ack_large` is set only for a device the gate said needs it.
    #[must_use]
    pub fn request(&self) -> JobRequest {
        JobRequest {
            job_id: self.job_id,
            fingerprint: self.fingerprint.clone(),
            method: self.method,
            verify: self.verify,
            ack_large: self.large,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub jobs: Vec<Job>,
}

/// Plans one job per device, numbered from 1 in the order given.
///
/// # Errors
/// [`PlanError::DiscardUnsupported`] for [`Method::Discard`] on a device that does not advertise it;
/// [`PlanError::NotAdmitted`] for a device whose verdict is [`Admission::Refused`].
pub fn plan(devices: &[(&Device, &Verdict)], method: Method, verify: Verify) -> Result<Plan, PlanError> {
    let mut jobs = Vec::with_capacity(devices.len());
    for (i, (device, verdict)) in devices.iter().enumerate() {
        let large = match admission(verdict) {
            Admission::Ready => false,
            Admission::NeedsLargeAck => true,
            Admission::Refused => {
                return Err(PlanError::NotAdmitted {
                    display_tag: device.display_tag.clone(),
                });
            }
        };
        jobs.push(Job {
            job_id: JobId::try_from(i + 1).unwrap_or(JobId::MAX),
            display_tag: device.display_tag.clone(),
            fingerprint: device.fingerprint.clone(),
            method,
            verify,
            large,
        });
    }
    // After every admission, so a refused device is exit 3 whatever its place among the unsupported ones.
    if method == Method::Discard
        && let Some((device, _)) = devices.iter().find(|(d, _)| !d.discard_supported)
    {
        return Err(PlanError::DiscardUnsupported {
            display_tag: device.display_tag.clone(),
        });
    }
    Ok(Plan { jobs })
}
