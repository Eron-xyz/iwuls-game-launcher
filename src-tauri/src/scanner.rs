use crate::library::{clean_display_path, normalize_exe_path, DiscoveredGame, GameSource};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Strict depth ceiling to prevent slow full-disk crawls on low-spec hardware.
const MAX_SCAN_DEPTH: usize = 3;
/// Cap per-game subdirectory traversal so massive asset folders never stall discovery.
const MAX_DIRS_PER_GAME: usize = 80;

const SKIP_DIRS: &[&str] = &[
    "_commonredist",
    "redist",
    "redistributables",
    "directx",
    "vcredist",
    "prerequisites",
    "prereq",
    "installers",
    "__installer",
    "support",
    "crashhandler",
    "crashreporter",
    "crashreport",
    "easyanticheat",
    "easyanticheat_eos",
    "battleye",
    "dotnet",
    "physx",
    "openal",
    "sdk",
    "tools",
    "logs",
    "cache",
    "temp",
    "tmp",
    "shaders",
    "docs",
    "documentation",
    "soundtrack",
    "ost",
    "artbook",
    "bonus",
];

/// Runs fast, manifest-first game discovery across Steam, Epic, GOG, Riot, Xbox,
/// and common shallow standalone game folders (max depth 3).
pub fn discover_all_games() -> Vec<DiscoveredGame> {
    let mut results = Vec::new();
    let mut seen_exes: HashSet<String> = HashSet::new();

    let scanners: [fn() -> Vec<DiscoveredGame>; 6] = [
        scan_steam,
        scan_epic,
        scan_gog,
        scan_riot,
        scan_xbox,
        scan_local_folders,
    ];

    for scan_fn in scanners {
        for game in scan_fn() {
            let key = normalize_exe_path(&game.exe_path);
            if !key.is_empty() && seen_exes.insert(key) {
                results.push(game);
            }
        }
    }

    results
}

// ============================================================================
// 1. Steam Discovery (Registry + libraryfolders.vdf + appmanifest_*.acf)
// ============================================================================

fn scan_steam() -> Vec<DiscoveredGame> {
    let mut discovered = Vec::new();
    let steam_roots = find_steam_roots();

    for steam_root in steam_roots {
        let library_dirs = collect_steam_libraries(&steam_root);
        for lib_dir in library_dirs {
            let steamapps = lib_dir.join("steamapps");
            let entries = match fs::read_dir(&steamapps) {
                Ok(e) => e,
                Err(_) => continue,
            };

            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }

                let file_name = match path.file_name().and_then(|n| n.to_str()) {
                    Some(n) => n,
                    None => continue,
                };

                let lower = file_name.to_ascii_lowercase();
                if !lower.starts_with("appmanifest_") || !lower.ends_with(".acf") {
                    continue;
                }

                let content = match fs::read_to_string(&path) {
                    Ok(c) => c,
                    Err(_) => continue,
                };

                let fields = parse_acf_fields(&content);
                let appid = fields.get("appid").map(String::as_str).unwrap_or("");
                let name = fields.get("name").map(String::as_str).unwrap_or("").trim();
                let installdir = fields
                    .get("installdir")
                    .map(String::as_str)
                    .unwrap_or("")
                    .trim();

                if name.is_empty() || installdir.is_empty() || is_steam_non_game_app(appid, name) {
                    continue;
                }

                let game_dir = steamapps.join("common").join(installdir);
                if !game_dir.is_dir() {
                    continue;
                }

                let Some(exe_path) = pick_best_exe(&game_dir, name) else {
                    continue;
                };

                let working_dir = exe_path
                    .parent()
                    .map(clean_display_path)
                    .unwrap_or_else(|| clean_display_path(&game_dir));

                let cover_path = if !appid.is_empty() {
                    find_steam_cover(&steam_root, appid)
                } else {
                    None
                };

                discovered.push(DiscoveredGame {
                    name: name.to_string(),
                    exe_path: clean_display_path(&exe_path),
                    working_dir,
                    args: Vec::new(),
                    cover_path,
                    source: GameSource::Steam,
                });
            }
        }
    }

    discovered
}

