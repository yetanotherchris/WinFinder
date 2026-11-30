# 057 — Launch in Background at Startup

- **Status:** Archived
- **Date:** 2026-11-30
- **Request:** "I want to add a setting and feature - launch on startup. The idea is it is doesn't launch the window, but alongside the setting to keep in the background, it launches winfinder at startup. So the option is only available if the keep in background option is checked. You should provide better wording in the settings dialogue to explain/justify this as only being available if you keep in the background. In other words, launch at startup is a bit of a useless feature without keep in the background, as it's intended to speed up the first time launch."

## Summary
Add a **Launch in background at startup** setting under Settings → General → Window, gated on **Keep in system tray**, that registers WinFinder to start silently (`--background`) at OS sign-in so the first launch opens immediately from the pre-warmed tray instance.

## Requirements
- [x] Add `launchOnStartup` boolean setting (default `false`) to `AppSettings` in Rust (`src-tauri/src/lib.rs`) and TypeScript (`src/types.ts`, `src/App.tsx`), persisted in `~/.winfinder/config.json`.
- [x] Enforce the dependency between `keepRunningInBackground` and `launchOnStartup`:
  - `launchOnStartup` can only be enabled when `keepRunningInBackground` is `true`.
  - Turning off `keepRunningInBackground` automatically disables `launchOnStartup` and removes the OS startup entry.
  - `PersistedAppState::sanitize()` coerces `launch_on_startup = false` if `keep_running_in_background` is `false`.
- [x] Support a `--background` CLI flag (`src-tauri/src/cli.rs` & `src-tauri/src/lib.rs`):
  - When launched with `--background` and `keep_running_in_background` is enabled (and no explicit CLI path is passed), keep the main window hidden on startup while still restoring window bounds, applying icon/AUMID, preloading the Applications cache, and showing the system tray icon.
  - Do not start an active directory watcher while the window is hidden (`watch_directory` skips watching when the main window is not visible); revealing the window re-attaches watching via `window-revealed`.
  - When a second instance is invoked with `--background` (and no CLI path), ignore it instead of revealing the existing window.
  - If launched with `--background` while `keep_running_in_background` is disabled, show the window normally so the process is never left hidden without a tray icon.
- [x] Register/unregister OS startup launch automatically when saving settings and synchronize on app startup:
  - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `WinFinder` = `"<exe>" --background` (preferring Scoop's `current` junction when installed via Scoop).
  - macOS: `~/Library/LaunchAgents/com.winfinder.app.plist`.
  - Linux: `~/.config/autostart/winfinder.desktop`.
- [x] Add the **Launch in background at startup** toggle row in `SettingsDialog.tsx` under **General → Window** directly below **Keep in system tray**, disabled when **Keep in system tray** is off, with clear explanatory copy justifying why it requires tray mode.

## Edge Cases
- **Disabling Keep in system tray while Launch at startup is on:** Automatically turns off `launchOnStartup` and removes the OS startup entry so WinFinder won't silently start at login without tray mode.
- **Scoop updates on Windows:** Resolving `...\scoop\apps\winfinder\<ver>\winfinder.exe` to `...\scoop\apps\winfinder\current\winfinder.exe` prevents the startup registry entry from breaking after `scoop update`.
- **Stale `--background` launch after config edit:** If `config.json` has `keepRunningInBackground: false`, starting with `--background` still shows the window and removes the stale startup registration.
- **CLI path passed alongside `--background`:** If an explicit path argument is provided, show the window and open that path.
- **Browser-only dev mode (`npm run dev`):** Setting persists in `localStorage` without invoking Tauri commands.

## Implementation Notes
- `src-tauri/Cargo.toml`: Added `Win32_System_Registry` to `windows` crate features.
- `src-tauri/src/cli.rs`: Added `BACKGROUND_FLAG` (`"--background"`) and `has_background_flag()`.
- `src-tauri/src/lib.rs`: Added `launch_on_startup` to `AppSettings`, dependency coercion in `sanitize()` / `update_settings()`, Scoop-aware `resolve_startup_exe_path_from()`, cross-platform `sync_launch_on_startup()` (Windows `HKCU\...\Run`, macOS LaunchAgent plist, Linux XDG autostart), hidden startup handling in `run()` / single-instance callback, and visibility check in `watch_directory()`.
- `src/types.ts`, `src/App.tsx`, `src/components/SettingsDialog.tsx`, `src/index.css`: Added `launchOnStartup` state, auto-reset when disabling tray mode, indented dependent toggle row with disabled hint copy.

## Amendments
- None.
