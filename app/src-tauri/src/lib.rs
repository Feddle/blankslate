//! Tauri adapter: hosts the Svelte UI. Commands and events arrive with M0 U2.

/// Starts the application window.
///
/// # Panics
/// Panics if the Tauri runtime fails to start.
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running blankslate");
}
