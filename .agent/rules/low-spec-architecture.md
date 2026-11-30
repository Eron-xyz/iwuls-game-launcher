# Low-Spec Architecture & Tauri v2 Guardrails

This project (**Iwul's Game Launcher**) is strictly engineered for very low-spec PCs (2–4 GB RAM, older dual-core CPUs, integrated GPUs). Every future modification MUST preserve these architectural constraints.

## 1. Frontend Constraints (Pure Vanilla Only)
- **No Frameworks or Bundlers:** Use pure Vanilla HTML, CSS, and JavaScript in `src/` only. Never introduce React, Vue, Svelte, Tailwind runtime, Vite, Webpack, or frontend build steps.
- **Tauri Configuration:** Keep `"frontendDist": "../src"` and `"withGlobalTauri": true` in `src-tauri/tauri.conf.json`.
- **Zero Background GPU / CPU Loops:**
  - Never use `<video>`, `<canvas>` render loops, WebGL, or `requestAnimationFrame`.
  - Never create polling timers (`setInterval`, recursive `setTimeout` polling) or background filesystem watchers (`notify`).
  - Only repaint and run JS logic in response to explicit user interaction or one-shot lifecycle events (startup load, button click, modal submit).
- **Static, Low-GPU CSS Only:**
  - Never use `backdrop-filter`, `filter: blur(...)`, heavy multi-layer `box-shadow`, or infinite `@keyframes` animations.
  - Use flat, high-contrast dark surfaces (`#0f1115`, `#171b22`, `#202631`) with crisp `1px` solid borders.
  - Limit images to explicit aspect ratios with `loading="lazy"` and `decoding="async"`, falling back to static initial-letter tiles when no cover exists.

## 2. Backend & Scanner Constraints (Rust + Tauri v2)
- **Minimal Release Binary & RAM Footprint:** Keep `[profile.release]` configured with:
  - `lto = true`
  - `opt-level = "z"`
  - `codegen-units = 1`
  - `panic = "abort"`
  - `strip = true`
- **No Full-Disk Crawls:** Game discovery (`src-tauri/src/scanner.rs`) must ONLY read fast launcher manifests, Windows Registry keys, and shallow directories (`max_depth <= 3`). Always run `scan_games` on a background blocking thread (`tauri::async_runtime::spawn_blocking`) so the UI never freezes.
- **Deduplication & Ignore Memory:**
  - Normalize `exe_path` (slash cleanup + lowercase on Windows) before deduplication.
  - Keep `games.json` schema strictly `{ "games": [...], "ignored_paths": [...] }` inside `app.path().app_data_dir()`.
  - Removing an auto-detected game records its normalized path in `ignored_paths` so future rescans never re-add it.
- **Clean Detached Process Handoff:**
  - Validate `exe_path` exists and is a regular file before saving or launching.
  - Spawn games with `DETACHED_PROCESS` on Windows (`std::os::windows::process::CommandExt`) and null stdio handles so closing the launcher never terminates the game.
  - Immediately release 100% of launcher resources after launch by calling `app.exit(0)` (default) or `window.hide()`.

## 3. Tauri v2 Packaging & Security Rules
- **Capabilities:** Only grant least-privilege permissions in `src-tauri/capabilities/main.json` (`core:default`, `updater:default`, `process:default`, `dialog:default`, `core:window:allow-close`, `core:window:allow-hide`).
- **Windows Installer Naming:** Keep `productName` in `tauri.conf.json` free of apostrophes (`"Iwuls Game Launcher"`) to avoid NSIS/WiX quoting issues, while rendering `"Iwul's Game Launcher"` in the window title and UI.
- **Updater Safety:** Never commit private signing keys (`*.key`) or key passwords. Always verify `createUpdaterArtifacts: true` and valid `pubkey` + `endpoints` before shipping a release.
