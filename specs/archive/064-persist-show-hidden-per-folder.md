# 064 — Persist Show Hidden Files Per Folder

- **Status:** Archived
- **Date:** 2026-12-17
- **Request:** "can the show hidden files persist for each folder?"

## Summary
Persist the "Show Hidden Files" toggle independently for each folder path rather than as a single ephemeral global boolean, saving enabled folder paths in `~/.winfinder/config.json` so each folder remembers its own hidden-files visibility across navigation, tabs, and app restarts.

## Requirements
- [x] Add `showHiddenPaths: string[]` (`show_hidden_paths: Vec<String>`) to `PersistedAppState` in Rust and TypeScript, defaulting to an empty list for backwards compatibility with existing `config.json` files.
- [x] Sanitize `show_hidden_paths` in Rust (trim whitespace, exclude empty and `virtual://` paths, deduplicate case-insensitively on Windows via `normalize_path_key`, and cap to a reasonable max limit).
- [x] Expose a `save_show_hidden_paths` Tauri command backed by `AppStateStore::update_show_hidden_paths` that immediately persists changes to `~/.winfinder/config.json` (and fall back to `localStorage` in browser preview mode).
- [x] Derive the active `showHidden` state from the current folder's path in `src/App.tsx` so toggling "Show Hidden Files" only affects that folder (and any other open tab showing the same folder), while other folders keep their own setting (defaulting to `false`).
- [x] Use the per-folder `showHidden` setting consistently across directory fetching, startup/CLI initial load, panel switching cache lookup, search, `directory-changed` auto-refresh, and `window-revealed` refresh.
- [x] Disable the "Show Hidden Files" toolbar menu item when viewing virtual locations (`virtual://...`).
- [x] Add Rust unit tests covering `show_hidden_paths` sanitization, persistence round-trip, and backwards-compatible deserialization.

## Edge Cases
- **Virtual views** (`virtual://recents`, `virtual://applications`, `virtual://drives`, `virtual://network`, `virtual://trash`): `showHidden` is always `false`, virtual paths are ignored by persistence/sanitization, and the menu item is disabled.
- **Path normalization**: Trailing slashes and letter casing on Windows (e.g., `C:\Users\chris\` vs `c:\users\chris`) resolve to the same normalized key via `normalizePathKey` / `normalize_path_key`.
- **Multiple tabs**: Each tab reflects the `showHidden` state of its own current folder; toggling a folder in one tab immediately refreshes any other open tab viewing the same folder.
- **Fallback recovery**: When a saved path no longer exists and `fetchDirectory` falls back to a parent/root folder, the fallback folder uses its own `showHidden` state rather than inheriting the missing folder's setting.
- **Unbounded config growth**: Cap persisted `show_hidden_paths` to `500` entries (retaining the most recently enabled paths).

## Implementation Notes
- `src-tauri/src/lib.rs`: Add `MAX_SHOW_HIDDEN_PATHS`, `show_hidden_paths` on `PersistedAppState`, sanitization in `PersistedAppState::sanitize`, `AppStateStore::update_show_hidden_paths`, `save_show_hidden_paths` command, and unit tests.
- `src/types.ts`: Add optional `showHiddenPaths?: string[]` to `PersistedAppState`.
- `src/App.tsx`: Replace global `showHidden` boolean with per-folder `showHiddenPaths` state + normalized key set/ref, hydrate on startup, persist on toggle, and resolve `showHidden` by target folder path in all fetch/search/refresh paths.
- `src/components/Toolbar.tsx`: Disable "Show Hidden Files" when `!isRealDirectory`.

## Amendments
- None
