# 060 — Drop & Paste into Directory White Area

- **Status:** Archived
- **Date:** 2026-12-04
- **Request:** "there is a bug when moving, which may be a new spec - if you try to move a folder/item into the white area, it doesn't move it"

## Summary
Fixes drag-and-drop move and `Ctrl+V` paste into the empty white background area of List view (moving items out of expanded subfolders back to the current root folder) and Miller Columns view (clicking or dropping onto a column's empty white area).

## Requirements
- [x] Add `data-drop-folder-path`, `data-drop-folder-name`, and `.is-drop-target` highlighting to `.list-body` in List view so dragging a file or folder from an expanded subfolder into the white area moves it into the current directory (`currentPath`).
- [x] Add `.is-drop-target` highlighting to `.miller-column-scroll` in Columns view for clear visual feedback when dropping into a column's white area.
- [x] Handle simple clicks on a Miller Column's empty white area (`.miller-column-scroll` / `.miller-empty`) to clear selection and trim deeper sub-columns, and resolve `Ctrl+V` paste target to the active rightmost open column when no folder is highlighted in Columns view.
- [x] Verify `npm run build` passes cleanly.

## Edge Cases
- Dragging a root-level item over `.list-body`'s white area is ignored (no-op, no false highlight) because `evaluateDrop` requires at least one item to move out of its current parent.
- Dragging a child item over a specific folder row inside `.list-body` targets that folder row (checked first in `elementsFromPoint`), not `.list-body`.
- Virtual views (`virtual://`), Trash, and Search results do not advertise `.list-body` as a drop target.

## Implementation Notes
- **`src/components/MainView.tsx`**:
  - Added `data-drop-folder-path`, `data-drop-folder-name`, and `.is-drop-target` to `.list-body` for non-virtual, non-search, non-Trash listings.
  - Added `.is-drop-target` and empty-area `onClick` handler (clearing selection and trimming deeper sub-columns) to `.miller-column-scroll`.
- **`src/App.tsx`**:
  - Updated `Ctrl+V` target resolution so when `viewMode === "columns"` and no item is selected, pasting targets the rightmost open column (`columnPathsRef.current[columnPathsRef.current.length - 1]`).
- **`src/index.css`**:
  - Added light and dark `.is-drop-target` inset highlight styles for `.list-body` and `.miller-column-scroll`.

## Amendments
- None.
