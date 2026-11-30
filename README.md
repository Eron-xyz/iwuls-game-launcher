# iwuls-game-launcher

**Iwul's Game Launcher** is an ultra-lightweight desktop game launcher built with **Rust + Tauri v2** and pure Vanilla HTML/CSS/JS, engineered specifically for low-spec PCs (2–4 GB RAM, older dual-core CPUs, integrated GPUs).

## Highlights
- **Zero Background Overhead:** No web frameworks, bundlers, videos, WebGL, animation loops, polling timers, or GPU-heavy CSS effects.
- **Automatic PC Game Discovery:** Fast, manifest/registry-first scanning across **Steam** (with local cover art), **Epic Games**, **GOG Galaxy**, **Riot Games**, **Xbox**, and shallow local `Games` folders (max depth 3), with smart non-game `.exe` filtering, deduplication, and ignore memory.
- **Detached Game Launch & Resource Handoff:** Spawns games as detached OS processes (`DETACHED_PROCESS`) and immediately exits (`app.exit(0)`, default) or hides the launcher so 100% of system resources go to the game.
- **Signed Self-Updates:** Built-in Tauri v2 updater with cryptographic signature verification and one-click install & relaunch.

See [RELEASE.md](RELEASE.md) for building, signing, and releasing instructions.
