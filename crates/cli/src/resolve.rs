//! Finds one device from what the user typed (PRD §8): a by-id path, a display-tag suffix, a serial or a kernel name.
//! Pure over a [`DeviceList`]. A kernel name only *looks up* a device; confirmations still use the tag.

use crate::list::{DeviceList, Entry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    NotFound(String),
    /// The display tags of every device the query matched.
    Ambiguous {
        query: String,
        matches: Vec<String>,
    },
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResolveError::NotFound(q) => write!(f, "no device matches \"{q}\""),
            ResolveError::Ambiguous { query, matches } => {
                write!(
                    f,
                    "\"{query}\" matches {} devices: {}",
                    matches.len(),
                    matches.join("; ")
                )
            }
        }
    }
}

impl std::error::Error for ResolveError {}

fn matches(entry: &Entry, query: &str) -> bool {
    let d = &entry.device;
    let tag_suffix = query.trim_start_matches(['.', '…']);
    d.fingerprint.by_id.as_deref() == Some(query)
        || d.fingerprint.serial.as_deref() == Some(query)
        || d.platform.kernel_name == query.strip_prefix("/dev/").unwrap_or(query)
        || (!tag_suffix.is_empty() && d.display_tag.to_lowercase().ends_with(&tag_suffix.to_lowercase()))
}

/// # Errors
/// [`ResolveError::NotFound`] when nothing matches, [`ResolveError::Ambiguous`] when more than one device does.
pub fn resolve<'a>(list: &'a DeviceList, query: &str) -> Result<&'a Entry, ResolveError> {
    let mut found = list
        .removable
        .iter()
        .chain(&list.protected)
        .filter(|e| matches(e, query));
    match (found.next(), found.next()) {
        (None, _) => Err(ResolveError::NotFound(query.to_string())),
        (Some(only), None) => Ok(only),
        (Some(first), Some(second)) => {
            let matches = [first, second]
                .into_iter()
                .chain(found)
                .map(|e| e.device.display_tag.clone())
                .collect();
            Err(ResolveError::Ambiguous {
                query: query.to_string(),
                matches,
            })
        }
    }
}
