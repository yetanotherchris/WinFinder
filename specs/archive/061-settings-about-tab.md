# 061 — Settings About Tab

- **Status:** Archived
- **Date:** 2026-12-04
- **Request:** "a new feature request: the version number is displayed in the settings page. similar to the attached image: a new "about tab" with a link to the github page"

## Summary
Add an "About" tab to the Settings dialog that displays the current WinFinder application version number and a clickable link to the WinFinder GitHub repository (`https://github.com/yetanotherchris/WinFinder`).

## Requirements
- [x] Add an "About" tab button (`Info` icon + `About` label) to the Settings dialog tab bar alongside `General` and `Sidebar`.
- [x] Update the Settings dialog header title to show `"About"` when the About tab is active.
- [x] Display the current application version number (formatted as `vX.Y.Z`, e.g. `v1.4.0`) dynamically sourced from the Tauri app version (`@tauri-apps/api/app` `getVersion()`) with `package.json` version as immediate initial value / browser fallback.
- [x] Display a clickable GitHub link (`https://github.com/yetanotherchris/WinFinder`) that opens in the user's default system browser via a safe Rust Tauri command (`open_external_url`) in the desktop app, and via standard `<a target="_blank" rel="noopener noreferrer">` in browser dev mode.
- [x] Style the About tab cleanly to match WinFinder's macOS Finder design language in both Light and Dark themes.

## Edge Cases
- **Browser dev mode (non-Tauri runtime):** `getVersion()` is not invoked when `__TAURI_INTERNALS__` is absent; the fallback version from `package.json` is displayed and clicking the GitHub link opens normally in a new browser tab.
- **Tauri `getVersion()` failure:** Falls back gracefully to the `package.json` version without breaking the dialog.
- **External URL validation in Rust:** `open_external_url` validates that the URL uses `http://` or `https://` and contains no whitespace or control characters before launching the OS default browser.
- **Cross-platform URL opening:** Uses `explorer.exe` (with `CREATE_NO_WINDOW`) on Windows, `open` on macOS, and `xdg-open` on Linux.

## Implementation Notes
- `src-tauri/src/lib.rs`: Add `validate_external_url` helper, `open_external_url` Tauri command, register it in `tauri::generate_handler!`, and add unit tests.
- `src/components/SettingsDialog.tsx`: Extend `SettingsTab` with `"about"`, load app version via `@tauri-apps/api/app` `getVersion()` with `package.json` fallback, add the `About` tab button and `tabpanel` with version display and GitHub repository link.
- `src/index.css`: Add `.settings-about-*` styles using existing theme CSS variables.

## Amendments
- None
