mod launcher;
mod library;
mod scanner;

use launcher::{launch_and_handoff, AfterLaunchBehavior};
use library::{
    load_library, save_library, AddGameInput, GameEntry, LibraryState, ScanResult,
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

#[tauri::command]
fn list_games(state: State<'_, LibraryState>) -> Result<Vec<GameEntry>, String> {
    let guard = state.lock()?;
    Ok(guard.games.clone())
}

#[tauri::command]
async fn scan_games(state: State<'_, LibraryState>) -> Result<ScanResult, String> {
    let discovered = tauri::async_runtime::spawn_blocking(scanner::discover_all_games)
        .await
        .map_err(|err| format!("Game scanner background task failed: {}", err))?;

    let mut guard = state.lock()?;
    let added_count = guard.merge_discovered(discovered);
    save_library(state.file_path(), &guard)?;

    Ok(ScanResult {
        total_count: guard.games.len(),
        games: guard.games.clone(),
        added_count,
    })
}

#[tauri::command]
fn add_game(state: State<'_, LibraryState>, input: AddGameInput) -> Result<GameEntry, String> {
    let mut guard = state.lock()?;
    let added = guard.add_manual_game(input)?;
    save_library(state.file_path(), &guard)?;
    Ok(added)
}

#[tauri::command]
fn remove_game(state: State<'_, LibraryState>, id: String) -> Result<Vec<GameEntry>, String> {
    let mut guard = state.lock()?;
    guard.remove_by_id(&id)?;
    save_library(state.file_path(), &guard)?;
    Ok(guard.games.clone())
}

#[tauri::command]
fn launch_game(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, LibraryState>,
    id: String,
    after_launch: Option<String>,
) -> Result<(), String> {
    let game = {
        let guard = state.lock()?;
        guard
            .find_by_id(&id)
            .cloned()
            .ok_or_else(|| "Selected game no longer exists in your library.".to_string())?
    };

    let mode = AfterLaunchBehavior::from_option(after_launch.as_deref());
    launch_and_handoff(&app, &window, &game, mode)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .map_err(|err| format!("Failed to resolve OS app data directory: {}", err))?;
            let library_path = app_data_dir.join("games.json");
            let initial_library = load_library(&library_path).unwrap_or_default();

            app.manage(LibraryState::new(library_path, initial_library));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_games,
            scan_games,
            add_game,
            remove_game,
            launch_game
        ])
        .run(tauri::generate_context!())
        .expect("error while running Iwul's Game Launcher");
}
