use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GameSource {
    Steam,
    Epic,
    Gog,
    Riot,
    Xbox,
    Local,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GameEntry {
    pub id: String,
    pub name: String,
    pub exe_path: String,
    pub working_dir: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cover_path: Option<String>,
    pub source: GameSource,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameLibrary {
    #[serde(default)]
    pub games: Vec<GameEntry>,
    #[serde(default)]
    pub ignored_paths: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddGameInput {
    pub name: String,
    pub exe_path: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub args: Option<Vec<String>>,
    #[serde(default)]
    pub cover_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DiscoveredGame {
    pub name: String,
    pub exe_path: String,
    pub working_dir: String,
    pub args: Vec<String>,
    pub cover_path: Option<String>,
    pub source: GameSource,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanResult {
    pub games: Vec<GameEntry>,
    pub added_count: usize,
    pub total_count: usize,
}

pub struct LibraryState {
    file_path: PathBuf,
    data: Mutex<GameLibrary>,
}

impl LibraryState {
    pub fn new(file_path: PathBuf, initial: GameLibrary) -> Self {
        Self {
            file_path,
            data: Mutex::new(initial),
        }
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    pub fn lock(&self) -> Result<std::sync::MutexGuard<'_, GameLibrary>, String> {
        self.data
            .lock()
            .map_err(|_| "Internal library lock error.".to_string())
    }
}

/// Strips the Windows verbatim prefix (`\\?\`) produced by `fs::canonicalize`
/// so stored and displayed paths stay clean and readable.
pub fn clean_display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{}", unc);
    }
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        return stripped.to_string();
    }
    raw.into_owned()
}

/// Normalizes an executable path for deduplication and ignore-list matching.
/// On Windows, separators are unified to `\` and the path is lowercased.
pub fn normalize_exe_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let resolved = Path::new(trimmed);
    let cleaned = match fs::canonicalize(resolved) {
        Ok(canon) => clean_display_path(&canon),
        Err(_) => {
            if let Some(unc) = trimmed.strip_prefix(r"\\?\UNC\") {
                format!(r"\\{}", unc)
            } else if let Some(stripped) = trimmed.strip_prefix(r"\\?\") {
                stripped.to_string()
            } else {
                trimmed.to_string()
            }
        }
    };

    normalize_lexical(&cleaned)
}

#[cfg(windows)]
fn normalize_lexical(path: &str) -> String {
    let slash_fixed = path.replace('/', "\\");
    let is_unc = slash_fixed.starts_with(r"\\");

    let mut collapsed = String::with_capacity(slash_fixed.len());
    let mut prev_sep = false;
    for (idx, ch) in slash_fixed.chars().enumerate() {
        if ch == '\\' {
            if (idx == 1 && is_unc) || !prev_sep {
                collapsed.push(ch);
            }
            prev_sep = true;
        } else {
            collapsed.push(ch);
            prev_sep = false;
        }
    }

    // Trim trailing backslash unless it is a drive root like `C:\`.
    while collapsed.ends_with('\\') && collapsed.len() > 3 {
        collapsed.pop();
    }

    collapsed.to_lowercase()
}

#[cfg(not(windows))]
fn normalize_lexical(path: &str) -> String {
    let mut collapsed = String::with_capacity(path.len());
    let mut prev_sep = false;
    for ch in path.chars() {
        if ch == '/' {
            if !prev_sep {
                collapsed.push(ch);
            }
            prev_sep = true;
        } else {
            collapsed.push(ch);
            prev_sep = false;
        }
    }

    while collapsed.ends_with('/') && collapsed.len() > 1 {
        collapsed.pop();
    }

    collapsed
}

/// Validates that `exe_path` points to an existing regular file on disk.
pub fn validate_exe_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err("Executable path cannot be empty.".to_string());
    }

    let path = PathBuf::from(trimmed);
    if !path.exists() {
        return Err(format!("Executable does not exist: {}", trimmed));
    }
    if !path.is_file() {
        return Err(format!("Executable path is not a file: {}", trimmed));
    }

    let canonical = fs::canonicalize(&path).unwrap_or(path);
    Ok(PathBuf::from(clean_display_path(&canonical)))
}

