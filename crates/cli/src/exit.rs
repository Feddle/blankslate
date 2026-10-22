//! The exit codes of every command (PRD §8), in one place so `--help`, the code and the tests cannot disagree.

/// What the process exits with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// Everything asked for succeeded.
    Ok,
    /// Something failed, or the user cancelled.
    Failed,
    /// Bad command line, an unknown device, or a name that matches several.
    Usage,
    /// The safety gate refused.
    Refused,
    /// The helper could not be authorised.
    NotAuthorised,
    /// Discovery or the system failed before the command could start.
    Discovery,
}

impl Exit {
    pub const ALL: [Exit; 6] = [
        Exit::Ok,
        Exit::Failed,
        Exit::Usage,
        Exit::Refused,
        Exit::NotAuthorised,
        Exit::Discovery,
    ];

    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Exit::Ok => 0,
            Exit::Failed => 1,
            Exit::Usage => 2,
            Exit::Refused => 3,
            Exit::NotAuthorised => 4,
            Exit::Discovery => 5,
        }
    }

    #[must_use]
    pub const fn meaning(self) -> &'static str {
        match self {
            Exit::Ok => "ok",
            Exit::Failed => "failed or cancelled",
            Exit::Usage => "usage error",
            Exit::Refused => "refused by the safety gate",
            Exit::NotAuthorised => "not authorised",
            Exit::Discovery => "discovery or system error",
        }
    }
}

/// The table `--help` prints under every command.
pub const HELP: &str = "Exit codes:\n  0  ok\n  1  failed or cancelled\n  2  usage error\n  3  refused by the safety gate\n  4  not authorised\n  5  discovery or system error";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_lists_every_code_and_meaning_in_order() {
        for (i, exit) in Exit::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(exit.code()), i);
            assert!(
                HELP.contains(&format!("  {}  {}", exit.code(), exit.meaning())),
                "{exit:?}"
            );
        }
        assert_eq!(HELP.lines().count(), Exit::ALL.len() + 1);
    }
}
