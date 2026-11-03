fn main() {
    // Only these commands may be invoked from the window (invariant 5); `capabilities/default.json` allows each by name.
    let app = tauri_build::AppManifest::new().commands(&[
        "list_devices",
        "unmount",
        "plan_batch",
        "start_batch",
        "cancel_job",
        "cancel_all",
        "read_history",
        "get_settings",
        "set_settings",
        "confirm_close",
        "timing_mark",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app)).expect("failed to run tauri build");
}
