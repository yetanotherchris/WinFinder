# 056 — Keep Running in Background (Single Instance)

- **Status:** Archived
- **Date:** 2026-11-30
- **Request:** "I want to add a setting to keep winfinder in the taskbar tray, or in the background, so it's only one instance and launches faster the second time. ... it doesn't need to be a tray icon, on second thoughts - just a hidden window as you said with window.hide()"

## Summary
Add a **Keep running in background** setting under Settings → General → Window that hides the WinFinder window instead of exiting on close, paired with single-instance enforcement so re-launching WinFinder wakes the existing hidden window almost instantly without a tray icon.

## Requirements
- [x] Add `keepRunningInBackground` boolean setting (default `false`) to `AppSettings` in Rust (`src-tauri/src/lib.rs`) and TypeScript (`src/types.ts`, `src/App.tsx`), persisted in `~/.winfinder/config.json`.
- [x] Add a **Keep running in background** toggle row in `SettingsDialog.tsx` under **General → Window** explaining that closing hides the window for faster reopening and that `Ctrl+Q` quits completely, plus a **Quit WinFinder** button in the Settings footer when the setting is enabled.
- [x] Register `tauri-plugin-single-instance` so launching WinFinder when an instance is already running (visible or hidden) focuses/un-hides the existing window instead of spawning a duplicate instance.
- [x] When a second instance is launched with a CLI path argument, resolve it against the second instance's working directory and emit an `open-path` event so the existing WinFinder window navigates the current tab to that path (preserving Back history).
- [x] When `keep_running_in_background` is enabled and `CloseRequested` fires (and the user did not request a full quit), save window bounds/state, stop the active directory watcher, prevent close, and call `window.hide()`.
- [x] When the hidden window is revealed again, emit `window-revealed` so the frontend re-attaches the directory watcher and silently refreshes the active directory listing.
- [x] Provide a `quit_app` Tauri command wired to `Ctrl+Q` (and `Cmd+Q` on macOS) and the Settings **Quit WinFinder** button so users can fully exit the process cleanly.

## Edge Cases
- **Setting toggled on during a session:** Because `tauri-plugin-single-instance` is registered at startup, enabling the setting takes effect immediately on the next close without requiring an app restart.
- **Setting toggled off while running:** Closing the window exits the app normally as before.
- **Minimized window on second launch:** Call `window.unminimize()` before `window.show()` and `window.set_focus()` so minimized windows restore properly.
- **Directory watcher while hidden:** Stopping `DirWatcherManager` on hide avoids holding open directory handles or consuming resources while idle; revealing the window re-establishes watching and refreshes the current folder.
- **Browser-only dev mode (`npm run dev`):** Setting persists in `localStorage` and `quit_app` / event listeners guard on `isTauriRuntime()`.

## Implementation Notes
- `src-tauri/Cargo.toml`: Add `tauri-plugin-single-instance = "2"`.
- `src-tauri/src/lib.rs`: Add `keep_running_in_background` to `AppSettings`, register single-instance plugin, add `quit_app` command, handle `CloseRequested` with `prevent_close()` + `hide()`.
- `src/types.ts`, `src/App.tsx`, `src/components/SettingsDialog.tsx`, `src/index.css`: Wire setting state, Settings UI toggle + Quit button, `Ctrl+Q` shortcut, and `open-path` / `window-revealed` event listeners.

## Amendments
- Second-instance CLI path launches navigate the **current tab** (preserving Back history) rather than opening a new tab.
- Replaced `Ctrl+Q` and the Settings footer Quit button with a Windows system tray icon (`tray-icon` feature in Tauri v2): left-click opens/focuses WinFinder, right-click offers **Open WinFinder** and **Quit WinFinder**, and the tray icon automatically syncs with the blue/beige app icon setting and is created/removed dynamically when toggling **Keep in system tray**.
