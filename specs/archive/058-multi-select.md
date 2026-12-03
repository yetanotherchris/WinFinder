# 058 — Multi-Select Items (Cursor Marquee & Shift+Click)

- **Status:** Archived
- **Date:** 2026-12-03
- **Request:** "I want a new feature adding: multiple select of items using either the cursor or shift+click. The items highlighted then should have the same actions available as if selecting a single item. For the context menu, it might need to use a simplified context menu - whatever is the best behaviour you believe in this case (as folders and files may have been selected)"

## Summary
Add multi-item selection across Finder views using cursor rubber-band (marquee) dragging, Shift+Click range selection, and Ctrl/Cmd+A select-all. All applicable single-item actions (copy, delete to Trash, drag-and-drop move, drag folders to Favorites, copy paths, open, toolbar menus) operate on the full selection, and right-clicking a multi-selection opens a simplified Finder-styled context menu tailored to the selected items.

## Requirements
- [x] Track multi-selection (`selectedEntries` and `selectionAnchorPath`) per tab in `App.tsx`, preserving selection across silent directory refreshes where items still exist.
- [x] Support **Shift+Click** range selection from the anchor item to the clicked item in Icons, List (including expanded subfolders), Columns (within the active column), and Gallery views.
- [x] Support **cursor marquee (rubber-band) drag selection** on empty canvas areas in Icons, List, Columns, and Gallery strip views, with translucent macOS-blue selection rectangle and live item highlighting (holding Shift adds to existing selection).
- [x] Support **Ctrl/Cmd+A** to select all items in the current view and **Escape** to clear selection.
- [x] Update status bar to display `N of M items selected` when multiple items are selected.
- [x] Support **Copy (`Ctrl+C` / Toolbar / Context Menu)** for multiple files/folders via native Windows `CF_HDROP` multi-path clipboard (`copy_files_to_clipboard`), compatible with existing `paste_from_clipboard`.
- [x] Support **Delete (`Delete` / Context Menu)** for multiple files/folders via native Recycle Bin batch operation (`delete_items`).
- [x] Support **Drag-and-Drop Move** and **Drag Folders to Favorites** for multi-selected items (`move_items`), with a count badge on the drag ghost pill.
- [x] Support **Simplified Multi-Selection Context Menu** when right-clicking an item within a multi-selection: displays item count header, Open / Open Folders in New Tabs, Copy N Items, Copy Paths, and Move to Trash (without collapsing the selection); right-clicking an unselected item collapses to that item and shows the native OS context menu.
- [x] Update Toolbar Share and Actions menus to handle multi-selection cleanly (Copy N Items, Copy N Paths, Open Folders in New Tabs, disabling single-item-only actions like Rename and single-file OS Share).

## Edge Cases
- Clicking an already-selected item in a multi-selection does not collapse selection on `pointerdown` so dragging the multi-selection works; it collapses to that single item on `click` if no drag occurred.
- Marquee drag suppresses the trailing canvas `click` event so the new selection is not immediately cleared.
- Dragging a multi-selection containing folders into one of those folders or its descendants is blocked; dropping onto a valid folder moves all eligible items.
- In Trash or virtual views (`virtual://applications`, `virtual://computer`, etc.), destructive or filesystem-only actions (Copy, Delete, Move) are gracefully disabled or skipped for non-filesystem items.
- Inline rename (`F2` / Toolbar Rename) is only available when exactly one renamable item is selected.
- Switching tabs, navigating to another directory, or clearing search resets selection cleanly.

## Implementation Notes
- **`src-tauri/src/lib.rs`**: Added multi-path Windows shell helpers (`win_shell::copy_files_to_clipboard`, `win_shell::move_items_to_recycle_bin`) and Tauri commands (`copy_files_to_clipboard`, `delete_items`, `move_items`), keeping existing single-item commands delegating to them.
- **`src/App.tsx`**: Replaced per-tab `selectedEntry` with `selectedEntries: FileEntry[]` and `selectionAnchorPath: string | null`; upgraded drag-and-drop (including multi-folder Favorites drop and drag ghost count badge), Copy, Paste, Delete, Move, Open, Copy Paths, silent directory refresh preservation, and keyboard shortcuts (`Ctrl+C`, `Delete`, `F2`, `Escape`).
- **`src/components/MainView.tsx`**: Added Shift+Click range selection, pointer-based marquee rubber-band selection (`startMarqueeSelection`) with `data-selectable-path` intersection across Icons, List, Columns, and Gallery strip views, `Ctrl/Cmd+A` select-all, Gallery Shift+Arrow range extension, simplified multi-selection context menu (`multiMenu`), and updated status bar count.
- **`src/components/Toolbar.tsx`**: Updated Share and Actions menus for multi-item selection (`Copy N Items`, `Copy N Paths`, `Open N Folders in New Tabs`, single-item guards for Rename and Windows Share).
- **`src/index.css`**: Added styles for `.selection-marquee` (light/dark), `body.is-marquee-selecting`, `.bg-context-menu-header`, `.bg-context-menu-item.destructive`, and `.folder-drag-ghost-count`.

## Amendments
- Also added `Shift+ArrowLeft`/`Shift+ArrowRight` range extension in Gallery view.
- Flattened inner border-radius between consecutive selected rows in List and Columns views so multi-selected blocks render as a single continuous highlight without corner notches.
- Enabled cursor marquee selection directly inside `.list-body` in List view when dragging from empty row whitespace or metadata columns (Date Modified, Size, Kind, Path), while keeping item drag-and-drop active on the row icon and filename text.