fn find_steam_roots() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
        use winreg::RegKey;

        if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(r"Software\Valve\Steam", KEY_READ)
        {
            if let Ok(path) = hkcu.get_value::<String, _>("SteamPath") {
                candidates.push(PathBuf::from(path));
            }
            if let Ok(exe) = hkcu.get_value::<String, _>("SteamExe") {
                if let Some(parent) = Path::new(&exe).parent() {
                    candidates.push(parent.to_path_buf());
                }
            }
        }

        for subkey in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
            if let Ok(hklm) =
                RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(subkey, KEY_READ)
            {
                if let Ok(path) = hklm.get_value::<String, _>("InstallPath") {
                    candidates.push(PathBuf::from(path));
                }
            }
        }

        for fallback in [
            r"C:\Program Files (x86)\Steam",
            r"C:\Program Files\Steam",
            r"D:\Steam",
            r"E:\Steam",
        ] {
            candidates.push(PathBuf::from(fallback));
        }
    }

    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(home);
            candidates.push(h.join(".local/share/Steam"));
            candidates.push(h.join(".steam/steam"));
        }
    }

    dedup_existing_dirs(candidates)
}

fn collect_steam_libraries(steam_root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![steam_root.to_path_buf()];
    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");

    if let Ok(content) = fs::read_to_string(&vdf_path) {
        libs.extend(parse_vdf_library_paths(&content));
    }

    dedup_existing_dirs(libs)
}

fn is_steam_non_game_app(appid: &str, name: &str) -> bool {
    if matches!(
        appid,
        "228980" | "1070560" | "1391110" | "1628350" | "250820" | "1007"
    ) {
        return true;
    }

    let lower = name.to_ascii_lowercase();
    lower.contains("steamworks common redistributables")
        || lower.starts_with("proton ")
        || lower.starts_with("steam linux runtime")
        || lower.contains("dedicated server")
}

fn find_steam_cover(steam_root: &Path, appid: &str) -> Option<String> {
    let cache_dir = steam_root.join("appcache").join("librarycache");
    if !cache_dir.is_dir() {
        return None;
    }

    let candidates = [
        cache_dir.join(format!("{}_library_600x900.jpg", appid)),
        cache_dir.join(appid).join("library_600x900.jpg"),
        cache_dir.join(format!("{}_library_capsule.jpg", appid)),
        cache_dir.join(appid).join("library_capsule.jpg"),
        cache_dir.join(format!("{}_header.jpg", appid)),
        cache_dir.join(appid).join("header.jpg"),
        cache_dir.join(format!("{}_library_600x900.png", appid)),
        cache_dir.join(format!("{}_header.png", appid)),
        cache_dir.join(appid).join("header.png"),
    ];

    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| clean_display_path(&p))
}

/// Parses Steam `libraryfolders.vdf` (both modern `"path"` format and legacy numeric key format).
pub fn parse_vdf_library_paths(content: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in content.lines() {
        let tokens = extract_vdf_quoted_tokens(line);
        if tokens.len() >= 2 {
            let key = tokens[0].to_ascii_lowercase();
            let value = unescape_vdf_value(&tokens[1]);

            let is_path_key = key == "path";
            let is_legacy_drive_entry = key.chars().all(|c| c.is_ascii_digit())
                && (value.contains(":\\") || value.contains(":/") || value.starts_with('/'));

            if (is_path_key || is_legacy_drive_entry) && !value.trim().is_empty() {
                paths.push(PathBuf::from(value));
            }
        }
    }
    paths
}

/// Parses key-value string pairs from Steam `appmanifest_*.acf`.
pub fn parse_acf_fields(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut depth: i32 = 0;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "{" {
            depth += 1;
            continue;
        }
        if trimmed == "}" {
            depth = (depth - 1).max(0);
            continue;
        }

        // Top-level AppState block sits at depth 1.
        if depth == 1 {
            let tokens = extract_vdf_quoted_tokens(trimmed);
            if tokens.len() >= 2 {
                let key = tokens[0].to_ascii_lowercase();
                let val = unescape_vdf_value(&tokens[1]);
                map.entry(key).or_insert(val);
            }
        }
    }

    map
}

