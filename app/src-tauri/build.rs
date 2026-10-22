fn main() {
    // Only these commands may be invoked from the window (invariant 5); `capabilities/default.json` allows each by name.
    let app = tauri_build::AppManifest::new().commands(&["list_devices", "unmount"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app)).expect("failed to run tauri build");
}
