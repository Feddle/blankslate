//! Tauri adapter: hosts the Svelte UI and exposes the core to it. The commands and the event are thin over
//! `blankslate-core`; the UI renders the core's verdicts and decides nothing (invariant 3).

mod list;
mod settings;
mod timing;
mod wipe;

use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use blankslate_core::platform::{
    Platform, UeventObserver, WatchHandle, current, current_with_uevent_observer, process_start_secs, spawn_helper,
};
use blankslate_core::run::{HelperLink, HistoryCfg, SystemClock, Threaded};
use blankslate_core::unmount::{UnmountError, unmount_device};
use blankslate_core::{Error, discover};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{Manager, RunEvent, Wry};
use tauri_specta::{Builder, Event, collect_commands, collect_events};

pub use list::{DeviceEntry, DeviceList, build_list};
use settings::{Loaded, Settings};
use timing::{Timing, TimingKind};
use wipe::{BatchEvent, BatchPlan, HistoryPage, LargeAck, PlanError, Ports, StartError, Wipe};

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

/// Builds the ports the wipe commands use from the real system.
fn real_ports(app: &tauri::AppHandle) -> Ports {
    let app = app.clone();
    Ports {
        platform: Arc::new(current()),
        spawn: Arc::new(|| Ok(Box::new(Threaded::new(spawn_helper()?)) as Box<dyn HelperLink>)),
        history: history_cfg(),
        clock: Arc::new(SystemClock::new()),
        grace_secs: wipe::GRACE_SECS,
        emit: Arc::new(move |e: BatchEvent| {
            let _ = e.emit(&app);
        }),
    }
}

fn history_cfg() -> HistoryCfg {
    HistoryCfg::from_env(env!("CARGO_PKG_VERSION"))
}

/// Takes a fresh snapshot, admits each selected device through the core's gate and keeps the plan for `start_batch`.
// An async command cannot borrow its arguments, so they are owned.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
fn plan_batch(
    app: tauri::AppHandle,
    state: tauri::State<'_, Wipe>,
    by_ids: Vec<String>,
    method: blankslate_core::protocol::Method,
    verify: Option<blankslate_core::protocol::Verify>,
) -> Result<BatchPlan, PlanError> {
    wipe::plan_batch(&state, &real_ports(&app), &by_ids, method, verify)
}

/// Confirms the current plan (the core checks the typed answers) and starts it, or ends it at once if `simulate`.
/// Returns the batch id that `cancel_job` and `cancel_all` take.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
fn start_batch(
    app: tauri::AppHandle,
    state: tauri::State<'_, Wipe>,
    plan_id: u32,
    answer: String,
    acks: Vec<LargeAck>,
    simulate: bool,
) -> Result<u32, StartError> {
    wipe::start_batch(&state, &real_ports(&app), plan_id, &answer, &acks, simulate)
}

/// Cancels one job of the running batch; a stale `batch_id` is ignored.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
fn cancel_job(state: tauri::State<'_, Wipe>, batch_id: u32, job_id: u32) {
    wipe::cancel_job(&state, batch_id, job_id);
}

/// Cancels every job of the running batch; a stale `batch_id` is ignored.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
fn cancel_all(state: tauri::State<'_, Wipe>, batch_id: u32) {
    wipe::cancel_all(&state, batch_id);
}

/// The user confirmed closing the window while a batch runs: lets the close through. The exit that follows cancels
/// the batch, waits for it to settle and records it (`wipe::shutdown`). Without a held close it does nothing.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
fn confirm_close(window: tauri::WebviewWindow, state: tauri::State<'_, Wipe>) {
    if state.confirm_close() {
        let _ = window.close();
    }
}

/// The history, newest first, filtered by the device the user named.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
fn read_history(query: String) -> Result<HistoryPage, String> {
    wipe::read_history(&history_cfg(), &query)
}