fn extract_vdf_quoted_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '/' && chars.peek() == Some(&'/') {
            break;
        }
        if ch == '"' {
            let mut token = String::new();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(next_c) = chars.next() {
                        token.push('\\');
                        token.push(next_c);
                    }
                } else if c == '"' {
                    break;
                } else {
                    token.push(c);
                }
            }
            tokens.push(token);
        }
    }

    tokens
}

fn unescape_vdf_value(raw: &str) -> String {
    raw.replace(r"\\", r"\").replace(r#"\""#, r#"""#)
}

// ============================================================================
// 2. Epic Games Discovery (C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests)
// ============================================================================

fn scan_epic() -> Vec<DiscoveredGame> {
    let mut discovered = Vec::new();
    let manifests_dir = program_data_dir()
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");

    let entries = match fs::read_dir(&manifests_dir) {
        Ok(e) => e,
        Err(_) => return discovered,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_item = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("item"))
            .unwrap_or(false);
        if !is_item {
            continue;
        }

        let content = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let json: Value = match serde_json::from_str(&content) {
            Ok(v) => v,
            Err(_) => continue,
        };

        if json
            .get("bIsIncompleteInstall")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }

        // Skip Unreal Engine editor installs unless also categorized as a game.
        if let Some(cats) = json.get("AppCategories").and_then(Value::as_array) {
            let cat_strs: Vec<String> = cats
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.to_ascii_lowercase())
                .collect();
            let is_engine_only = cat_strs.iter().any(|c| c == "engines" || c == "plugins")
                && !cat_strs.iter().any(|c| c == "games");
            if is_engine_only {
                continue;
            }
        }

        let display_name = json
            .get("DisplayName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let install_location = json
            .get("InstallLocation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let launch_exe = json
            .get("LaunchExecutable")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();

        if display_name.is_empty() || install_location.is_empty() {
            continue;
        }

        let install_dir = PathBuf::from(install_location);
        if !install_dir.is_dir() {
            continue;
        }

        let resolved_exe = if !launch_exe.is_empty() {
            let candidate = install_dir.join(launch_exe.replace('/', std::path::MAIN_SEPARATOR_STR));
            if candidate.is_file() {
                Some(candidate)
            } else {
                pick_best_exe(&install_dir, display_name)
            }
        } else {
            pick_best_exe(&install_dir, display_name)
        };

        let Some(exe_path) = resolved_exe else {
            continue;
        };

        let working_dir = exe_path
            .parent()
            .map(clean_display_path)
            .unwrap_or_else(|| clean_display_path(&install_dir));

        let args = json
            .get("LaunchCommand")
            .and_then(Value::as_str)
            .map(split_launch_args)
            .unwrap_or_default();

        let cover_path = find_local_cover(&install_dir);

        discovered.push(DiscoveredGame {
            name: display_name.to_string(),
            exe_path: clean_display_path(&exe_path),
            working_dir,
            args,
            cover_path,
            source: GameSource::Epic,
        });
    }

    discovered
}

// ============================================================================
// 3. GOG Galaxy Discovery (Windows Registry)
// ============================================================================

