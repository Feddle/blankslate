//! Starting the helper (PRD §3.1): `pkexec` on the fixed install path. The polkit action that authorises it is the
//! reference file `packaging/polkit/org.blankslate.wipe.policy`; only `scripts/host/install-helper` (run by the operator
//! with sudo) installs it.
//!
//! A `test-devices` build (PRD §11) may instead run the helper as the user, from `$BLANKSLATE_HELPER` or beside the
//! running executable. That path is compiled out of every other build, and tests check it.

use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};

use crate::error::{Error, Result};
use crate::protocol::{ClientMsg, FrameError, HelperMsg, encode, parse_helper, read_line};

/// Where the packaged helper is installed, and the path the polkit action names.
pub const HELPER_INSTALL_PATH: &str = "/usr/libexec/blankslate/blankslate-helper";

/// How the helper will be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// `pkexec <path>`: the only way in a release build.
    Pkexec { path: PathBuf },
    /// The helper as the current user. Exists only with `test-devices`.
    #[cfg(feature = "test-devices")]
    Direct { path: PathBuf },
}

/// The launch this build uses.
#[must_use]
pub fn launch_plan() -> Launch {
    #[cfg(feature = "test-devices")]
    {
        let env = std::env::var_os("BLANKSLATE_HELPER");
        let exe = std::env::current_exe().unwrap_or_default();
        Launch::Direct {
            path: direct_path(env, &exe),
        }
    }
    #[cfg(not(feature = "test-devices"))]
    {
        Launch::Pkexec {
            path: PathBuf::from(HELPER_INSTALL_PATH),
        }
    }
}

/// `$BLANKSLATE_HELPER` if set, else `blankslate-helper` beside the executable.
#[cfg(feature = "test-devices")]
fn direct_path(env: Option<std::ffi::OsString>, exe: &std::path::Path) -> PathBuf {
    match env {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => exe.with_file_name("blankslate-helper"),
    }
}

/// `pkexec` exits 126 when the user is not authorised (or dismissed the prompt) and 127 when it cannot run the
/// program or the authentication could not be obtained.
#[must_use]
pub fn is_not_authorised(code: Option<i32>) -> bool {
    matches!(code, Some(126 | 127))
}

/// The program and arguments that start the helper.
fn argv(launch: &Launch) -> Vec<std::ffi::OsString> {
    match launch {
        Launch::Pkexec { path } => vec!["pkexec".into(), path.into()],
        #[cfg(feature = "test-devices")]
        Launch::Direct { path } => vec![path.into()],
    }
}

/// `sh` ignores SIGINT and then execs the helper's command line, which keeps the ignore (an ignored signal stays
/// ignored across `exec`). The helper stays in the caller's process group, so `pkexec`'s text password agent can still
/// read the terminal, while a terminal Ctrl-C reaches only the caller (PRD §5.4).
fn command(launch: &Launch) -> Command {
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg("trap '' INT; exec \"$@\"").arg("sh").args(argv(launch));
    c
}

/// The writing half of a [`HelperConn`].
pub struct HelperTx {
    stdin: ChildStdin,
}

/// The reading half of a [`HelperConn`]. Dropping it kills and reaps the child.
pub struct HelperRx {
    child: Child,
    stdout: BufReader<ChildStdout>,
}

/// A running helper and its two pipes. Dropping it kills and reaps the child.
pub struct HelperConn {
    tx: HelperTx,
    rx: HelperRx,
}

/// Starts the helper as [`launch_plan`] says.
///
/// # Errors
/// [`Error::Io`] if the process cannot be started.
pub fn spawn_helper() -> Result<HelperConn> {
    HelperConn::spawn(&launch_plan())
}

