fn main() {
    // Listing the app's commands here makes Tauri generate an `allow-<command>`
    // permission for each one, and lock every command until a capability file
    // (capabilities/main.json) grants it.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "init",
            "show_window",
            "set_theme",
            "set_options",
            "pick_target",
            "set_target",
            "toggle_favorite",
            "forget_folder",
            "open_target",
            "check_setup",
            "install_engine",
            "update_engine",
            "install_tool",
            "pick_cookies",
            "clear_cookies",
            "add_links",
            "set_name",
            "start_jobs",
            "cancel_job",
            "retry_job",
            "remove_job",
            "clear_finished",
            "resume_site",
            "reveal_job",
            "job_log",
            "quit",
        ]),
    ))
    .expect("failed to run tauri-build");
}
