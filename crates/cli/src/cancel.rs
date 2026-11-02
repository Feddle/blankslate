//! Ctrl-C (and SIGTERM, SIGHUP) as the core's cancel token. Only `main` installs the handler; tests build a token and
//! trip it from a hook, so no test raises a signal.

pub use blankslate_core::run::cancel::CancelToken;

/// Trips the token on SIGINT, SIGTERM and SIGHUP. Call once, from `main`.
///
/// # Errors
/// If a handler is already installed or the OS refuses.
pub fn install(token: &CancelToken) -> Result<(), ctrlc::Error> {
    let token = token.clone();
    ctrlc::set_handler(move || token.trip())
}
