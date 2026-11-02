//! The confirmation of PRD §5.3, as pure functions. Everything is compared against the display tag only: a serial,
//! by-id path or kernel name that resolved a device never confirms it.

/// A device to confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub tag: String,
    /// The gate said it needs the over-512 GB acknowledgement.
    pub large: bool,
}

/// How many trailing characters of the tag identify a device.
pub const SUFFIX_LEN: usize = 4;

/// The last four characters of a display tag (`...4F2A` gives `4F2A`).
#[must_use]
pub fn suffix(tag: &str) -> String {
    let chars: Vec<char> = tag.chars().collect();
    chars[chars.len().saturating_sub(SUFFIX_LEN)..].iter().collect()
}

fn normalise(s: &str) -> String {
    s.trim().trim_start_matches(['.', '…']).to_lowercase()
}

/// Interactive confirmation: the number of devices, or for one device also the last four characters of its tag.
#[must_use]
pub fn check_answer(targets: &[Target], answer: &str) -> bool {
    let answer = answer.trim();
    if answer == targets.len().to_string() {
        return true;
    }
    matches!(targets, [only] if answer.chars().count() == SUFFIX_LEN && answer.eq_ignore_ascii_case(&suffix(&only.tag)))
}

/// Interactive acknowledgement of one large device.
#[must_use]
pub fn check_large_answer(answer: &str) -> bool {
    answer.trim().eq_ignore_ascii_case("large")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlagError {
    /// Fewer than four characters: not the confirmation the interactive path asks for.
    TooShort { flag: &'static str, value: String },
    /// Matches no selected device.
    Unmatched { flag: &'static str, value: String },
    /// Matches several selected devices.
    Ambiguous {
        flag: &'static str,
        value: String,
        tags: Vec<String>,
    },
    /// Two flags name one device.
    Twice { flag: &'static str, tag: String },
    /// A selected device with no `--confirm`.
    Missing { tag: String },
    /// A large device with no `--ack-large`.
    MissingAck { tag: String },
    /// `--ack-large` for a device that is not large.
    NotLarge { value: String, tag: String },
    /// Two selected devices end in the same four characters, so a suffix cannot tell them apart.
    SameSuffix { a: String, b: String },
}

impl std::fmt::Display for FlagError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = SUFFIX_LEN;
        match self {
            Self::TooShort { flag, value } => write!(f, "{flag} \"{value}\" is shorter than {n} characters"),
            Self::Unmatched { flag, value } => write!(f, "{flag} \"{value}\" matches none of the selected devices"),
            Self::Ambiguous { flag, value, tags } => {
                write!(f, "{flag} \"{value}\" matches several devices: {}", tags.join("; "))
            }
            Self::Twice { flag, tag } => write!(f, "{flag} names {tag} twice"),
            Self::Missing { tag } => write!(f, "no --confirm for {tag}"),
            Self::MissingAck { tag } => write!(f, "{tag} is over 512 GB: it needs --ack-large"),
            Self::NotLarge { value, tag } => {
                write!(f, "--ack-large \"{value}\" is for {tag}, which is not over 512 GB")
            }
            Self::SameSuffix { a, b } => write!(
                f,
                "{a} and {b} end in the same {n} characters, so --confirm cannot tell them apart; wipe them separately"
            ),
        }
    }
}

impl std::error::Error for FlagError {}

fn match_all(
    flag: &'static str,
    values: &[String],
    targets: &[Target],
    eligible: impl Fn(&Target) -> bool,
) -> Result<Vec<usize>, FlagError> {
    let mut hits = vec![0usize; targets.len()];
    for value in values {
        let norm = normalise(value);
        if norm.chars().count() < SUFFIX_LEN {
            return Err(FlagError::TooShort {
                flag,
                value: value.clone(),
            });
        }
        let found: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter(|(_, t)| t.tag.to_lowercase().ends_with(&norm))
            .map(|(i, _)| i)
            .collect();
        match found.as_slice() {
            [] => {
                return Err(FlagError::Unmatched {
                    flag,
                    value: value.clone(),
                });
            }
            [i] => {
                if !eligible(&targets[*i]) {
                    return Err(FlagError::NotLarge {
                        value: value.clone(),
                        tag: targets[*i].tag.clone(),
                    });
                }
                hits[*i] += 1;
                if hits[*i] > 1 {
                    return Err(FlagError::Twice {
                        flag,
                        tag: targets[*i].tag.clone(),
                    });
                }
            }
            many => {
                return Err(FlagError::Ambiguous {
                    flag,
                    value: value.clone(),
                    tags: many.iter().map(|i| targets[*i].tag.clone()).collect(),
                });
            }
        }
    }
    Ok(hits)
}

/// Non-interactive confirmation: one `--confirm` per selected device, one `--ack-large` per large device, matched one
/// to one. Any mismatch is an error and nothing starts.
///
/// # Errors
/// The first [`FlagError`] found.
pub fn check_flags(targets: &[Target], confirms: &[String], acks: &[String]) -> Result<(), FlagError> {
    for (i, a) in targets.iter().enumerate() {
        for b in &targets[i + 1..] {
            if suffix(&a.tag).eq_ignore_ascii_case(&suffix(&b.tag)) {
                return Err(FlagError::SameSuffix {
                    a: a.tag.clone(),
                    b: b.tag.clone(),
                });
            }
        }
    }
    let confirmed = match_all("--confirm", confirms, targets, |_| true)?;
    if let Some(i) = confirmed.iter().position(|n| *n == 0) {
        return Err(FlagError::Missing {
            tag: targets[i].tag.clone(),
        });
    }
    let acked = match_all("--ack-large", acks, targets, |t| t.large)?;
    if let Some(i) = targets.iter().zip(&acked).position(|(t, n)| t.large && *n == 0) {
        return Err(FlagError::MissingAck {
            tag: targets[i].tag.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(tag: &str, large: bool) -> Target {
        Target { tag: tag.into(), large }
    }
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }
    const A: &str = "SanDisk Ultra 32 GB · ...4F2A";
    const B: &str = "Kingston 16 GB · ...9C1B";
    const C: &str = "Lexar 64 GB · ...X9C1B";

    #[test]
    fn suffix_is_the_last_four_characters() {
        assert_eq!(suffix(A), "4F2A");
        assert_eq!(suffix("ab"), "ab");
    }

    #[test]
    fn the_count_confirms_any_number_and_the_suffix_only_a_single_device() {
        let one = [t(A, false)];
        let two = [t(A, false), t(B, false)];
        assert!(check_answer(&one, "1") && check_answer(&one, "4f2a") && check_answer(&one, " 4F2A\n"));
        assert!(
            !check_answer(&one, "2")
                && !check_answer(&one, "F2A")
                && !check_answer(&one, "")
                && !check_answer(&one, "04F2A")
        );
        assert!(check_answer(&two, "2"));
        assert!(!check_answer(&two, "1") && !check_answer(&two, "4F2A") && !check_answer(&two, "yes"));
        assert!(check_large_answer("Large\n") && !check_large_answer("yes") && !check_large_answer(""));
    }

    #[test]
    fn matching_flags_pass_in_any_order() {
        assert_eq!(
            check_flags(&[t(A, false), t(B, false)], &s(&["9c1b", "4F2A"]), &[]),
            Ok(())
        );
        assert_eq!(check_flags(&[t(A, false)], &s(&["...4F2A"]), &[]), Ok(()));
        assert_eq!(check_flags(&[t(A, true)], &s(&["4F2A"]), &s(&["4F2A"])), Ok(()));
    }

    #[test]
    fn a_missing_wrong_extra_or_repeated_confirm_is_an_error() {
        let two = [t(A, false), t(B, false)];
        assert!(matches!(
            check_flags(&two, &s(&["4F2A"]), &[]),
            Err(FlagError::Missing { .. })
        ));
        assert!(matches!(
            check_flags(&two, &s(&["4F2A", "0000"]), &[]),
            Err(FlagError::Unmatched { .. })
        ));
        assert!(matches!(
            check_flags(&two, &s(&["4F2A", "9C1B", "9C1B"]), &[]),
            Err(FlagError::Twice { .. })
        ));
        assert!(matches!(check_flags(&two, &[], &[]), Err(FlagError::Missing { .. })));
    }

    #[test]
    fn a_confirm_under_four_characters_is_an_error_even_if_it_matches() {
        assert!(matches!(
            check_flags(&[t(A, false)], &s(&["A"]), &[]),
            Err(FlagError::TooShort { .. })
        ));
        assert!(matches!(
            check_flags(&[t(A, false)], &s(&["F2A"]), &[]),
            Err(FlagError::TooShort { .. })
        ));
    }

    #[test]
    fn serials_and_kernel_names_do_not_confirm() {
        assert!(matches!(
            check_flags(&[t(A, false)], &s(&["sdb1"]), &[]),
            Err(FlagError::Unmatched { .. })
        ));
    }

    #[test]
    fn two_devices_ending_the_same_cannot_be_confirmed_by_suffix() {
        assert!(matches!(
            check_flags(&[t(B, false), t(C, false)], &s(&["9C1B", "9C1B"]), &[]),
            Err(FlagError::SameSuffix { .. })
        ));
    }

    #[test]
    fn two_devices_with_a_shared_tail_are_caught_before_matching() {
        let d = "Other 8 GB · ...ZZ4F2A";
        assert!(matches!(
            check_flags(&[t(A, false), t(d, false)], &s(&["4F2A", "4F2A"]), &[]),
            Err(FlagError::SameSuffix { .. })
        ));
    }

    #[test]
    fn large_devices_need_their_own_ack_and_only_they_may_have_one() {
        let two = [t(A, true), t(B, false)];
        let c = s(&["4F2A", "9C1B"]);
        assert!(matches!(check_flags(&two, &c, &[]), Err(FlagError::MissingAck { .. })));
        assert!(matches!(
            check_flags(&two, &c, &s(&["9C1B"])),
            Err(FlagError::NotLarge { .. })
        ));
        assert!(matches!(
            check_flags(&two, &c, &s(&["4F2A", "4F2A"])),
            Err(FlagError::Twice { .. })
        ));
        assert!(matches!(
            check_flags(&two, &c, &s(&["0000"])),
            Err(FlagError::Unmatched { .. })
        ));
        assert!(matches!(
            check_flags(&two, &c, &s(&["F2A"])),
            Err(FlagError::TooShort { .. })
        ));
        assert_eq!(check_flags(&two, &c, &s(&["4F2A"])), Ok(()));
    }
}
