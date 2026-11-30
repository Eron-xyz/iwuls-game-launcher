use crate::library::{resolve_working_dir, validate_exe_path, GameEntry};
use std::process::{Command, Stdio};
use tauri::{AppHandle, WebviewWindow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterLaunchBehavior {
    Close,
    Hide,
}

impl AfterLaunchBehavior {
    pub fn from_option(mode: Option<&str>) -> Self {
        match mode.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("hide") => Self::Hide,
            _ => Self::Close,
        }
    }
}

/// Validates the target executable and spawns it as a completely detached OS process
/// so closing Iwul's Game Launcher never terminates the game.
pub fn spawn_detached_game(game: &GameEntry) -> Result<(), String> {
    let exe_path = validate_exe_path(&game.exe_path)?;
    let working_dir = resolve_working_dir(&exe_path, Some(&game.working_dir))?;

    let mut cmd = Command::new(&exe_path);
    cmd.current_dir(&working_dir)
        .args(&game.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    cmd.spawn()
        .map(|_child| ())
        .map_err(|err| format!("Failed to launch '{}': {}", game.name, err))
}

/// Launches the game and immediately releases launcher resources via `app.exit(0)` (default)
/// or `window.hide()`.
pub fn launch_and_handoff(
    app: &AppHandle,
    window: &WebviewWindow,
    game: &GameEntry,
    after_launch: AfterLaunchBehavior,
) -> Result<(), String> {
    spawn_detached_game(game)?;

    match after_launch {
        AfterLaunchBehavior::Hide => {
            window
                .hide()
                .map_err(|err| format!("Game launched, but failed to hide launcher window: {}", err))?;
        }
        AfterLaunchBehavior::Close => {
            app.exit(0);
        }
    }

    Ok(())
}