#[tauri::command(async)]
#[specta::specta]
fn get_settings() -> Loaded {
    settings::load(settings::env_path().as_deref())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
fn set_settings(settings: Settings) -> Result<(), String> {
    settings::save(settings::env_path().as_deref(), &settings)
}

/// The window reports when it painted the first list and each card (bs-fuf3). One sanitised stderr line, and only
/// with `BLANKSLATE_TIMING=1`; returns whether timing is on, so the window stops asking when it is not. Async: a
/// stalled stderr must not block the main thread.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command(async)]
#[specta::specta]
fn timing_mark(
    state: tauri::State<'_, Arc<Timing>>,
    kind: TimingKind,
    name: Option<String>,
    count: Option<u32>,
) -> bool {
    state.mark(kind, name.as_deref(), count)
}

/// The command and event registry shared by the runtime and the bindings export, so they cannot disagree.
#[must_use]
pub fn bindings_builder() -> Builder<Wry> {
    Builder::<Wry>::new()
        .commands(collect_commands![
            list_devices,
            unmount,
            plan_batch,
            start_batch,
            cancel_job,
            cancel_all,
            read_history,
            get_settings,
            set_settings,
            confirm_close,
            timing_mark
        ])
        .events(collect_events![DevicesChanged, BatchEvent])
}

fn start_monitor(app: &tauri::AppHandle, timing: &Arc<Timing>) -> MonitorState {
    let (tx, rx) = mpsc::channel();
    let watched = if timing.is_on() {
        let timing = Arc::clone(timing);
        let observer = UeventObserver(Arc::new(move |e| timing.uevent(e)));
        current_with_uevent_observer(observer).watch(tx)
    } else {
        current().watch(tx)
    };
    let handle = match watched {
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
    let app = tauri::Builder::default()
        .invoke_handler(builder.invoke_handler())
        .on_window_event(|window, event| {
            // A close during the countdown or a wipe is held and the window asks first (bs-a5er). Whether a batch
            // runs is the core's state, not the window's (invariant 3).
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let wipe = window.state::<Wipe>();
                if wipe.on_close_requested() {
                    api.prevent_close();
                    let _ = BatchEvent::CloseRequested.emit(window);
                }
            }
        })
        .setup(move |app| {
            builder.mount_events(app);
            let timing = Arc::new(Timing::from_env(std::env::var("BLANKSLATE_TIMING").ok().as_deref()));
            if let (true, Ok(secs)) = (timing.is_on(), process_start_secs()) {
                timing.process_start(secs);
            }
            let state = start_monitor(app.handle(), &timing);
            app.manage(timing);
            app.manage(state);
            app.manage(Wipe::new());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building blankslate");
    app.run(|handle, event| {
        // Closing the window ends the process, and a process that dies mid-batch leaves devices half erased with
        // no history line. So the exit waits: cancel what runs, let every job settle and be recorded, say Bye.
        if let RunEvent::ExitRequested { api, .. } = event {
            let wipe = handle.state::<Wipe>();
            if wipe.is_shut_down() {
                return;
            }
            api.prevent_exit();
            let handle = handle.clone();
            thread::spawn(move || {
                wipe::shutdown(&handle.state::<Wipe>(), wipe::SHUTDOWN_WAIT);
                // Exit even if the batch did not settle in time: the helper then cancels on EOF.
                handle.state::<Wipe>().force_shut_down();
                handle.exit(0);
            });
        }
    });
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

#[cfg(test)]
mod permission_tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::bindings_builder;

    fn manifest_dir() -> PathBuf {
        // Read at run time: the test binary may be reused from another worktree (CLAUDE.md).
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"))
    }

    fn dashed(name: &str) -> String {
        name.replace('_', "-")
    }

    /// Invariant 5: the window may call exactly the commands the registry has, and nothing else. Three lists must be
    /// the same set: the commands in `collect_commands!`, the generated permission files (from `build.rs`), and the
    /// `allow-*` entries of the capability.
    #[test]
    fn the_registered_commands_the_permission_files_and_the_capability_are_the_same_set() {
        // The registry, through the exported TypeScript: one `__TAURI_INVOKE("<name>")` per command in the `commands` object.
        let scratch = std::env::temp_dir().join(format!("blankslate-perm-{}.ts", std::process::id()));
        bindings_builder()
            .export(specta_typescript::Typescript::default(), &scratch)
            .expect("export bindings");
        let ts = std::fs::read_to_string(&scratch).expect("read exported bindings");
        let _ = std::fs::remove_file(&scratch);
        // The command name is the first quoted string after `__TAURI_INVOKE` (`list_devices`, as the manifest has it).
        let registered: BTreeSet<String> = ts
            .lines()
            .filter_map(|l| l.split("__TAURI_INVOKE").nth(1))
            .filter(|rest| rest.starts_with(['(', '<']))
            .filter_map(|rest| rest.split('"').nth(1))
            .map(dashed)
            .collect();
        assert!(!registered.is_empty(), "no commands found in the bindings");

        let generated: BTreeSet<String> = std::fs::read_dir(manifest_dir().join("permissions/autogenerated"))
            .expect("permissions/autogenerated exists")
            .filter_map(|e| {
                let name = e.ok()?.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".toml").map(dashed)
            })
            .collect();

        let capability: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(manifest_dir().join("capabilities/default.json")).expect("capability file"),
        )
        .expect("capability is JSON");
        let allowed: BTreeSet<String> = capability["permissions"]
            .as_array()
            .expect("permissions list")
            .iter()
            .filter_map(|p| p.as_str())
            .filter_map(|p| p.strip_prefix("allow-").map(str::to_string))
            .collect();
        let others: Vec<&str> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .filter(|p| !p.starts_with("allow-"))
            .collect();

        assert_eq!(
            registered, generated,
            "collect_commands! and permissions/autogenerated differ"
        );
        assert_eq!(
            registered, allowed,
            "collect_commands! and capabilities/default.json differ"
        );
        assert_eq!(
            registered.len(),
            11,
            "two device commands, the seven of A1, confirm_close (U2, bs-a5er) and timing_mark (bs-fuf3)"
        );
        assert_eq!(others, ["core:event:allow-listen", "core:event:allow-unlisten"]);
    }
}