#[cfg(windows)]
fn scan_gog() -> Vec<DiscoveredGame> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    use winreg::RegKey;

    let mut discovered = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);

    for root_path in [
        r"SOFTWARE\WOW6432Node\GOG.com\Games",
        r"SOFTWARE\GOG.com\Games",
    ] {
        let Ok(games_key) = hklm.open_subkey_with_flags(root_path, KEY_READ) else {
            continue;
        };

        for subkey_name in games_key.enum_keys().flatten() {
            let Ok(game_key) = games_key.open_subkey_with_flags(&subkey_name, KEY_READ) else {
                continue;
            };

            // Skip DLC entries which reference a base game via `dependsOn`.
            let depends_on = game_key
                .get_value::<String, _>("dependsOn")
                .unwrap_or_default();
            if !depends_on.trim().is_empty() {
                continue;
            }

            let name = game_key
                .get_value::<String, _>("gameName")
                .or_else(|_| game_key.get_value::<String, _>("GAMENAME"))
                .unwrap_or_default();
            let name = name.trim();
            if name.is_empty() {
                continue;
            }

            let install_path = game_key
                .get_value::<String, _>("path")
                .or_else(|_| game_key.get_value::<String, _>("PATH"))
                .unwrap_or_default();

            let exe_val = game_key
                .get_value::<String, _>("exe")
                .or_else(|_| game_key.get_value::<String, _>("EXE"))
                .unwrap_or_default();

            let resolved_exe = if !exe_val.trim().is_empty() && Path::new(exe_val.trim()).is_file()
            {
                Some(PathBuf::from(exe_val.trim()))
            } else if !install_path.trim().is_empty() && Path::new(install_path.trim()).is_dir() {
                pick_best_exe(Path::new(install_path.trim()), name)
            } else {
                None
            };

            let Some(exe_path) = resolved_exe else {
                continue;
            };

            let reg_working_dir = game_key
                .get_value::<String, _>("workingDir")
                .unwrap_or_default();
            let working_dir = if !reg_working_dir.trim().is_empty()
                && Path::new(reg_working_dir.trim()).is_dir()
            {
                clean_display_path(Path::new(reg_working_dir.trim()))
            } else {
                exe_path
                    .parent()
                    .map(clean_display_path)
                    .unwrap_or_default()
            };

            let args = game_key
                .get_value::<String, _>("launchParam")
                .map(|s| split_launch_args(&s))
                .unwrap_or_default();

            let cover_path = if !install_path.trim().is_empty() {
                find_local_cover(Path::new(install_path.trim()))
            } else {
                None
            };

            discovered.push(DiscoveredGame {
                name: name.to_string(),
                exe_path: clean_display_path(&exe_path),
                working_dir,
                args,
                cover_path,
                source: GameSource::Gog,
            });
        }
    }

    discovered
}

#[cfg(not(windows))]
fn scan_gog() -> Vec<DiscoveredGame> {
    Vec::new()
}

// ============================================================================
// 4. Riot Games Discovery (RiotClientInstalls.json + shallow Riot Games dir)
// ============================================================================

fn scan_riot() -> Vec<DiscoveredGame> {
    let mut discovered = Vec::new();
    let mut candidate_dirs: Vec<PathBuf> = Vec::new();

    let installs_json = program_data_dir()
        .join("Riot Games")
        .join("RiotClientInstalls.json");

    if let Ok(content) = fs::read_to_string(&installs_json) {
        if let Ok(json) = serde_json::from_str::<Value>(&content) {
            if let Some(assoc) = json.get("associated_client").and_then(Value::as_object) {
                for game_dir_str in assoc.keys() {
                    candidate_dirs.push(PathBuf::from(game_dir_str));
                }
            }
        }
    }

    // Also inspect shallow `<Drive>:\Riot Games\<Subfolder>` directories.
    for drive in existing_drive_roots() {
        let riot_root = drive.join("Riot Games");
        if let Ok(entries) = fs::read_dir(&riot_root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    candidate_dirs.push(path);
                }
            }
        }
    }

    for dir in dedup_existing_dirs(candidate_dirs) {
        let name = derive_riot_game_name(&dir);
        if name.is_empty() || name.eq_ignore_ascii_case("riot client") {
            continue;
        }

        let Some(exe_path) = pick_best_exe(&dir, &name) else {
            continue;
        };

        let exe_lower = exe_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if exe_lower.starts_with("riotclient") {
            continue;
        }

        let working_dir = exe_path
            .parent()
            .map(clean_display_path)
            .unwrap_or_else(|| clean_display_path(&dir));

        discovered.push(DiscoveredGame {
            name,
            exe_path: clean_display_path(&exe_path),
            working_dir,
            args: Vec::new(),
            cover_path: find_local_cover(&dir),
            source: GameSource::Riot,
        });
    }

    discovered
}

fn derive_riot_game_name(dir: &Path) -> String {
    let Some(last) = dir.file_name().and_then(|n| n.to_str()) else {
        return String::new();
    };
    let lower = last.to_ascii_lowercase();
    if matches!(lower.as_str(), "live" | "pbe" | "beta" | "client") {
        if let Some(parent_name) = dir.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str())
        {
            return parent_name.trim().to_string();
        }
    }
    last.trim().to_string()
}

