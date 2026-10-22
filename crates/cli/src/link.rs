//! The CLI's view of the helper: send a message, wait a little for one back. The real link reads the helper on a thread
//! so the wipe loop can notice Ctrl-C while it waits; tests use a script instead.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use blankslate_core::Error;
use blankslate_core::platform::{HelperConn, HelperTx};
use blankslate_core::protocol::{ClientMsg, HelperMsg};

pub enum Recv {
    Msg(HelperMsg),
    Timeout,
    /// The helper closed its output cleanly.
    Closed,
    /// The helper failed: [`Error::NotAuthorised`] for a refused `pkexec`, otherwise an I/O or protocol error.
    Failed(Error),
}

pub trait HelperLink {
    /// # Errors
    /// [`Error::Io`] if the helper is gone.
    fn send(&mut self, msg: &ClientMsg) -> Result<(), Error>;
    fn recv(&mut self, wait: Duration) -> Recv;
}

/// A [`HelperConn`] whose output is read on a thread.
pub struct Threaded {
    tx: HelperTx,
    rx: Receiver<Result<Option<HelperMsg>, Error>>,
}

impl Threaded {
    #[must_use]
    pub fn new(conn: HelperConn) -> Self {
        let (tx, mut helper_rx) = conn.split();
        let (send, rx) = mpsc::channel();
        // Detached on purpose: it ends when the helper closes its output, which it does when our end of its stdin
        // closes. Dropping the reader kills and reaps the child.
        std::thread::spawn(move || {
            loop {
                let r = helper_rx.recv();
                let last = !matches!(r, Ok(Some(_)));
                if send.send(r).is_err() || last {
                    break;
                }
            }
        });
        Self { tx, rx }
    }
}

impl HelperLink for Threaded {
    fn send(&mut self, msg: &ClientMsg) -> Result<(), Error> {
        self.tx.send(msg)
    }

    fn recv(&mut self, wait: Duration) -> Recv {
        match self.rx.recv_timeout(wait) {
            Ok(Ok(Some(m))) => Recv::Msg(m),
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => Recv::Closed,
            Ok(Err(e)) => Recv::Failed(e),
            Err(RecvTimeoutError::Timeout) => Recv::Timeout,
        }
    }
}
