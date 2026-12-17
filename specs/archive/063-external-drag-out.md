# 063 — External Drag-and-Drop Out of WinFinder (Windows OLE)

- **Status:** Archived
- **Date:** 2026-12-17
- **Request:** "is it possible to add a feature to winfinder, where it can drag and drop items (for example files into a browser window so they upload) outside of the Windfinder window? ... OLE is better as this is windows only"

## Summary
Enable dragging single or multiple files and folders out of WinFinder into external Windows applications (such as web browsers for file uploads, Windows Explorer, Discord/Slack, VS Code, etc.) using native Windows OLE drag-and-drop (`SHDoDragDrop` + Shell `IDataObject`).

## Requirements
- [x] Add a `start_external_drag` Tauri command in Rust that initiates a native Windows OLE drag-and-drop session on the main STA UI thread using `SHCreateShellItemArrayFromIDLists`, `IShellItemArray::BindToHandler(BHID_DataObject)`, and `SHDoDragDrop`.
- [x] Support dragging single or multiple selected real filesystem items (files and folders), including items from different parent directories (e.g., Search results).
- [x] Allow `DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK` so browsers accept file uploads (`Copy`) and Windows Explorer supports native move/copy/shortcut semantics.
- [x] Return structured drag outcome (`effect`: `"copy" | "move" | "link" | "cancel" | "none"`) to the frontend.
- [x] Seamlessly hand off from WinFinder's existing pointer-event in-app drag to native Windows OLE drag when the user drags items across/outside the WinFinder window boundary while holding the primary mouse button.
- [x] Cleanly dismiss WinFinder's in-app drag ghost and listeners upon handoff so no duplicate drag visual or stale drag state remains.
- [x] Refresh the active directory (or search results) and invalidate relevant directory cache entries when the external drop reports a `"move"` effect.
- [x] Keep non-Windows builds compiling cleanly by gating the Win32 OLE implementation behind `#[cfg(target_os = "windows")]`.

## Edge Cases
- Virtual items (`virtual://`, `app://`, `trash://`) and non-existent paths are excluded; if no valid filesystem paths remain, external drag is not started.
- Dragging strictly inside the WinFinder window continues to use the existing in-app drag-and-drop (Favorites sidebar, folder targets, breadcrumbs, Miller columns).
- Pressing `Escape` or releasing the mouse button over a non-drop target cancels cleanly with `"none"` without altering files or leaving stuck UI state.
- Browser-only dev mode (`!isTauriRuntime()`) skips native OLE handoff gracefully.

## Implementation Notes
- Backend: `src-tauri/src/lib.rs` (`win_shell::start_ole_file_drag`, `#[tauri::command] start_external_drag`, `ExternalDragResult`).
- Frontend types: `src/types.ts` (`ExternalDragResult`, `ExternalDragEffect`).
- Frontend handoff: `src/App.tsx` (`handleStartItemDrag` viewport-exit / `pointerleave` handoff + `handleExternalDrag` refresh on `"move"`).

## Amendments
- In `windows` 0.62, `SHDoDragDrop` returns `windows::core::Result<DROPEFFECT>` directly (wrapping both `DRAGDROP_S_DROP` and `DRAGDROP_S_CANCEL` as `Ok(DROPEFFECT)`, where cancelled drags yield `DROPEFFECT_NONE` / `"none"`).
