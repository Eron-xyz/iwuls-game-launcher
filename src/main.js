'use strict';

/**
 * Iwul's Game Launcher — Pure Vanilla Frontend Controller
 * Strict Low-Spec Guarantees:
 * - Zero polling timers (no setInterval)
 * - Zero animation loops (no requestAnimationFrame)
 * - Single-pass DocumentFragment rendering on explicit user/startup events only
 */

(function () {
  const STORAGE_KEY_HANDOFF = 'iwuls_after_launch_mode';

  const SOURCE_LABELS = {
    steam: 'Steam',
    epic: 'Epic',
    gog: 'GOG',
    riot: 'Riot',
    xbox: 'Xbox',
    local: 'Local',
    manual: 'Manual',
  };

  // Application state (plain in-memory values, zero reactive framework overhead)
  let allGames = [];
  let activeSource = 'all';
  let searchQuery = '';
  let isScanning = false;
  let pendingUpdate = null;

  // DOM references
  const dom = {
    libraryCount: document.getElementById('library-count'),
    btnRescan: document.getElementById('btn-rescan'),
    btnToggleAdd: document.getElementById('btn-toggle-add'),
    btnCheckUpdates: document.getElementById('btn-check-updates'),

    updaterBar: document.getElementById('updater-bar'),
    updaterTitle: document.getElementById('updater-title'),
    updaterMessage: document.getElementById('updater-message'),
    updaterNotes: document.getElementById('updater-notes'),
    btnInstallUpdate: document.getElementById('btn-install-update'),
    btnDismissUpdate: document.getElementById('btn-dismiss-update'),

    manualPanel: document.getElementById('manual-add-panel'),
    manualForm: document.getElementById('manual-add-form'),
    manualError: document.getElementById('manual-form-error'),
    btnCloseAdd: document.getElementById('btn-close-add'),
    btnCancelAdd: document.getElementById('btn-cancel-add'),
    btnSubmitAdd: document.getElementById('btn-submit-add'),
    btnBrowseExe: document.getElementById('btn-browse-exe'),
    btnBrowseWorkdir: document.getElementById('btn-browse-workdir'),
    btnBrowseCover: document.getElementById('btn-browse-cover'),
    inputName: document.getElementById('input-name'),
    inputExe: document.getElementById('input-exe'),
    inputWorkdir: document.getElementById('input-workdir'),
    inputArgs: document.getElementById('input-args'),
    inputCover: document.getElementById('input-cover'),

    searchInput: document.getElementById('search-input'),
    sourceFilters: document.getElementById('source-filters'),
    selectHandoff: document.getElementById('select-handoff'),

    statusBar: document.getElementById('status-bar'),
    statusText: document.getElementById('status-text'),
    btnDismissStatus: document.getElementById('btn-dismiss-status'),

    gameGrid: document.getElementById('game-grid'),
    emptyState: document.getElementById('empty-state'),
    emptyTitle: document.getElementById('empty-title'),
    emptyDescription: document.getElementById('empty-description'),
    btnEmptyRescan: document.getElementById('btn-empty-rescan'),
    btnEmptyAdd: document.getElementById('btn-empty-add'),
  };

  // =========================================================================
  // Tauri v2 Global Bridge (Works with withGlobalTauri: true, Zero Bundler)
  // =========================================================================

  function getTauriCore() {
    const tauri = window.__TAURI__;
    if (!tauri || !tauri.core || typeof tauri.core.invoke !== 'function') {
      throw new Error('Tauri runtime is unavailable. Launch this app via Tauri.');
    }
    return tauri.core;
  }

  function invoke(command, args) {
    return getTauriCore().invoke(command, args);
  }

  function toAssetUrl(filePath) {
    if (!filePath) return '';
    try {
      const core = getTauriCore();
      if (typeof core.convertFileSrc === 'function') {
        return core.convertFileSrc(filePath);
      }
    } catch (_) {
      // Fallback handled by image error handler.
    }
    return '';
  }

  async function openNativeDialog(options) {
    const tauri = window.__TAURI__;
    if (tauri && tauri.dialog && typeof tauri.dialog.open === 'function') {
      return tauri.dialog.open(options);
    }
    return invoke('plugin:dialog|open', { options });
  }

  async function checkTauriUpdate() {
    const tauri = window.__TAURI__;
    if (tauri && tauri.updater && typeof tauri.updater.check === 'function') {
      return tauri.updater.check();
    }

    const metadata = await invoke('plugin:updater|check', {});
    if (!metadata) {
      return null;
    }

    return {
      rid: metadata.rid,
      currentVersion: metadata.currentVersion,
      version: metadata.version,
      date: metadata.date || '',
      body: metadata.body || '',
      async downloadAndInstall(onEvent) {
        const core = getTauriCore();
        const channel = new core.Channel();
        if (typeof onEvent === 'function') {
          channel.onmessage = onEvent;
        }
        await invoke('plugin:updater|download_and_install', {
          rid: metadata.rid,
          onEvent: channel,
        });
      },
      async close() {
        try {
          await invoke('plugin:resources|close', { rid: metadata.rid });
        } catch (_) {
          // Safe to ignore if resource was already consumed or closed.
        }
      },
    };
  }

  async function relaunchTauriApp() {
    const tauri = window.__TAURI__;
    if (tauri && tauri.process && typeof tauri.process.relaunch === 'function') {
      return tauri.process.relaunch();
    }
    return invoke('plugin:process|restart');
  }

  // =========================================================================
  // UI Helpers
  // =========================================================================

  function formatError(err) {
    if (!err) return 'Unknown error.';
    if (typeof err === 'string') return err;
    if (typeof err.message === 'string') return err.message;
    return String(err);
  }

  function showStatus(message, isError = false) {
    dom.statusText.textContent = message;
    dom.statusBar.classList.toggle('is-error', isError);
    dom.statusBar.hidden = false;
  }

  function hideStatus() {
    dom.statusBar.hidden = true;
    dom.statusText.textContent = '';
    dom.statusBar.classList.remove('is-error');
  }

  function setScanningUi(active) {
    isScanning = active;
    dom.btnRescan.disabled = active;
    dom.btnEmptyRescan.disabled = active;
    dom.btnRescan.textContent = active ? 'Scanning...' : 'Rescan Games';
  }

  function getInitials(name) {
    const words = String(name || '')
      .trim()
      .split(/[\s\-_:]+/)
      .filter(Boolean);
    if (words.length === 0) return '?';
    if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
    return (words[0][0] + words[1][0]).toUpperCase();
  }

  function parseLaunchArgs(raw) {
    const text = String(raw || '').trim();
    if (!text) return [];

    const args = [];
    let current = '';
    let inQuotes = false;

    for (let i = 0; i < text.length; i += 1) {
      const ch = text[i];
      if (ch === '"') {
        inQuotes = !inQuotes;
      } else if (/\s/.test(ch) && !inQuotes) {
        if (current) {
          args.push(current);
          current = '';
        }
      } else {
        current += ch;
      }
    }
    if (current) {
      args.push(current);
    }
    return args;
  }

  function createFallbackCover(game) {
    const fallback = document.createElement('div');
    const sourceKey = SOURCE_LABELS[game.source] ? game.source : 'local';
    fallback.className = `cover-fallback tint-${sourceKey}`;

    const initials = document.createElement('span');
    initials.className = 'cover-initials';
    initials.textContent = getInitials(game.name);

    const sub = document.createElement('span');
    sub.className = 'cover-sublabel';
    sub.textContent = SOURCE_LABELS[sourceKey] || 'Game';

    fallback.appendChild(initials);
    fallback.appendChild(sub);
    return fallback;
  }

  // =========================================================================
  // Rendering (Single DocumentFragment Pass)
  // =========================================================================

  function getFilteredGames() {
    const q = searchQuery.trim().toLowerCase();
    return allGames.filter((game) => {
      if (activeSource !== 'all' && game.source !== activeSource) {
        return false;
      }
      if (q && !game.name.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }

  function renderLibrary() {
    const total = allGames.length;
    const filtered = getFilteredGames();

    dom.libraryCount.textContent =
      filtered.length === total
        ? `${total} ${total === 1 ? 'game' : 'games'}`
        : `${filtered.length} of ${total} games`;

    dom.gameGrid.textContent = '';

    if (filtered.length === 0) {
      dom.emptyState.hidden = false;
      if (total > 0) {
        dom.emptyTitle.textContent = 'No Matching Games';
        dom.emptyDescription.textContent =
          'No games match your current search or source filter.';
      } else {
        dom.emptyTitle.textContent = 'No Games Found';
        dom.emptyDescription.textContent =
          'Click Rescan Games to discover Steam, Epic, GOG, Riot, Xbox, and local PC games, or add a custom executable manually.';
      }
      return;
    }

    dom.emptyState.hidden = true;
    const fragment = document.createDocumentFragment();

    for (const game of filtered) {
      const card = document.createElement('article');
      card.className = 'game-card';
      card.dataset.gameId = game.id;

      // Cover area
      const cover = document.createElement('div');
      cover.className = 'card-cover';

      if (game.cover_path) {
        const imgUrl = toAssetUrl(game.cover_path);
        if (imgUrl) {
          const img = document.createElement('img');
          img.src = imgUrl;
          img.alt = `${game.name} cover`;
          img.loading = 'lazy';
          img.decoding = 'async';
          img.addEventListener('error', () => {
            img.remove();
            cover.appendChild(createFallbackCover(game));
          }, { once: true });
          cover.appendChild(img);
        } else {
          cover.appendChild(createFallbackCover(game));
        }
      } else {
        cover.appendChild(createFallbackCover(game));
      }

      const badge = document.createElement('span');
      badge.className = 'source-badge';
      badge.textContent = SOURCE_LABELS[game.source] || game.source;
      cover.appendChild(badge);

      // Card body
      const body = document.createElement('div');
      body.className = 'card-body';

      const title = document.createElement('h3');
      title.className = 'game-title';
      title.textContent = game.name;
      title.title = game.name;

      const exeLabel = document.createElement('p');
      exeLabel.className = 'game-path';
      exeLabel.textContent = game.exe_path;
      exeLabel.title = game.exe_path;

      const actions = document.createElement('div');
      actions.className = 'card-actions';

      const playBtn = document.createElement('button');
      playBtn.type = 'button';
      playBtn.className = 'btn-play';
      playBtn.dataset.action = 'play';
      playBtn.dataset.id = game.id;
      playBtn.textContent = 'Play';

      const removeBtn = document.createElement('button');
      removeBtn.type = 'button';
      removeBtn.className = 'btn-remove';
      removeBtn.dataset.action = 'remove';
      removeBtn.dataset.id = game.id;
      removeBtn.textContent = 'Remove';
      removeBtn.title = 'Remove game from launcher';

      actions.appendChild(playBtn);
      actions.appendChild(removeBtn);

      body.appendChild(title);
      body.appendChild(exeLabel);
      body.appendChild(actions);

      card.appendChild(cover);
      card.appendChild(body);
      fragment.appendChild(card);
    }

    dom.gameGrid.appendChild(fragment);
  }

  // =========================================================================
  // Library Operations
  // =========================================================================

  async function loadInitialLibrary() {
    try {
      const games = await invoke('list_games');
      allGames = Array.isArray(games) ? games : [];
      renderLibrary();

      // Automatic first-launch discovery when games.json does not exist yet or is empty.
      if (allGames.length === 0) {
        await runGameScan(true);
      }
    } catch (err) {
      showStatus(`Failed to load library: ${formatError(err)}`, true);
      renderLibrary();
    }
  }

  async function runGameScan(isAutoFirstLaunch = false) {
    if (isScanning) return;
    setScanningUi(true);
    showStatus(
      isAutoFirstLaunch
        ? 'First launch: scanning Steam, Epic, GOG, Riot, Xbox, and Games folders...'
        : 'Scanning installed PC games...'
    );

    try {
      const result = await invoke('scan_games');
      allGames = Array.isArray(result && result.games) ? result.games : [];
      renderLibrary();

      const added = typeof result.added_count === 'number' ? result.added_count : 0;
      const total = allGames.length;
      if (added > 0) {
        showStatus(`Scan complete: added ${added} new ${added === 1 ? 'game' : 'games'} (${total} total).`);
      } else if (total > 0) {
        showStatus(`Scan complete: library is up to date (${total} ${total === 1 ? 'game' : 'games'}).`);
      } else {
        showStatus('Scan complete: no games detected automatically. Use "+ Manual Add" to add any .exe.');
      }
    } catch (err) {
      showStatus(`Game scan failed: ${formatError(err)}`, true);
    } finally {
      setScanningUi(false);
    }
  }

  async function handleLaunchGame(id, buttonEl) {
    const mode = dom.selectHandoff.value === 'hide' ? 'hide' : 'close';
    if (buttonEl) {
      buttonEl.disabled = true;
      buttonEl.textContent = 'Launching...';
    }

    try {
      await invoke('launch_game', {
        id,
        afterLaunch: mode,
      });
      if (mode === 'hide' && buttonEl) {
        buttonEl.disabled = false;
        buttonEl.textContent = 'Play';
      }
    } catch (err) {
      if (buttonEl) {
        buttonEl.disabled = false;
        buttonEl.textContent = 'Play';
      }
      showStatus(`Launch failed: ${formatError(err)}`, true);
    }
  }

  async function handleRemoveGame(id, buttonEl) {
    // Two-step inline confirmation avoids blocking modal dialogs on low-spec PCs.
    if (!buttonEl.classList.contains('is-confirming')) {
      resetAllRemoveConfirmations();
      buttonEl.classList.add('is-confirming');
      buttonEl.textContent = 'Confirm?';
      return;
    }

    buttonEl.disabled = true;
    try {
      const updated = await invoke('remove_game', { id });
      allGames = Array.isArray(updated) ? updated : allGames.filter((g) => g.id !== id);
      renderLibrary();
      showStatus('Game removed from library.');
    } catch (err) {
      buttonEl.disabled = false;
      buttonEl.classList.remove('is-confirming');
      buttonEl.textContent = 'Remove';
      showStatus(`Remove failed: ${formatError(err)}`, true);
    }
  }

  function resetAllRemoveConfirmations() {
    const activeButtons = dom.gameGrid.querySelectorAll('.btn-remove.is-confirming');
    for (const btn of activeButtons) {
      btn.classList.remove('is-confirming');
      btn.textContent = 'Remove';
    }
  }

  // =========================================================================
  // Manual Add Form & Native File Pickers
  // =========================================================================

  function setManualPanelVisible(visible) {
    dom.manualPanel.hidden = !visible;
    dom.btnToggleAdd.setAttribute('aria-expanded', String(visible));
    dom.manualError.hidden = true;
    dom.manualError.textContent = '';

    if (visible) {
      dom.inputName.focus();
    } else {
      dom.manualForm.reset();
    }
  }

  function showManualFormError(msg) {
    dom.manualError.textContent = msg;
    dom.manualError.hidden = false;
  }

  function extractFileStem(filePath) {
    const normalized = String(filePath || '').replace(/\\/g, '/');
    const file = normalized.split('/').pop() || '';
    return file.replace(/\.[^.]+$/, '');
  }

  async function handleBrowseExe() {
    try {
      const selected = await openNativeDialog({
        multiple: false,
        directory: false,
        title: 'Select Game Executable',
        filters: [
          { name: 'Game Executables', extensions: ['exe', 'bat', 'cmd', 'lnk'] },
          { name: 'All Files', extensions: ['*'] },
        ],
      });
      if (typeof selected === 'string' && selected) {
        dom.inputExe.value = selected;
        if (!dom.inputName.value.trim()) {
          dom.inputName.value = extractFileStem(selected);
        }
      }
    } catch (err) {
      showManualFormError(`Could not open file picker: ${formatError(err)}`);
    }
  }

  async function handleBrowseWorkdir() {
    try {
      const selected = await openNativeDialog({
        multiple: false,
        directory: true,
        title: 'Select Working Directory',
      });
      if (typeof selected === 'string' && selected) {
        dom.inputWorkdir.value = selected;
      }
    } catch (err) {
      showManualFormError(`Could not open folder picker: ${formatError(err)}`);
    }
  }

  async function handleBrowseCover() {
    try {
      const selected = await openNativeDialog({
        multiple: false,
        directory: false,
        title: 'Select Cover Image',
        filters: [
          { name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp'] },
        ],
      });
      if (typeof selected === 'string' && selected) {
        dom.inputCover.value = selected;
      }
    } catch (err) {
      showManualFormError(`Could not open image picker: ${formatError(err)}`);
    }
  }

  async function handleSubmitManualAdd(event) {
    event.preventDefault();
    dom.manualError.hidden = true;

    const name = dom.inputName.value.trim();
    const exePath = dom.inputExe.value.trim();
    const workingDir = dom.inputWorkdir.value.trim();
    const args = parseLaunchArgs(dom.inputArgs.value);
    const coverPath = dom.inputCover.value.trim();

    if (!name) {
      showManualFormError('Please enter a game name.');
      dom.inputName.focus();
      return;
    }
    if (!exePath) {
      showManualFormError('Please enter or browse to an executable (.exe) path.');
      dom.inputExe.focus();
      return;
    }

    dom.btnSubmitAdd.disabled = true;
    dom.btnSubmitAdd.textContent = 'Saving...';

    try {
      const added = await invoke('add_game', {
        input: {
          name,
          exe_path: exePath,
          working_dir: workingDir || null,
          args,
          cover_path: coverPath || null,
        },
      });

      allGames.push(added);
      allGames.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
      setManualPanelVisible(false);
      renderLibrary();
      showStatus(`Added "${added.name}" to your library.`);
    } catch (err) {
      showManualFormError(formatError(err));
    } finally {
      dom.btnSubmitAdd.disabled = false;
      dom.btnSubmitAdd.textContent = 'Add to Library';
    }
  }

  // =========================================================================
  // Self-Updater Flow (Manual Check -> Review Notes -> Download & Relaunch)
  // =========================================================================

  function showUpdaterBanner({ title, message, notes = '', canInstall = false, isError = false }) {
    dom.updaterTitle.textContent = title;
    dom.updaterMessage.textContent = message;
    dom.updaterBar.classList.toggle('is-error', isError);

    if (notes && notes.trim()) {
      dom.updaterNotes.textContent = notes.trim();
      dom.updaterNotes.hidden = false;
    } else {
      dom.updaterNotes.textContent = '';
      dom.updaterNotes.hidden = true;
    }

    dom.btnInstallUpdate.hidden = !canInstall;
    dom.btnInstallUpdate.disabled = false;
    dom.btnInstallUpdate.textContent = 'Install & Relaunch';
    dom.updaterBar.hidden = false;
  }

  async function clearPendingUpdate() {
    if (pendingUpdate && typeof pendingUpdate.close === 'function') {
      try {
        await pendingUpdate.close();
      } catch (_) {
        // Ignore cleanup failure.
      }
    }
    pendingUpdate = null;
  }

  async function handleCheckUpdates() {
    dom.btnCheckUpdates.disabled = true;
    dom.btnCheckUpdates.textContent = 'Checking...';
    await clearPendingUpdate();

    showUpdaterBanner({
      title: 'Checking for updates',
      message: 'Contacting release manifest...',
    });

    try {
      const update = await checkTauriUpdate();
      if (!update) {
        showUpdaterBanner({
          title: 'Up to date',
          message: "You are already running the latest version of Iwul's Game Launcher.",
        });
        return;
      }

      pendingUpdate = update;
      const versionInfo = update.currentVersion
        ? `v${update.currentVersion} → v${update.version}`
        : `v${update.version}`;

      showUpdaterBanner({
        title: `Update Available (${versionInfo})`,
        message: 'Ready to download, verify signature, install, and relaunch.',
        notes: update.body || 'No release notes provided.',
        canInstall: true,
      });
    } catch (err) {
      showUpdaterBanner({
        title: 'Update check failed',
        message: formatError(err),
        isError: true,
      });
    } finally {
      dom.btnCheckUpdates.disabled = false;
      dom.btnCheckUpdates.textContent = 'Check Updates';
    }
  }

  async function handleInstallUpdate() {
    if (!pendingUpdate) return;

    dom.btnInstallUpdate.disabled = true;
    dom.btnDismissUpdate.disabled = true;
    dom.btnCheckUpdates.disabled = true;
    dom.btnInstallUpdate.textContent = 'Installing...';

    let totalBytes = 0;
    let downloadedBytes = 0;

    try {
      await pendingUpdate.downloadAndInstall((progressEvent) => {
        if (!progressEvent || !progressEvent.event) return;

        if (progressEvent.event === 'Started') {
          totalBytes = Number(progressEvent.data && progressEvent.data.contentLength) || 0;
          downloadedBytes = 0;
          dom.updaterMessage.textContent = 'Downloading signed update package...';
        } else if (progressEvent.event === 'Progress') {
          downloadedBytes += Number(progressEvent.data && progressEvent.data.chunkLength) || 0;
          if (totalBytes > 0) {
            const pct = Math.min(100, Math.round((downloadedBytes / totalBytes) * 100));
            dom.updaterMessage.textContent = `Downloading update: ${pct}%`;
          } else {
            const mb = (downloadedBytes / (1024 * 1024)).toFixed(1);
            dom.updaterMessage.textContent = `Downloading update: ${mb} MB`;
          }
        } else if (progressEvent.event === 'Finished') {
          dom.updaterMessage.textContent = 'Download complete. Installing and relaunching...';
        }
      });

      pendingUpdate = null;
      await relaunchTauriApp();
    } catch (err) {
      showUpdaterBanner({
        title: 'Update install failed',
        message: formatError(err),
        canInstall: Boolean(pendingUpdate),
        isError: true,
      });
    } finally {
      dom.btnDismissUpdate.disabled = false;
      dom.btnCheckUpdates.disabled = false;
    }
  }

  // =========================================================================
  // Event Binding
  // =========================================================================

  function initHandoffPreference() {
    const saved = window.localStorage.getItem(STORAGE_KEY_HANDOFF);
    if (saved === 'hide' || saved === 'close') {
      dom.selectHandoff.value = saved;
    }
    dom.selectHandoff.addEventListener('change', () => {
      window.localStorage.setItem(STORAGE_KEY_HANDOFF, dom.selectHandoff.value);
    });
  }

  function bindEvents() {
    dom.btnRescan.addEventListener('click', () => runGameScan(false));
    dom.btnEmptyRescan.addEventListener('click', () => runGameScan(false));

    dom.btnToggleAdd.addEventListener('click', () => {
      setManualPanelVisible(dom.manualPanel.hidden);
    });
    dom.btnEmptyAdd.addEventListener('click', () => setManualPanelVisible(true));
    dom.btnCloseAdd.addEventListener('click', () => setManualPanelVisible(false));
    dom.btnCancelAdd.addEventListener('click', () => setManualPanelVisible(false));

    dom.btnBrowseExe.addEventListener('click', handleBrowseExe);
    dom.btnBrowseWorkdir.addEventListener('click', handleBrowseWorkdir);
    dom.btnBrowseCover.addEventListener('click', handleBrowseCover);
    dom.manualForm.addEventListener('submit', handleSubmitManualAdd);

    dom.btnCheckUpdates.addEventListener('click', handleCheckUpdates);
    dom.btnInstallUpdate.addEventListener('click', handleInstallUpdate);
    dom.btnDismissUpdate.addEventListener('click', async () => {
      await clearPendingUpdate();
      dom.updaterBar.hidden = true;
    });

    dom.btnDismissStatus.addEventListener('click', hideStatus);

    dom.searchInput.addEventListener('input', () => {
      searchQuery = dom.searchInput.value;
      renderLibrary();
    });

    dom.sourceFilters.addEventListener('click', (event) => {
      const btn = event.target.closest('button[data-source]');
      if (!btn) return;

      activeSource = btn.dataset.source || 'all';
      const chips = dom.sourceFilters.querySelectorAll('.chip');
      for (const chip of chips) {
        chip.classList.toggle('is-active', chip === btn);
      }
      renderLibrary();
    });

    // Event delegation for game cards (single listener for the whole grid)
    dom.gameGrid.addEventListener('click', (event) => {
      const btn = event.target.closest('button[data-action]');
      if (!btn) {
        resetAllRemoveConfirmations();
        return;
      }

      const action = btn.dataset.action;
      const id = btn.dataset.id;
      if (!id) return;

      if (action === 'play') {
        resetAllRemoveConfirmations();
        handleLaunchGame(id, btn);
      } else if (action === 'remove') {
        handleRemoveGame(id, btn);
      }
    });

    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        resetAllRemoveConfirmations();
        if (!dom.manualPanel.hidden) {
          setManualPanelVisible(false);
        }
      }
    });
  }

  document.addEventListener('DOMContentLoaded', () => {
    initHandoffPreference();
    bindEvents();
    loadInitialLibrary();
  });
})();
