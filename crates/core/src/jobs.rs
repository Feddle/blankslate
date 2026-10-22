//! Turning a confirmed selection into the jobs the helper is asked to run (PRD §5.3, §6.1).
//!
//! Which devices may be wiped is the gate's verdict; this module only reads it ([`admission`]) and never compares a
//! size. The helper re-checks everything on its own snapshot.

use crate::model::{Block, Device, Fingerprint, Verdict};
use crate::protocol::{JobId, JobRequest, Method, Verify};

/// What a verdict means for a wipe request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// No device advertises discard support yet (bs-a2g7).
    DiscardUnsupported,
    /// A device the gate does not admit was passed to [`plan`].
    NotAdmitted { display_tag: String },
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DiscardUnsupported => write!(f, "hardware discard is not supported on any device yet"),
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
/// [`PlanError::DiscardUnsupported`] for [`Method::Discard`]; [`PlanError::NotAdmitted`] for a device whose verdict
/// is [`Admission::Refused`].
pub fn plan(devices: &[(&Device, &Verdict)], method: Method, verify: Verify) -> Result<Plan, PlanError> {
    if method == Method::Discard {
        return Err(PlanError::DiscardUnsupported);
    }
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
    Ok(Plan { jobs })
}
