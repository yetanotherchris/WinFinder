# 062 — Fix Open Directory Delete Refresh & Multi-Item Delete

- **Status:** Archived
- **Date:** 2026-12-08
- **Request:** "there are two bugs in winfinder I need you to explore, spec, and address: 1. panel doesn't refresh correctly when you try to delete an open directory in list view (possibly other views) 2. delete multiple items doesn't work. This is using the DEL button but might also be the right click delete"

## Summary
Fixes two file-deletion bugs affecting both the `Delete` key and right-click context menu deletion: (1) ensures panels, expanded List View folders, Miller Columns sub-columns, and directory caches refresh reliably when deleting an open/expanded directory or its contents (including on partial/failed deletes and native right-click context menu actions), and (2) fixes multi-item deletion on Windows by pruning redundant ancestor/descendant selections, initializing STA COM, and using the modern `IFileOperation` Shell API for Recycle Bin batch deletions.

## Requirements
- [x] **Multi-item Recycle Bin deletion (`delete_items` / Windows `IFileOperation`):**
  - Initialize STA COM (`CoInitializeEx(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)`) on the blocking worker thread with proper cleanup.
  - Replace deprecated `SHFileOperationW` with Windows `IFileOperation` (`FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT`) queueing each item via `SHCreateItemFromParsingName` + `DeleteItem` and executing `PerformOperations`.
  - Deduplicate paths and prune redundant descendant paths when both a directory and any of its descendants are selected (e.g. expanded folder + children in List View via Shift+Click, marquee, or Ctrl+A).
  - Normalize Windows paths (strip `\\?\` prefix, convert `/` to `\`, trim trailing separators except drive roots) before passing to the Shell API.
- [x] **Open directory & panel refresh on delete (`Delete` key and right-click context menu):**
  - Add `invalidateCachedDirectoryTree(path)` in `src/utils/dirCache.ts` so deleting or moving a directory invalidates both the directory and all cached descendants.
  - In `handleDeleteEntries` (`src/App.tsx`), prune deleted directories (and descendants) from `expandedPaths` and `columnPaths` on success, and always invalidate affected caches, bump `refreshSeq`, and refresh the active listing/search view (including in the error path when a delete partially completes or fails on an in-use/locked folder).
  - In `handleContextMenu` (`src/App.tsx`), when a native OS context menu command is invoked, invalidate the target directory tree, parent directory, Trash cache, and current path, bump `refreshSeq`, and refresh the active listing or search results so expanded List View folders and Miller Columns sub-columns update accurately.
  - In `MainView.tsx`, distinguish in-place `refreshSeq` refreshes from navigation/tab/view-mode changes so in-place refreshes revalidate expanded List View folders and Miller Columns sub-columns without collapsing them to empty on frame 0, and always apply updated entries and prune deleted paths.
- [x] Add Rust unit tests covering path deduplication and ancestor/descendant pruning for multi-item delete.
- [x] Verify `npm run build`, `cargo check --manifest-path src-tauri/Cargo.toml`, and Rust unit tests pass.

## Edge Cases
- Selecting an expanded folder together with one or more of its inline children in List View (via Shift+Click, marquee drag, or Ctrl+A) and pressing `Delete` or using the multi-select context menu deletes the folder cleanly without failing on already-removed children.
- Attempting to delete a directory that is locked/open in another application (causing a partial or failed delete) still refreshes the panel and expanded subfolders so any already-removed items disappear and the error banner is shown.
- Deleting an expanded folder or a child inside an expanded folder via the single-item native Windows right-click context menu refreshes both the parent listing and the expanded folder/sub-column state.
- Deleting a nested open directory in Miller Columns closes the deleted column (and any deeper columns) while keeping valid parent columns intact.
- Non-Windows platforms (macOS/Linux) also benefit from path deduplication and ancestor/descendant pruning in `delete_items`.

## Implementation Notes
- **`src-tauri/src/lib.rs`**:
  - Added `prune_redundant_delete_paths` and called it in `delete_items` to deduplicate targets and drop descendants whose ancestor directory is already queued for deletion.
  - Added `win_shell::normalize_win_shell_path` and replaced `SHFileOperationW` in `win_shell::move_items_to_recycle_bin` with STA COM (`CoInitializeEx(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)`) + `IFileOperation` (`FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT`).
  - Added unit tests `prune_redundant_delete_paths_deduplicates_and_drops_descendants` and `normalize_win_shell_path_cleans_verbatim_and_slashes`.
- **`src/utils/dirCache.ts`**:
  - Added `invalidateCachedDirectoryTree(path)` to invalidate a directory and all cached descendants.
- **`src/App.tsx`**:
  - Updated `handleDeleteEntries` to invalidate directory trees, prune deleted directories from `expandedPaths` and `columnPaths` on success, and always bump `refreshSeq` and refresh the active listing/search even if `delete_items` returns an error after a partial delete.
  - Updated `handleContextMenu` to invalidate the target tree, parent directory, Trash cache, and current path, bump `refreshSeq`, and refresh search results or the current directory when a native context menu action is invoked.
  - Updated `handleMoveItems` to use `invalidateCachedDirectoryTree`.
- **`src/components/MainView.tsx`**:
  - Tracked previous `(tabId, currentPath, viewMode, showHidden)` in `lastRestoreContextRef` so in-place `refreshSeq` refreshes prune removed paths without collapsing intact expanded folders or Miller Columns sub-columns on frame 0, and always apply revalidated listings.

## Amendments
- None.