impl HelperConn {
    /// The helper ignores SIGINT (see [`command`]), so a Ctrl-C at the terminal reaches the caller and not the helper:
    /// the caller then cancels the jobs and waits for them (PRD §5.4).
    ///
    /// # Errors
    /// [`Error::Io`] if the process cannot be started.
    pub fn spawn(launch: &Launch) -> Result<Self> {
        let mut child = command(launch)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| Error::Io(format!("starting the helper: {e}")))?;
        let stdin = child.stdin.take().ok_or_else(|| Error::Io("helper stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::Io("helper stdout".into()))?;
        Ok(Self {
            tx: HelperTx { stdin },
            rx: HelperRx {
                child,
                stdout: BufReader::new(stdout),
            },
        })
    }

    /// Splits into the two halves, so one thread can block reading while another sends `Cancel`.
    #[must_use]
    pub fn split(self) -> (HelperTx, HelperRx) {
        (self.tx, self.rx)
    }

    /// # Errors
    /// [`Error::Io`] if the helper is gone.
    pub fn send(&mut self, msg: &ClientMsg) -> Result<()> {
        self.tx.send(msg)
    }

    /// See [`HelperRx::recv`].
    ///
    /// # Errors
    /// [`Error::NotAuthorised`], or [`Error::Io`] for a read failure or a message that does not parse.
    pub fn recv(&mut self) -> Result<Option<HelperMsg>> {
        self.rx.recv()
    }
}

impl HelperTx {
    /// # Errors
    /// [`Error::Io`] if the helper is gone.
    pub fn send(&mut self, msg: &ClientMsg) -> Result<()> {
        self.stdin
            .write_all(encode(msg).as_bytes())
            .and_then(|()| self.stdin.flush())
            .map_err(|e| Error::Io(format!("writing to the helper: {e}")))
    }
}

impl HelperRx {
    /// The next message, or `None` when the helper closed its output. If it exited as `pkexec` does for a refused
    /// authorisation, that is [`Error::NotAuthorised`].
    ///
    /// # Errors
    /// [`Error::NotAuthorised`], or [`Error::Io`] for a read failure or a message that does not parse.
    pub fn recv(&mut self) -> Result<Option<HelperMsg>> {
        match read_line(&mut self.stdout) {
            Ok(Some(line)) => parse_helper(&line)
                .map(Some)
                .map_err(|e| Error::Io(format!("helper sent {e}"))),
            Ok(None) => self.exited(),
            Err(FrameError::Io(e)) => Err(Error::Io(format!("reading from the helper: {e}"))),
            Err(e) => Err(Error::Io(format!("helper sent a bad frame: {e}"))),
        }
    }

    fn exited(&mut self) -> Result<Option<HelperMsg>> {
        let status: ExitStatus = self
            .child
            .wait()
            .map_err(|e| Error::Io(format!("waiting for the helper: {e}")))?;
        if is_not_authorised(status.code()) {
            Err(Error::NotAuthorised)
        } else if status.success() {
            Ok(None)
        } else {
            // Exits 3, 4 and 5 (and 2, before any message) are not a clean close: say so rather than end quietly.
            Err(Error::Io(format!("the helper exited abnormally ({status})")))
        }
    }
}

impl Drop for HelperRx {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkexec_126_and_127_are_not_authorised_and_nothing_else_is() {
        assert!(is_not_authorised(Some(126)));
        assert!(is_not_authorised(Some(127)));
        for c in [Some(0), Some(1), Some(2), Some(125), Some(128), None] {
            assert!(!is_not_authorised(c), "{c:?}");
        }
    }

    #[cfg(not(feature = "test-devices"))]
    #[test]
    fn launch_plan_is_pkexec_without_test_devices() {
        // The `Launch` type has no other variant in this build, so a direct spawn cannot be written, let alone chosen.
        let Launch::Pkexec { path } = launch_plan();
        assert_eq!(path, PathBuf::from(HELPER_INSTALL_PATH));
        assert_eq!(argv(&Launch::Pkexec { path }), ["pkexec", HELPER_INSTALL_PATH]);
    }

    #[cfg(feature = "test-devices")]
    #[test]
    fn test_devices_runs_the_helper_directly_from_the_env_or_beside_the_executable() {
        let exe = std::path::Path::new("/target/debug/blankslate");
        assert_eq!(direct_path(Some("/tmp/h".into()), exe), PathBuf::from("/tmp/h"));
        assert_eq!(direct_path(None, exe), PathBuf::from("/target/debug/blankslate-helper"));
        assert_eq!(
            direct_path(Some(String::new().into()), exe),
            PathBuf::from("/target/debug/blankslate-helper")
        );
        assert!(matches!(launch_plan(), Launch::Direct { .. }));
    }

    #[test]
    fn a_helper_that_cannot_start_is_an_io_error() {
        #[cfg(not(feature = "test-devices"))]
        let launch = Launch::Pkexec {
            path: PathBuf::from("/nonexistent"),
        };
        #[cfg(feature = "test-devices")]
        let launch = Launch::Direct {
            path: PathBuf::from("/nonexistent/blankslate-helper"),
        };
        // Without pkexec installed this is an Io error as well; with it, the child exits and recv reports it.
        match HelperConn::spawn(&launch) {
            Err(Error::Io(_)) => {}
            Ok(mut conn) => assert!(matches!(conn.recv(), Ok(None) | Err(Error::NotAuthorised))),
            Err(e) => panic!("{e}"),
        }
    }
}