// ============================================================================
// 5. Xbox / Microsoft Store Discovery (<Drive>:\XboxGames)
// ============================================================================

fn scan_xbox() -> Vec<DiscoveredGame> {
    let mut discovered = Vec::new();

    for drive in existing_drive_roots() {
        let xbox_root = drive.join("XboxGames");
        let entries = match fs::read_dir(&xbox_root) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            let game_dir = entry.path();
            if !game_dir.is_dir() {
                continue;
            }

            let folder_name = match game_dir.file_name().and_then(|n| n.to_str()) {
                Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                _ => continue,
            };

            let content_dir = game_dir.join("Content");
            let config_path = content_dir.join("MicrosoftGame.config");

            let mut display_name = folder_name.clone();
            let mut exe_candidate: Option<PathBuf> = None;
            let mut cover_path: Option<String> = None;

            if let Ok(xml) = fs::read_to_string(&config_path) {
                if let Some(parsed) = parse_microsoft_game_config(&xml) {
                    if let Some(title) = parsed.display_name {
                        if !title.starts_with("ms-resource:") {
                            display_name = title;
                        }
                    }
                    if let Some(exe_rel) = parsed.executable {
                        let candidate =
                            content_dir.join(exe_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                        if candidate.is_file() {
                            exe_candidate = Some(candidate);
                        }
                    }
                    if let Some(logo_rel) = parsed.logo {
                        let candidate =
                            content_dir.join(logo_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                        if candidate.is_file() {
                            cover_path = Some(clean_display_path(&candidate));
                        }
                    }
                }
            }

            let Some(exe_path) =
                exe_candidate.or_else(|| pick_best_exe(&game_dir, &display_name))
            else {
                continue;
            };

            let working_dir = exe_path
                .parent()
                .map(clean_display_path)
                .unwrap_or_else(|| clean_display_path(&game_dir));

            discovered.push(DiscoveredGame {
                name: display_name,
                exe_path: clean_display_path(&exe_path),
                working_dir,
                args: Vec::new(),
                cover_path: cover_path.or_else(|| find_local_cover(&game_dir)),
                source: GameSource::Xbox,
            });
        }
    }

    discovered
}

#[derive(Debug, Default, PartialEq, Eq)]
struct XboxConfigInfo {
    display_name: Option<String>,
    executable: Option<String>,
    logo: Option<String>,
}

fn parse_microsoft_game_config(xml: &str) -> Option<XboxConfigInfo> {
    let display_name = extract_xml_attr(xml, "DefaultDisplayName");
    let executable = extract_tag_attr(xml, "Executable", "Name");
    let logo = extract_xml_attr(xml, "Square480x480Logo")
        .or_else(|| extract_xml_attr(xml, "SplashScreenImage"))
        .or_else(|| extract_xml_attr(xml, "StoreLogo"));

    if display_name.is_none() && executable.is_none() && logo.is_none() {
        return None;
    }

    Some(XboxConfigInfo {
        display_name,
        executable,
        logo,
    })
}

fn extract_tag_attr(xml: &str, tag_name: &str, attr_name: &str) -> Option<String> {
    let needle = format!("<{}", tag_name);
    let mut offset = 0;

    while let Some(rel_start) = xml[offset..].find(&needle) {
        let start = offset + rel_start;
        let after_tag = start + needle.len();
        let boundary_ok = xml[after_tag..]
            .chars()
            .next()
            .map(|c| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(false);

        if boundary_ok {
            let slice = &xml[start..];
            if let Some(end) = slice.find('>') {
                if let Some(val) = extract_xml_attr(&slice[..=end], attr_name) {
                    return Some(val);
                }
            }
        }

        offset = after_tag;
    }

    None
}

fn extract_xml_attr(snippet: &str, attr_name: &str) -> Option<String> {
    let pattern = format!(r#"{}=""#, attr_name);
    let start = snippet.find(&pattern)? + pattern.len();
    let rest = &snippet[start..];
    let end = rest.find('"')?;
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

// ============================================================================
// 6. Common Standalone Game Folders (Shallow depth <= 3)
// ============================================================================

fn scan_local_folders() -> Vec<DiscoveredGame> {
    let mut discovered = Vec::new();
    let mut roots: Vec<PathBuf> = Vec::new();

    for drive in existing_drive_roots() {
        roots.push(drive.join("Games"));
    }

    #[cfg(windows)]
    {
        roots.push(PathBuf::from(r"C:\Program Files (x86)\Games"));
        roots.push(PathBuf::from(r"C:\Program Files\Games"));
    }

    for root in dedup_existing_dirs(roots) {
        let entries = match fs::read_dir(&root) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let folder_name = match path.file_name().and_then(|n| n.to_str()) {
                    Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                    _ => continue,
                };

                let lower = folder_name.to_ascii_lowercase();
                if SKIP_DIRS.contains(&lower.as_str())
                    || matches!(
                        lower.as_str(),
                        "steamapps" | "riot client" | "epic games launcher"
                    )
                {
                    continue;
                }

                let Some(exe_path) = pick_best_exe(&path, &folder_name) else {
                    continue;
                };

                let working_dir = exe_path
                    .parent()
                    .map(clean_display_path)
                    .unwrap_or_else(|| clean_display_path(&path));

                discovered.push(DiscoveredGame {
                    name: folder_name,
                    exe_path: clean_display_path(&exe_path),
                    working_dir,
                    args: Vec::new(),
                    cover_path: find_local_cover(&path),
                    source: GameSource::Local,
                });
            } else if path.is_file() {
                let file_name = match path.file_name().and_then(|n| n.to_str()) {
                    Some(n) => n,
                    None => continue,
                };
                if is_candidate_game_exe(file_name) {
                    let name = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(file_name)
                        .trim()
                        .to_string();
                    if name.is_empty() {
                        continue;
                    }
                    discovered.push(DiscoveredGame {
                        name,
                        exe_path: clean_display_path(&path),
                        working_dir: clean_display_path(&root),
                        args: Vec::new(),
                        cover_path: None,
                        source: GameSource::Local,
                    });
                }
            }
        }
    }

    discovered
}

// ============================================================================
// Smart Executable Filtering & Scoring (Depth <= 3, Non-Recursive Stack Walk)
// ============================================================================

/// Returns `true` if `file_name` is a known non-game installer, redistributable,
/// crash handler, or anti-cheat helper that must be excluded automatically.
pub fn is_non_game_exe(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    if !lower.ends_with(".exe") {
        return true;
    }

    if lower.starts_with("unins")
        || lower.contains("uninst")
        || lower.contains("setup")
        || lower.contains("redist")
        || lower.contains("crash")
        || lower.starts_with("unitycrashhandler")
        || lower.starts_with("ue4prereq")
        || lower.starts_with("ueprereq")
        || lower.starts_with("vc_redist")
        || lower.starts_with("vcredist")
        || lower.contains("easyanticheat")
        || lower.contains("battleye")
        || lower.contains("cefprocess")
        || lower.contains("qtwebengineprocess")
        || lower.contains("bugreport")
        || lower.contains("dxdiag")
        || lower.contains("diagnostics")
        || lower.contains("autoupdate")
        || lower.contains("igoproxy")
        || lower.contains("eac_launcher")
        || lower.starts_with("dotnet")
        || lower.starts_with("ndp4")
        || lower.starts_with("openal")
        || lower.starts_with("physx")
    {
        return true;
    }

    matches!(
        lower.as_str(),
        "dxwebsetup.exe"
            | "dxsetup.exe"
            | "beclient.exe"
            | "beclient_x64.exe"
            | "beservice.exe"
            | "beservice_x64.exe"
            | "7z.exe"
            | "7za.exe"
            | "7zr.exe"
            | "unrar.exe"
            | "install.exe"
            | "installer.exe"
            | "update.exe"
            | "updater.exe"
            | "patcher.exe"
            | "touchup.exe"
            | "cleanup.exe"
            | "activationui.exe"
            | "pbsvc.exe"
            | "helper.exe"
            | "subprocess.exe"
            | "webhelper.exe"
    )
}

fn is_candidate_game_exe(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".exe") && !is_non_game_exe(&lower)
}

/// Walks `root_dir` shallowly (up to `MAX_SCAN_DEPTH`) and picks the primary game executable
/// by scoring name match against `expected_name`/folder name, depth, and binary size.
pub fn pick_best_exe(root_dir: &Path, expected_name: &str) -> Option<PathBuf> {
    if !root_dir.is_dir() {
        return None;
    }

    let folder_name = root_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(expected_name);

    let norm_expected = normalize_token(expected_name);
    let norm_folder = normalize_token(folder_name);
    let acronym_expected = build_acronym(expected_name);

    let mut stack: Vec<(PathBuf, usize)> = vec![(root_dir.to_path_buf(), 0)];
    let mut visited_dirs: usize = 0;
    let mut best: Option<(i64, PathBuf)> = None;

    while let Some((dir, depth)) = stack.pop() {
        visited_dirs += 1;
        if visited_dirs > MAX_DIRS_PER_GAME {
            break;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };

            if file_type.is_dir() {
                if depth < MAX_SCAN_DEPTH {
                    let sub_name = entry
                        .file_name()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if !SKIP_DIRS.contains(&sub_name.as_str()) {
                        stack.push((path, depth + 1));
                    }
                }
                continue;
            }

            if !file_type.is_file() {
                continue;
            }

            let file_name = match path.file_name().and_then(|n| n.to_str()) {
                Some(n) => n,
                None => continue,
            };

            if !is_candidate_game_exe(file_name) {
                continue;
            }

            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let score = score_exe_candidate(
                stem,
                depth,
                size_bytes,
                &norm_expected,
                &norm_folder,
                &acronym_expected,
            );

            match &best {
                Some((best_score, _)) if score <= *best_score => {}
                _ => best = Some((score, path)),
            }
        }
    }

    best.map(|(_, path)| path)
}

