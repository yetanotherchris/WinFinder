# 059 — Cut & Paste Move (`Ctrl+X` / `Ctrl+V`)

- **Status:** Archived
- **Date:** 2026-12-04
- **Request:** "can you add a new feature: ctrl+x to move items"

## Summary
Adds `Ctrl+X` (Cmd+X on macOS) cut-to-clipboard support for single and multi-selected files and folders, interoperating with Windows Explorer via `CF_HDROP` + `Preferred DropEffect` (`DROPEFFECT_MOVE`), paired with visual dimming of cut items and cache invalidation when pasted (`Ctrl+V`).

## Requirements
- [x] Add Rust clipboard cut support (`cut_files_to_clipboard` Tauri command) writing `CF_HDROP` and `Preferred DropEffect` (`DROPEFFECT_MOVE = 2`) on Windows (and `DROPEFFECT_COPY = 1` for copy), plus `is_cut` tracking in the non-Windows fallback clipboard.
- [x] Wire `Ctrl+X` (and `Cmd+X`) keyboard shortcut in `App.tsx` to cut eligible selected files/folders (single or multi-selection), ignoring editable inputs, drives, Trash, and virtual items.
- [x] Show a dimmed visual state (`.is-cut`) on cut items across Icons, List, Columns, and Gallery views; clear the cut state on paste, copy (`Ctrl+C`), or `Escape`.
- [x] Invalidate source parent directory caches when pasting cut items so navigating back or viewing other tabs reflects the moved items immediately.
- [x] Add a `Cut N Items` (`Ctrl+X`) action to the multi-selection context menu in `MainView.tsx`.
- [x] Verify `npm run build` and `cargo check --manifest-path src-tauri/Cargo.toml` pass cleanly.

## Edge Cases
- Cutting and pasting into the same parent directory is a safe no-op that clears the cut clipboard state without duplicating or deleting the item.
- Cutting a folder and pasting it into itself or a descendant is rejected by `move_fs_item_to_dir`.
- Cross-volume cut-and-paste falls back to recursive copy + source removal and clears the clipboard afterward.
- `Ctrl+X` is ignored when focus is inside text inputs (inline rename, search bar, Go to Path modal) or when only non-movable items (drives, apps, Trash, `virtual://`) are selected.
- Cutting in WinFinder and pasting in Windows Explorer (and vice versa) interoperates via standard `CF_HDROP` + `Preferred DropEffect`.

## Implementation Notes
- **`src-tauri/src/lib.rs`**:
  - Generalized `win_shell::copy_files_to_clipboard` into `win_shell::set_clipboard_files(paths, is_cut)` writing both `CF_HDROP` and `Preferred DropEffect` (`DROPEFFECT_MOVE = 2` for cut, `DROPEFFECT_COPY = 1` for copy), and added `win_shell::cut_files_to_clipboard`.
  - Updated non-Windows `FALLBACK_CLIPBOARD` to store `(Vec<String>, bool)` so cut/paste and post-move clipboard clearing also work cross-platform.
  - Added and registered the `cut_files_to_clipboard` Tauri command (rejecting virtual paths, Trash paths, and drive roots) and unit test `cut_files_to_clipboard_rejects_non_movable_paths`.
- **`src/App.tsx`**:
  - Added `cutPaths` / `cutPathKeys` state, `handleCutFiles`, `Ctrl+X` / `Cmd+X` keyboard shortcut, `Escape` cancellation of cut state, source parent directory cache invalidation on paste, and mock-mode cut/paste support.
- **`src/components/MainView.tsx`**:
  - Added `onCutFiles` and `cutPathKeys` props, `isCutEntry` helper, `.is-cut` class across Icons, List, Columns, and Gallery views, and a `Cut N Items` (`Ctrl+X`) item in the multi-selection context menu.
- **`src/index.css`**:
  - Added `.is-cut` dimmed opacity styling for `.icon-tile`, `.list-row`, `.miller-row`, and `.gallery-thumb`.

## Amendments
- Updated `Ctrl+V` paste target resolution so that when a single unlocked folder is highlighted (and is not itself the item on the clipboard), pasting targets that highlighted folder instead of the parent listing directory, and refreshes the active listing when cut items were moved out of it.
- Note: Running `cargo test` executes the unmanifested test binary which exits with `0xc0000139` (`STATUS_ENTRYPOINT_NOT_FOUND`) on Windows due to Tauri's `comctl32` v6 linkage; `cargo check` and `cargo test` compilation both succeeded cleanly with zero warnings/errors.
