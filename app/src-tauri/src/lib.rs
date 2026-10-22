//! Tauri adapter: hosts the Svelte UI and exposes the core to it. The commands and the event are thin over
//! `blankslate-core`; the UI renders the core's verdicts and decides nothing (invariant 3).

mod list;

use std::sync::{Mutex, mpsc};
use std::thread;

use blankslate_core::platform::{Platform, WatchHandle, current};
use blankslate_core::unmount::{UnmountError, unmount_device};
use blankslate_core::{Error, discover};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{Manager, Wry};
use tauri_specta::{Builder, Event, collect_commands, collect_events};

pub use list::{DeviceEntry, DeviceList, build_list};

/// Why the hotplug monitor is not running, when it is not; `list_devices` passes it to the UI as a notice.
struct MonitorState {
    unavailable: Option<String>,
    // Held so the monitor thread stops when the app state drops.
    _handle: Mutex<Option<WatchHandle>>,
}

/// Emitted when the device set may have changed. `Ok` carries the full fresh list; `Error` means a refresh failed
/// (the core refuses to classify from an incomplete snapshot), so whatever the UI shows may be out of date.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(tag = "status", rename_all = "snake_case")]
#[tauri_specta(event_name = "devices_changed")]
pub enum DevicesChanged {
    Ok { list: DeviceList },
    Error { message: String },
}

/// Reads the OS once and classifies it. `async` so the sysfs/udev/proc reads run off the main thread.
// Tauri hands `State` over by value; the signature is not ours to change.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
fn list_devices(state: tauri::State<'_, MonitorState>) -> Result<DeviceList, String> {
    let snapshot = current().snapshot().map_err(|e| e.to_string())?;
    let mut list = build_list(&snapshot);
    list.updates_unavailable.clone_from(&state.unavailable);
    Ok(list)
}

/// Unmounts every mounted partition of the device with this by-id path, through the core (which refuses a protected
/// device). An unmount raises no block uevent, so the monitor stays silent: on success the command itself emits a
/// fresh `devices_changed`. Returns the mount points released.
// An async command cannot borrow its arguments, so `by_id` is owned.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
fn unmount(app: tauri::AppHandle, by_id: String) -> Result<Vec<String>, String> {
    let platform = current();
    let snapshot = platform.snapshot().map_err(|e| e.to_string())?;
    let device = discover(&snapshot)
        .into_iter()
        .find(|d| d.fingerprint.by_id.as_deref() == Some(by_id.as_str()))
        .ok_or_else(|| format!("{by_id} is no longer connected"))?;
    let result = unmount_device(&platform, &snapshot, &device).map_err(|e| match e {
        UnmountError::Platform(Error::NotAuthorised) => "Not authorised to unmount this device.".to_string(),
        other => other.to_string(),
    });
    // Also after a failure: a partial unmount has changed the list.
    announce_devices(&app);
    result
}

/// Takes a fresh snapshot and emits it as `devices_changed`, the same payload the hotplug monitor sends.
fn announce_devices(app: &tauri::AppHandle) -> bool {
    let event = match current().snapshot() {
        Ok(snapshot) => DevicesChanged::Ok {
            list: build_list(&snapshot),
        },
        Err(e) => DevicesChanged::Error { message: e.to_string() },
    };
    event.emit(app).is_ok()
}

/// The command and event registry shared by the runtime and the bindings export, so they cannot disagree.
#[must_use]
pub fn bindings_builder() -> Builder<Wry> {
    Builder::<Wry>::new()
        .commands(collect_commands![list_devices, unmount])
        .events(collect_events![DevicesChanged])
}

fn start_monitor(app: &tauri::AppHandle) -> MonitorState {
    let (tx, rx) = mpsc::channel();
    let handle = match current().watch(tx) {
        Ok(handle) => handle,
        Err(e) => {
            return MonitorState {
                unavailable: Some(format!("Live updates are unavailable: {e}")),
                _handle: Mutex::new(None),
            };
        }
    };
    let app = app.clone();
    thread::spawn(move || {
        // The platform drops its sender when the monitor ends, which ends this loop.
        while rx.recv().is_ok() {
            if !announce_devices(&app) {
                break;
            }
        }
    });
    MonitorState {
        unavailable: None,
        _handle: Mutex::new(Some(handle)),
    }
}

/// Starts the application window.
///
/// # Panics
/// Panics if the Tauri runtime fails to start.
pub fn run() {
    let builder = bindings_builder();
    tauri::Builder::default()
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);
            let state = start_monitor(app.handle());
            app.manage(state);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running blankslate");
}

#[cfg(test)]
mod bindings_tests {
    use std::path::PathBuf;

    use specta_typescript::Typescript;

    use super::bindings_builder;

    fn checked_in() -> PathBuf {
        // Read at run time: the test binary may be reused from another worktree (CLAUDE.md).
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"))
            .join("../src/ipc/bindings.ts")
    }

    /// Fails when `app/src/ipc/bindings.ts` is stale. Regenerate with
    /// `BLANKSLATE_UPDATE_BINDINGS=1 cargo test -p blankslate-app bindings_are_up_to_date`.
    #[test]
    fn bindings_are_up_to_date() {
        let path = checked_in();
        if std::env::var_os("BLANKSLATE_UPDATE_BINDINGS").is_some() {
            bindings_builder()
                .export(Typescript::default(), &path)
                .expect("export bindings");
            return;
        }
        let scratch = std::env::temp_dir().join(format!("blankslate-bindings-{}.ts", std::process::id()));
        bindings_builder()
            .export(Typescript::default(), &scratch)
            .expect("export bindings");
        let fresh = std::fs::read_to_string(&scratch).expect("read exported bindings");
        let _ = std::fs::remove_file(&scratch);
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            fresh == current,
            "app/src/ipc/bindings.ts is stale; regenerate with: \
             BLANKSLATE_UPDATE_BINDINGS=1 cargo test -p blankslate-app bindings_are_up_to_date"
        );
    }
}