fn score_exe_candidate(
    stem: &str,
    depth: usize,
    size_bytes: u64,
    norm_expected: &str,
    norm_folder: &str,
    acronym_expected: &str,
) -> i64 {
    let lower_stem = stem.to_ascii_lowercase();
    let norm_stem = normalize_token(stem);
    let mut score: i64 = 0;

    // 1. Exact or near-exact match with game name or folder name.
    if (!norm_expected.is_empty() && norm_stem == norm_expected)
        || (!norm_folder.is_empty() && norm_stem == norm_folder)
    {
        score += 1_000_000;
    } else if norm_stem.len() >= 2
        && ((!norm_expected.is_empty()
            && norm_expected.len() >= 3
            && (norm_stem.contains(norm_expected) || norm_expected.contains(&norm_stem)))
            || (!norm_folder.is_empty()
                && norm_folder.len() >= 3
                && (norm_stem.contains(norm_folder) || norm_folder.contains(&norm_stem))))
    {
        score += 420_000;
    } else if acronym_expected.len() >= 2 && norm_stem == acronym_expected {
        score += 320_000;
    }

    // 2. Engine & architecture hints.
    if lower_stem.contains("shipping") {
        score += 160_000;
    }
    if lower_stem.contains("win64") || lower_stem.contains("x64") {
        score += 35_000;
    }

    // 3. Deprioritize secondary utilities if a primary game binary exists.
    for penalty_word in [
        "server",
        "dedicated",
        "editor",
        "benchmark",
        "config",
        "settings",
        "tool",
        "headless",
        "console",
        "mod",
    ] {
        if lower_stem.contains(penalty_word) {
            score -= 150_000;
        }
    }
    if lower_stem.contains("launcher") {
        score -= 30_000;
    }

    // 4. Prefer shallower binaries slightly.
    score += (MAX_SCAN_DEPTH.saturating_sub(depth) as i64) * 20_000;

    // 5. Prefer larger non-helper executables (capped to avoid overshadowing exact name match).
    let kb_bonus = ((size_bytes / 1024).min(400_000)) as i64;
    score + kb_bonus
}

