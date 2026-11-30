---
description: Checklist for signing, building, and publishing a self-updating Tauri v2 release of Iwul's Game Launcher
---

# Release & Self-Update Workflow

Follow this checklist whenever cutting a new signed release of **Iwul's Game Launcher**.

## 1. Pre-Release Checks
1. Verify no low-spec guardrails were violated (`.agent/rules/low-spec-architecture.md`):
   - No `setInterval`, `requestAnimationFrame`, `backdrop-filter`, `blur`, heavy `box-shadow`, or infinite `@keyframes`.
   - Rust release profile retains `lto = true`, `opt-level = "z"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.
2. Run Rust verification tests:
   ```powershell
   cargo test --manifest-path src-tauri/Cargo.toml
   ```

## 2. Bump Version Numbers
Update the semantic version (e.g., `0.1.0` -> `0.2.0`) consistently across all four files:
1. `package.json` (`"version"`)
2. `src-tauri/Cargo.toml` (`version`)
3. `src-tauri/tauri.conf.json` (`"version"`)
4. `release-manifest/latest.json` (`"version"`, `"pub_date"`, `"notes"`, and artifact URL)

## 3. Ensure Signing Keys Are Configured
- If this is the very first release, generate a keypair once and store the private key safely outside the repo:
  ```powershell
  npx tauri signer generate -w "$env:USERPROFILE\.tauri\iwuls-game-launcher.key"
  ```
- Paste the contents of `iwuls-game-launcher.key.pub` into `src-tauri/tauri.conf.json` -> `plugins.updater.pubkey`.
- Confirm `src-tauri/tauri.conf.json` -> `plugins.updater.endpoints` points to your hosted `latest.json` URL.

## 4. Build Signed Updater Artifacts
Export the private key (and password if set) in your shell session, then run the production build:
```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$env:USERPROFILE\.tauri\iwuls-game-launcher.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
npm run build
```
Locate the generated Windows artifacts under `src-tauri/target/release/bundle/nsis/`:
- Installer binary: `Iwuls Game Launcher_<VERSION>_x64-setup.exe`
- Signature file: `Iwuls Game Launcher_<VERSION>_x64-setup.exe.sig`

## 5. Update `release-manifest/latest.json`
1. Copy the exact single-line string inside `Iwuls Game Launcher_<VERSION>_x64-setup.exe.sig`.
2. Paste it into `release-manifest/latest.json` -> `platforms["windows-x86_64"].signature`.
3. Update `platforms["windows-x86_64"].url` to the direct download URL of the new installer binary on GitHub Releases.
4. Update `pub_date` to current UTC ISO-8601 format (e.g. `2026-11-30T14:30:00Z`) and write concise `notes`.

## 6. Publish & Verify
1. Create a GitHub Release tagged `v<VERSION>`.
2. Upload BOTH:
   - `Iwuls Game Launcher_<VERSION>_x64-setup.exe`
   - `release-manifest/latest.json` (named `latest.json` in release assets)
3. Launch the previous installed version, click **Check Updates**, verify version & notes display cleanly, install, and confirm automatic relaunch into the new version.
