fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");

    // tauri-winres escapes apostrophes in absolute icon paths (`\'`), which breaks
    // Windows RC.EXE whenever the project folder contains an apostrophe (e.g., "Iwul's Game Launcher").
    // Staging the icon into the OS temp directory gives RC.EXE an apostrophe-free absolute path.
    let icon_path = {
        let staged = std::env::temp_dir().join("iwuls_game_launcher_icon.ico");
        if std::fs::copy("icons/icon.ico", &staged).is_ok() {
            staged
        } else {
            std::path::PathBuf::from("icons/icon.ico")
        }
    };

    let windows = tauri_build::WindowsAttributes::new().window_icon_path(icon_path);
    let attributes = tauri_build::Attributes::new().windows_attributes(windows);
    tauri_build::try_build(attributes).expect("failed to run tauri build script");
}