fn normalize_token(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn build_acronym(text: &str) -> String {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.chars().next())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn find_local_cover(dir: &Path) -> Option<String> {
    for name in [
        "cover.jpg",
        "cover.png",
        "poster.jpg",
        "poster.png",
        "header.jpg",
        "header.png",
        "banner.jpg",
        "banner.png",
    ] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(clean_display_path(&candidate));
        }
    }
    None
}

fn program_data_dir() -> PathBuf {
    std::env::var("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData"))
}

fn existing_drive_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut drives = Vec::new();
        for letter in b'C'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.exists() {
                drives.push(root);
            }
        }
        drives
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

fn dedup_existing_dirs(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        if !p.is_dir() {
            continue;
        }
        let key = normalize_exe_path(&clean_display_path(&p));
        if !key.is_empty() && seen.insert(key) {
            out.push(p);
        }
    }
    out
}

/// Splits a command-line string into arguments while preserving quoted substrings.
pub fn split_launch_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }

    if !current.is_empty() {
        args.push(current);
    }

    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("iwuls_scan_{}_{}", label, stamp));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_modern_and_legacy_vdf_library_paths() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
        "label"     ""
    }
    "1"
    {
        "path"      "D:\\SteamLibrary"
    }
    "2"     "E:\\LegacySteam"
}
"#;
        let paths = parse_vdf_library_paths(vdf);
        assert_eq!(paths.len(), 3);
        assert_eq!(paths[0], PathBuf::from(r"C:\Program Files (x86)\Steam"));
        assert_eq!(paths[1], PathBuf::from(r"D:\SteamLibrary"));
        assert_eq!(paths[2], PathBuf::from(r"E:\LegacySteam"));
    }

    #[test]
    fn parses_steam_acf_manifest() {
        let acf = r#"
"AppState"
{
    "appid"         "1145360"
    "name"          "Hades"
    "installdir"    "Hades"
    "InstalledDepots"
    {
        "1145361"
        {
            "manifest" "12345"
        }
    }
}
"#;
        let fields = parse_acf_fields(acf);
        assert_eq!(fields.get("appid").map(String::as_str), Some("1145360"));
        assert_eq!(fields.get("name").map(String::as_str), Some("Hades"));
        assert_eq!(fields.get("installdir").map(String::as_str), Some("Hades"));
    }

    #[test]
    fn filters_non_game_executables_accurately() {
        for bad in [
            "unins000.exe",
            "MyGameSetup.exe",
            "vc_redist.x64.exe",
            "UnityCrashHandler64.exe",
            "UE4PrereqSetup_x64.exe",
            "dxwebsetup.exe",
            "EasyAntiCheat_EOS_Setup.exe",
            "BattlEye.exe",
            "CrashReporter.exe",
        ] {
            assert!(is_non_game_exe(bad), "expected {} to be filtered", bad);
        }

        for good in ["Hades.exe", "cs2.exe", "HollowKnight.exe", "Stardew Valley.exe"] {
            assert!(!is_non_game_exe(good), "expected {} to pass filter", good);
        }
    }

    #[test]
    fn picks_best_matching_game_exe_over_helpers() {
        let dir = temp_test_dir("pick_exe");
        fs::write(dir.join("unins000.exe"), vec![0u8; 500_000]).unwrap();
        fs::write(dir.join("UnityCrashHandler64.exe"), vec![0u8; 400_000]).unwrap();
        fs::write(dir.join("ConfigTool.exe"), vec![0u8; 50_000]).unwrap();
        fs::write(dir.join("Hades.exe"), vec![0u8; 100_000]).unwrap();

        let best = pick_best_exe(&dir, "Hades").unwrap();
        assert_eq!(best.file_name().unwrap().to_str().unwrap(), "Hades.exe");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_xbox_microsoft_game_config() {
        let xml = r#"
<Game configVersion="0">
  <ExecutableList>
    <Executable Name="HaloInfinite.exe" Id="Game" />
  </ExecutableList>
  <ShellVisuals DefaultDisplayName="Halo Infinite" Square480x480Logo="Assets\Logo480.png" />
</Game>
"#;
        let info = parse_microsoft_game_config(xml).unwrap();
        assert_eq!(info.display_name.as_deref(), Some("Halo Infinite"));
        assert_eq!(info.executable.as_deref(), Some("HaloInfinite.exe"));
        assert_eq!(info.logo.as_deref(), Some(r"Assets\Logo480.png"));
    }
}