/// Resolves and validates the working directory, defaulting to the executable's parent folder.
pub fn resolve_working_dir(exe_path: &Path, provided: Option<&str>) -> Result<String, String> {
    if let Some(raw_dir) = provided {
        let trimmed = raw_dir.trim().trim_matches('"');
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed);
            if !dir.exists() || !dir.is_dir() {
                return Err(format!("Working directory does not exist: {}", trimmed));
            }
            let canonical = fs::canonicalize(&dir).unwrap_or(dir);
            return Ok(clean_display_path(&canonical));
        }
    }

    let parent = exe_path
        .parent()
        .ok_or_else(|| "Could not determine working directory from executable path.".to_string())?;
    Ok(clean_display_path(parent))
}

/// Validates an optional local cover image path.
pub fn validate_cover_path(provided: Option<&str>) -> Result<Option<String>, String> {
    match provided {
        Some(raw) => {
            let trimmed = raw.trim().trim_matches('"');
            if trimmed.is_empty() {
                return Ok(None);
            }
            let path = PathBuf::from(trimmed);
            if !path.exists() || !path.is_file() {
                return Err(format!("Cover image file does not exist: {}", trimmed));
            }
            let canonical = fs::canonicalize(&path).unwrap_or(path);
            Ok(Some(clean_display_path(&canonical)))
        }
        None => Ok(None),
    }
}

pub fn load_library(path: &Path) -> Result<GameLibrary, String> {
    if !path.exists() {
        return Ok(GameLibrary::default());
    }

    let content = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read games.json: {}", err))?;

    if content.trim().is_empty() {
        return Ok(GameLibrary::default());
    }

    let mut lib: GameLibrary = serde_json::from_str(&content)
        .map_err(|err| format!("Failed to parse games.json: {}", err))?;

    // Normalize persisted ignore entries to keep matching consistent across versions.
    let mut seen_ignored = HashSet::new();
    lib.ignored_paths = lib
        .ignored_paths
        .into_iter()
        .map(|p| normalize_exe_path(&p))
        .filter(|p| !p.is_empty() && seen_ignored.insert(p.clone()))
        .collect();

    lib.sort_games();
    Ok(lib)
}

pub fn save_library(path: &Path, library: &GameLibrary) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create app data directory: {}", err))?;
    }

    let serialized = serde_json::to_string_pretty(library)
        .map_err(|err| format!("Failed to serialize library: {}", err))?;

    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, serialized.as_bytes())
        .map_err(|err| format!("Failed to write temporary games.json: {}", err))?;

    if fs::rename(&tmp_path, path).is_err() {
        // Fallback if Windows antivirus temporarily holds a lock on rename.
        fs::write(path, serialized.as_bytes())
            .map_err(|err| format!("Failed to save games.json: {}", err))?;
        let _ = fs::remove_file(&tmp_path);
    }

    Ok(())
}

impl GameLibrary {
    pub fn sort_games(&mut self) {
        self.games.sort_by_key(|a| a.name.to_lowercase());
    }

    pub fn find_by_id(&self, id: &str) -> Option<&GameEntry> {
        self.games.iter().find(|g| g.id == id)
    }

