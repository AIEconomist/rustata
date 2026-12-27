fn main() {
    // Declaring the app's commands makes tauri-build generate one `allow-<command>` permission
    // for each, and makes the runtime refuse any command a capability does not grant: the
    // webview gets exactly what `capabilities/default.json` lists. Keep this list equal to
    // `commands::IPC_COMMANDS` (tests/ipc_wire_fixtures.rs checks it).
    let manifest = tauri_build::AppManifest::new().commands(&[
        "rustata_rpc",
        "rustata_pending_open_files",
        "rustata_menu_state",
        "rustata_quit",
        "rustata_telemetry_state",
        "rustata_telemetry_set",
        "rustata_telemetry_emit",
        "rustata_update_state",
        "rustata_update_start",
        "rustata_update_restart",
        "rustata_update_automatic",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect(
        "tauri-build failed (is ui/dist built? see docs/adr/2026-12-07-desktop-workbench-tauri.md)",
    );
}
