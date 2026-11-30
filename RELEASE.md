# Release & Self-Updating Guide — Iwul's Game Launcher

This guide covers building **Iwul's Game Launcher** for low-spec Windows PCs, generating cryptographic Tauri v2 signing keys, building signed updater artifacts, and publishing self-updating releases.

---

## Prerequisites

1. **Node.js** (v18+): for running `@tauri-apps/cli`.
2. **Rust toolchain** (`rustup`, `rustc`, `cargo`): install from [https://rustup.rs](https://rustup.rs).
3. **Windows C++ Build Tools**: Visual Studio Build Tools with the **Desktop development with C++** workload.
4. **WebView2 Runtime**: Pre-installed on Windows 10/11.

Install the local Tauri CLI dependency once:

```powershell
npm install
```

> **PowerShell tip:** If Windows PowerShell blocks `npm.ps1` / `npx.ps1` due to script execution policy, use `npm.cmd` and `npx.cmd` instead (e.g., `npm.cmd install`, `npm.cmd run build`).

Run locally in development mode:

```powershell
npm run tauri dev
```

---

## Step 1: Generate Tauri Signing Keys (One-Time Setup)

Generate a Minisign keypair and store the private key **outside** this repository (never commit `*.key` files):

### PowerShell (Windows)
```powershell
New-Item -ItemType Directory -Force -Path "$env:USERPROFILE\.tauri" | Out-Null
npx tauri signer generate -w "$env:USERPROFILE\.tauri\iwuls-game-launcher.key"
```

### Bash / macOS / Linux
```bash
mkdir -p ~/.tauri
npx tauri signer generate -w ~/.tauri/iwuls-game-launcher.key
```

When prompted, enter a strong password (or press Enter for an empty password). Two files will be created:
- Private key: `~/.tauri/iwuls-game-launcher.key` (**keep secret; back up safely**)
- Public key: `~/.tauri/iwuls-game-launcher.key.pub` (**embed in `tauri.conf.json`**)

Copy the entire contents of `iwuls-game-launcher.key.pub` into `src-tauri/tauri.conf.json`:

```json
"plugins": {
  "updater": {
    "pubkey": "<PASTE_CONTENTS_OF_KEY_PUB_HERE>",
    "endpoints": [
      "https://github.com/<YOUR_GITHUB_USERNAME>/iwuls-game-launcher/releases/latest/download/latest.json"
    ]
  }
}
```

> **Note on `productName`:** `tauri.conf.json` intentionally uses `"productName": "Iwuls Game Launcher"` (without an apostrophe) so NSIS/WiX Windows installers compile cleanly and produce URL-safe release filenames, while the window title and UI display **"Iwul's Game Launcher"**.

---

## Step 2: Build Signed Updater Artifacts

Export your private key into `TAURI_SIGNING_PRIVATE_KEY` (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if you set a password), then run the optimized release build (`opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`):

### PowerShell (Windows)
```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$env:USERPROFILE\.tauri\iwuls-game-launcher.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""   # Set your password if you created one
npm run tauri build
```

### Bash
```bash
export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/iwuls-game-launcher.key)"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
npm run tauri build
```

Because `"createUpdaterArtifacts": true` is enabled in `src-tauri/tauri.conf.json`, Tauri produces signed installer artifacts under:

```text
src-tauri/target/release/bundle/nsis/
├── Iwuls Game Launcher_<VERSION>_x64-setup.exe
└── Iwuls Game Launcher_<VERSION>_x64-setup.exe.sig
```

---

## Step 3: Update `release-manifest/latest.json`

Read the generated `.sig` file:

```powershell
Get-Content -Raw "src-tauri\target\release\bundle\nsis\Iwuls Game Launcher_0.1.0_x64-setup.exe.sig"
```

Update `release-manifest/latest.json`:
1. Set `"version"` to match the new release (e.g., `"0.2.0"`).
2. Set `"notes"` to a short human-readable changelog.
3. Set `"pub_date"` to the current UTC timestamp in RFC 3339 format (e.g., `"2026-11-30T15:00:00Z"`).
4. Paste the exact contents of the `.sig` file into `platforms["windows-x86_64"].signature`.
5. Set `platforms["windows-x86_64"].url` to the exact GitHub Release download URL for the installer (note that GitHub replaces spaces in uploaded asset filenames with dots `.`—verify the exact asset URL after uploading!).

```json
{
  "version": "0.2.0",
  "notes": "Improved Xbox/Riot scanner speed and added launch handoff toggle.",
  "pub_date": "2026-11-30T15:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "signature": "<EXACT_CONTENTS_OF_DOT_SIG_FILE>",
      "url": "https://github.com/<YOUR_GITHUB_USERNAME>/iwuls-game-launcher/releases/download/v0.2.0/Iwuls.Game.Launcher_0.2.0_x64-setup.exe"
    }
  }
}
```

---

## Step 4: Bump Versions & Publish a New Release

To ship version `0.2.0` (or any subsequent update):

1. **Bump the version consistently** in:
   - `package.json` (`"version": "0.2.0"`)
   - `src-tauri/Cargo.toml` (`version = "0.2.0"`)
   - `src-tauri/tauri.conf.json` (`"version": "0.2.0"`)
2. **Run tests & build signed artifacts**:
   ```powershell
   cargo test --manifest-path src-tauri/Cargo.toml
   $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$env:USERPROFILE\.tauri\iwuls-game-launcher.key"
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
   npm run tauri build
   ```
3. **Update `release-manifest/latest.json`** with the new version, notes, UTC `pub_date`, `.sig` signature, and installer URL.
4. **Create a GitHub Release** tagged `v0.2.0` and upload BOTH assets:
   - `Iwuls Game Launcher_0.2.0_x64-setup.exe`
   - `release-manifest/latest.json` (uploaded as `latest.json`)
5. **Verify the self-update flow**:
   - Open an older installed version of **Iwul's Game Launcher**.
   - Click **Check Updates**.
   - Confirm the banner shows `v0.1.0 -> v0.2.0` and the release notes.
   - Click **Install & Relaunch** to verify cryptographic signature verification, installation, and automatic relaunch.