    pub fn add_manual_game(&mut self, input: AddGameInput) -> Result<GameEntry, String> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err("Game name cannot be empty.".to_string());
        }

        let validated_exe = validate_exe_path(&input.exe_path)?;
        let exe_display = clean_display_path(&validated_exe);
        let exe_key = normalize_exe_path(&exe_display);

        if self
            .games
            .iter()
            .any(|g| normalize_exe_path(&g.exe_path) == exe_key)
        {
            return Err("A game with this executable path is already in your library.".to_string());
        }

        let working_dir = resolve_working_dir(&validated_exe, input.working_dir.as_deref())?;
        let cover_path = validate_cover_path(input.cover_path.as_deref())?;
        let args = input
            .args
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();

        // If the user manually adds a previously removed executable, remove it from ignored_paths.
        self.ignored_paths.retain(|p| normalize_exe_path(p) != exe_key);

        let entry = GameEntry {
            id: Uuid::new_v4().to_string(),
            name,
            exe_path: exe_display,
            working_dir,
            args,
            cover_path,
            source: GameSource::Manual,
        };

        self.games.push(entry.clone());
        self.sort_games();
        Ok(entry)
    }

    pub fn merge_discovered(&mut self, discovered: Vec<DiscoveredGame>) -> usize {
        let mut existing: HashSet<String> = self
            .games
            .iter()
            .map(|g| normalize_exe_path(&g.exe_path))
            .collect();
        let ignored: HashSet<String> = self
            .ignored_paths
            .iter()
            .map(|p| normalize_exe_path(p))
            .collect();

        let mut added_count = 0usize;

        for candidate in discovered {
            let exe_path_buf = match validate_exe_path(&candidate.exe_path) {
                Ok(p) => p,
                Err(_) => continue,
            };

            let exe_display = clean_display_path(&exe_path_buf);
            let key = normalize_exe_path(&exe_display);

            if key.is_empty() || ignored.contains(&key) || !existing.insert(key) {
                continue;
            }

            let working_dir = resolve_working_dir(&exe_path_buf, Some(&candidate.working_dir))
                .unwrap_or_else(|_| {
                    exe_path_buf
                        .parent()
                        .map(clean_display_path)
                        .unwrap_or_default()
                });

            let cover_path = candidate
                .cover_path
                .and_then(|c| validate_cover_path(Some(&c)).ok().flatten());

            let name = candidate.name.trim().to_string();
            if name.is_empty() {
                continue;
            }

            self.games.push(GameEntry {
                id: Uuid::new_v4().to_string(),
                name,
                exe_path: exe_display,
                working_dir,
                args: candidate.args,
                cover_path,
                source: candidate.source,
            });
            added_count += 1;
        }

        if added_count > 0 {
            self.sort_games();
        }

        added_count
    }

    pub fn remove_by_id(&mut self, id: &str) -> Result<GameEntry, String> {
        let pos = self
            .games
            .iter()
            .position(|g| g.id == id)
            .ok_or_else(|| "Game not found in library.".to_string())?;

        let removed = self.games.remove(pos);

        // Remember removed auto-detected games so future rescans do not re-add them.
        if removed.source != GameSource::Manual {
            let key = normalize_exe_path(&removed.exe_path);
            if !key.is_empty() && !self.ignored_paths.iter().any(|p| p == &key) {
                self.ignored_paths.push(key);
            }
        }

        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("iwuls_lib_{}_{}", label, stamp));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn deduplicates_and_remembers_ignored_auto_detected_games() {
        let temp = make_temp_dir("dedup");
        let exe = temp.join("HollowKnight.exe");
        fs::write(&exe, b"stub").unwrap();

        let mut lib = GameLibrary::default();
        let discovered = vec![
            DiscoveredGame {
                name: "Hollow Knight".to_string(),
                exe_path: exe.to_string_lossy().into_owned(),
                working_dir: temp.to_string_lossy().into_owned(),
                args: vec![],
                cover_path: None,
                source: GameSource::Steam,
            },
            DiscoveredGame {
                name: "Hollow Knight Duplicate".to_string(),
                exe_path: exe.to_string_lossy().into_owned(),
                working_dir: temp.to_string_lossy().into_owned(),
                args: vec![],
                cover_path: None,
                source: GameSource::Local,
            },
        ];

        assert_eq!(lib.merge_discovered(discovered.clone()), 1);
        assert_eq!(lib.games.len(), 1);
        assert_eq!(lib.games[0].source, GameSource::Steam);

        let game_id = lib.games[0].id.clone();
        lib.remove_by_id(&game_id).unwrap();
        assert!(lib.games.is_empty());
        assert_eq!(lib.ignored_paths.len(), 1);

        // Rescanning must not re-add the removed auto-detected game.
        assert_eq!(lib.merge_discovered(discovered), 0);
        assert!(lib.games.is_empty());

        // Manually adding the same executable overrides ignore memory.
        let added = lib
            .add_manual_game(AddGameInput {
                name: "Hollow Knight Manual".to_string(),
                exe_path: exe.to_string_lossy().into_owned(),
                working_dir: None,
                args: Some(vec!["--windowed".to_string()]),
                cover_path: None,
            })
            .unwrap();
        assert_eq!(added.source, GameSource::Manual);
        assert!(lib.ignored_paths.is_empty());

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn persists_and_reloads_games_json_schema() {
        let temp = make_temp_dir("persist");
        let exe = temp.join("Game.exe");
        fs::write(&exe, b"stub").unwrap();
        let json_path = temp.join("games.json");

        let mut lib = GameLibrary::default();
        lib.add_manual_game(AddGameInput {
            name: "Celeste".to_string(),
            exe_path: exe.to_string_lossy().into_owned(),
            working_dir: None,
            args: None,
            cover_path: None,
        })
        .unwrap();

        save_library(&json_path, &lib).unwrap();
        let loaded = load_library(&json_path).unwrap();
        assert_eq!(loaded.games.len(), 1);
        assert_eq!(loaded.games[0].name, "Celeste");
        assert_eq!(loaded.games[0].working_dir, clean_display_path(&fs::canonicalize(&temp).unwrap_or(temp.clone())));

        let _ = fs::remove_dir_all(&temp);
    }
}
