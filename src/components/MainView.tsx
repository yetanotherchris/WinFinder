import React, { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ChevronRight,
  ChevronUp,
  ChevronDown,
  Home,
  Folder,
  Clock,
  LayoutGrid,
  HardDrive,
  Globe,
  Trash2,
  Lock,
  X,
  Search,
  AlertCircle,
  FolderPlus,
  FilePlus,
  FileText,
  ClipboardPaste,
  RefreshCw,
  Terminal,
  Copy,
  Scissors,
  FolderOpen,
  Link,
  ExternalLink,
} from "lucide-react";
import type {
  BitlockerNotice,
  BreadcrumbItem,
  DirectoryListing,
  FileEntry,
  SortConfig,
  SortField,
  ViewMode,
} from "../types";

const BITLOCKER_LOCKED_PREFIX = "BITLOCKER_LOCKED:";

function parseBitlockerLockedDrive(err: unknown): string | null {
  const raw = typeof err === "string" ? err : String(err);
  if (raw.startsWith(BITLOCKER_LOCKED_PREFIX)) {
    const root = raw.slice(BITLOCKER_LOCKED_PREFIX.length).trim();
    return root || null;
  }
  return null;
}
import {
  formatDateModified,
  formatFileSize,
  getKindLabel,
  getParentPath,
  measureTextPx,
  sortEntries,
} from "../utils/format";
import { FileIcon } from "./FileIcon";
import { FilePreview } from "./FilePreview";
import {
  entriesEqual,
  getCachedDirectory,
  invalidateCachedDirectory,
  setCachedDirectory,
} from "../utils/dirCache";
import { normalizePathKey } from "../utils/favorites";

interface RevealRequest {
  anchorRoot: string;
  path: string;
  seq: number;
}

interface MainViewProps {
  tabId?: string;
  currentPath: string;
  entries: FileEntry[];
  breadcrumbs: BreadcrumbItem[];
  homePath: string;
  selectedEntries: FileEntry[];
  selectionAnchorPath: string | null;
  viewMode: ViewMode;
  sortConfig: SortConfig;
  showHidden: boolean;
  expandedPaths: string[];
  columnPaths: string[];
  revealRequest?: RevealRequest | null;
  loading: boolean;
  loadingMessage?: string;
  error: string | null;
  emptyMessage: string | null;
  onSelect: (entry: FileEntry | null) => void;
  onSelectEntries: (entries: FileEntry[], anchorPath?: string | null) => void;
  onOpenFolder: (path: string) => void;
  onOpenFolderInNewTab?: (path: string) => void;
  onOpenFoldersInNewTabs?: (entries: FileEntry[]) => void;
  onOpenItem: (entry: FileEntry) => void;
  onOpenItems?: (entries: FileEntry[]) => void;
  onContextMenu: (entry: FileEntry) => void;
  onCopyFiles?: (entries: FileEntry[]) => void;
  onCutFiles?: (entries: FileEntry[]) => void;
  onCopyPaths?: (entries: FileEntry[]) => void;
  onDeleteEntries?: (entries: FileEntry[]) => void;
  cutPathKeys?: Set<string>;
  onChangeSort: (next: SortConfig) => void;
  onExpandedPathsChange: (paths: string[]) => void;
  onColumnPathsChange: (paths: string[]) => void;
  onStartItemDrag?: (entry: FileEntry, e: React.PointerEvent) => void;
  dropTargetFolderPath?: string | null;
  refreshSeq?: number;
  onNewFolderInDir?: (dirPath: string, startRename?: boolean) => void;
  onNewFileInDir?: (dirPath: string, baseName: string, extension: string | null) => void;
  onPasteInDir?: (dirPath: string) => void;
  onRefresh?: () => void;
  onOpenInTerminalDir?: (dirPath: string) => void;
  onCopyFolderPath?: (dirPath: string) => void;
  onRevealFolderInExplorer?: (dirPath: string) => void;
  renamingPath?: string | null;
  renameError?: string | null;
  onCommitRename?: (entry: FileEntry, newName: string) => Promise<string | null>;
  onCancelRename?: () => void;
  onDismissRenameError?: () => void;
  isTrashView?: boolean;
  emptyingTrash?: boolean;
  onEmptyTrash?: () => void;
  bitlockerNotice?: BitlockerNotice | null;
  onUnlockDrive?: (targetPath: string, driveRoot?: string) => Promise<boolean>;
  onDismissBitlockerNotice?: () => void;
  onRetryUnlockDrive?: () => void;
  searchQuery?: string | null;
  searchScopeName?: string | null;
  searchIncludeSubfolders?: boolean;
  onToggleSearchSubfolders?: () => void;
  onClearSearch?: () => void;
}

interface MillerColumn {
  path: string;
  entries: FileEntry[];
  selectedPath: string | null;
  loading: boolean;
  error: string | null;
}

interface ExpandedFolderState {
  path: string;
  entries: FileEntry[];
  loading: boolean;
  error: string | null;
}

type FlatListRow =
  | { kind: "entry"; entry: FileEntry; depth: number }
  | { kind: "status"; key: string; text: string; depth: number };

const isTauriRuntime = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

interface InlineRenameInputProps {
  entry: FileEntry;
  variant: "icon" | "list" | "column" | "gallery";
  onCommit: (newName: string) => void;
  onCancel: () => void;
}

const InlineRenameInput: React.FC<InlineRenameInputProps> = ({
  entry,
  variant,
  onCommit,
  onCancel,
}) => {
  const [value, setValue] = useState(entry.name);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const settledRef = useRef(false);

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.focus();
    if (entry.isDir) {
      el.select();
    } else {
      const lastDot = entry.name.lastIndexOf(".");
      if (lastDot > 0) {
        el.setSelectionRange(0, lastDot);
      } else {
        el.select();
      }
    }
  }, [entry.isDir, entry.name]);

  const finishCommit = () => {
    if (settledRef.current) return;
    settledRef.current = true;
    onCommit(value);
  };

  const finishCancel = () => {
    if (settledRef.current) return;
    settledRef.current = true;
    onCancel();
  };

  return (
    <input
      ref={inputRef}
      type="text"
      className={`rename-inline-input rename-input-${variant}`}
      value={value}
      aria-label={`Rename ${entry.name}`}
      onChange={(e) => setValue(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onMouseDown={(e) => e.stopPropagation()}
      onPointerDown={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          e.stopPropagation();
          finishCommit();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          finishCancel();
        }
      }}
      onBlur={() => {
        finishCommit();
      }}
    />
  );
};

function renderBreadcrumbIcon(crumb: BreadcrumbItem, index: number, homePath: string) {
  if (crumb.path === "virtual://recents") {
    return <Clock size={12} strokeWidth={2} className="pathbar-icon home-icon" />;
  }
  if (crumb.path === "virtual://applications") {
    return <LayoutGrid size={12} strokeWidth={2} className="pathbar-icon home-icon" />;
  }
  if (
    crumb.path === "virtual://computer" ||
    (index === 0 && (/^[A-Za-z]:\\?$/.test(crumb.path) || crumb.path === "/"))
  ) {
    return <HardDrive size={12} strokeWidth={2} className="pathbar-icon drive-icon" />;
  }
  if (crumb.path === "virtual://network" || (index === 0 && crumb.path.startsWith("\\\\"))) {
    return <Globe size={12} strokeWidth={2} className="pathbar-icon drive-icon" />;
  }
  if (crumb.path === "virtual://trash") {
    return <Trash2 size={12} strokeWidth={2} className="pathbar-icon drive-icon" />;
  }
  if (homePath && crumb.path.toLowerCase() === homePath.toLowerCase()) {
    return <Home size={12} strokeWidth={2} className="pathbar-icon home-icon" />;
  }
  return <Folder size={12} strokeWidth={2} className="pathbar-icon folder-icon" />;
}

export const MainView: React.FC<MainViewProps> = ({
  tabId = "default",
  currentPath,
  entries,
  breadcrumbs,
  homePath,
  selectedEntries,
  selectionAnchorPath,
  viewMode,
  sortConfig,
  showHidden,
  expandedPaths,
  columnPaths,
  revealRequest = null,
  loading,
  loadingMessage,
  error,
  emptyMessage,
  onSelect,
  onSelectEntries,
  onOpenFolder,
  onOpenFolderInNewTab,
  onOpenFoldersInNewTabs,
  onOpenItem,
  onOpenItems,
  onContextMenu,
  onCopyFiles,
  onCutFiles,
  onCopyPaths,
  onDeleteEntries,
  cutPathKeys,
  onChangeSort,
  onExpandedPathsChange,
  onColumnPathsChange,
  onStartItemDrag,
  dropTargetFolderPath = null,
  refreshSeq = 0,
  onNewFolderInDir,
  onNewFileInDir,
  onPasteInDir,
  onRefresh,
  onOpenInTerminalDir,
  onCopyFolderPath,
  onRevealFolderInExplorer,
  renamingPath = null,
  renameError = null,
  onCommitRename,
  onCancelRename,
  onDismissRenameError,
  isTrashView = false,
  emptyingTrash = false,
  onEmptyTrash,
  bitlockerNotice = null,
  onUnlockDrive,
  onDismissBitlockerNotice,
  onRetryUnlockDrive,
  searchQuery = null,
  searchScopeName = null,
  searchIncludeSubfolders = true,
  onToggleSearchSubfolders,
  onClearSearch,
}) => {
  const [confirmEmptyOpen, setConfirmEmptyOpen] = useState(false);
  const [bgMenu, setBgMenu] = useState<{ x: number; y: number; targetDir: string } | null>(null);
  const bgMenuRef = useRef<HTMLDivElement | null>(null);
  const [multiMenu, setMultiMenu] = useState<{ x: number; y: number } | null>(null);
  const multiMenuRef = useRef<HTMLDivElement | null>(null);
  const [marqueeRect, setMarqueeRect] = useState<{
    left: number;
    top: number;
    width: number;
    height: number;
  } | null>(null);
  const marqueeCleanupRef = useRef<(() => void) | null>(null);

  const selectedPathSet = useMemo(
    () => new Set(selectedEntries.map((e) => normalizePathKey(e.path))),
    [selectedEntries]
  );
  const selectedPath =
    selectedEntries.length > 0 ? selectedEntries[selectedEntries.length - 1].path : null;
  const isEntrySelected = (entry: FileEntry): boolean =>
    selectedPathSet.has(normalizePathKey(entry.path));

  useEffect(() => {
    if (!bgMenu) return;
    const onPointerDown = (e: MouseEvent) => {
      if (bgMenuRef.current && !bgMenuRef.current.contains(e.target as Node)) {
        setBgMenu(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setBgMenu(null);
      }
    };
    const onBlur = () => setBgMenu(null);
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
    };
  }, [bgMenu]);

  useEffect(() => {
    if (!multiMenu) return;
    const onPointerDown = (e: MouseEvent) => {
      if (multiMenuRef.current && !multiMenuRef.current.contains(e.target as Node)) {
        setMultiMenu(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setMultiMenu(null);
      }
    };
    const onBlur = () => setMultiMenu(null);
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
    };
  }, [multiMenu]);

  useEffect(() => {
    if (selectedEntries.length <= 1) {
      setMultiMenu(null);
    }
  }, [selectedEntries.length]);

  useEffect(() => {
    setBgMenu(null);
    setMultiMenu(null);
  }, [currentPath, viewMode, tabId]);

  useEffect(() => {
    return () => {
      marqueeCleanupRef.current?.();
    };
  }, []);

  useEffect(() => {
    if (!isTrashView) {
      setConfirmEmptyOpen(false);
    }
  }, [isTrashView]);

  useEffect(() => {
    if (!confirmEmptyOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setConfirmEmptyOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [confirmEmptyOpen]);

  const isDraggableEntry = (entry: FileEntry): boolean =>
    !isTrashView &&
    (entry.entryKind === "file" || entry.entryKind === "folder") &&
    !entry.path.startsWith("virtual://") &&
    !entry.path.startsWith("app://") &&
    !entry.path.startsWith("trash://");

  const isDroppableFolder = (entry: FileEntry): boolean =>
    !isTrashView &&
    entry.isDir &&
    !entry.isLocked &&
    !entry.path.startsWith("virtual://") &&
    !entry.path.startsWith("trash://");

  const isDropTarget = (folderPath: string): boolean =>
    dropTargetFolderPath !== null &&
    normalizePathKey(dropTargetFolderPath) === normalizePathKey(folderPath);

  const isCutEntry = (entryPath: string): boolean =>
    Boolean(cutPathKeys && cutPathKeys.size > 0 && cutPathKeys.has(normalizePathKey(entryPath)));

  const isRenamingEntry = (entry: FileEntry): boolean =>
    renamingPath !== null && normalizePathKey(renamingPath) === normalizePathKey(entry.path);

  const handleRenameCommit = async (entry: FileEntry, newName: string) => {
    const newPath = await onCommitRename?.(entry, newName);
    if (!newPath || !isTauriRuntime()) return;

    const parentPath = getParentPath(entry.path);
    const parentKey = parentPath ? normalizePathKey(parentPath) : null;
    const oldKey = normalizePathKey(entry.path);
    const newKey = normalizePathKey(newPath);

    // Refresh expanded List View subfolder if the renamed item lives inside one
    if (parentKey && expandedFolders[parentKey]) {
      try {
        const refreshed = await invoke<DirectoryListing>("list_directory", {
          path: expandedFolders[parentKey].path,
          showHidden,
        });
        setCachedDirectory(refreshed.currentPath, showHidden, refreshed);
        setExpandedFolders((prev) => {
          const next = { ...prev };
          if (next[parentKey]) {
            next[parentKey] = {
              path: refreshed.currentPath,
              entries: refreshed.entries,
              loading: false,
              error: null,
            };
          }
          if (entry.isDir && next[oldKey]) {
            const moved = next[oldKey];
            delete next[oldKey];
            next[newKey] = { ...moved, path: newPath };
          }
          return next;
        });
        const matched = refreshed.entries.find((e) => normalizePathKey(e.path) === newKey);
        if (matched) {
          onSelect(matched);
        }
      } catch {
        // Ignore if expanded folder is no longer accessible
      }
    }

    // Refresh Miller Columns sub-column if the renamed item lives inside one
    const subColIdx = parentKey
      ? subColumns.findIndex((c) => normalizePathKey(c.path) === parentKey)
      : -1;
    if (subColIdx !== -1) {
      const targetColPath = subColumns[subColIdx].path;
      try {
        const refreshed = await invoke<DirectoryListing>("list_directory", {
          path: targetColPath,
          showHidden,
        });
        setCachedDirectory(refreshed.currentPath, showHidden, refreshed);
        const matched = refreshed.entries.find((e) => normalizePathKey(e.path) === newKey);
        setSubColumns((prev) =>
          prev.map((col, idx) => {
            if (idx === subColIdx) {
              return {
                ...col,
                entries: refreshed.entries,
                selectedPath: matched ? matched.path : col.selectedPath,
                loading: false,
                error: null,
              };
            }
            if (entry.isDir && normalizePathKey(col.path) === oldKey) {
              return { ...col, path: newPath };
            }
            return col;
          })
        );
        if (matched) {
          onSelect(matched);
          if (columnPreview && normalizePathKey(columnPreview.path) === oldKey) {
            setColumnPreview(matched);
          }
        }
      } catch {
        // Ignore if sub-column is no longer accessible
      }
    } else if (entry.isDir) {
      // If a root-column folder that was open in subColumns[0] was renamed, update its column path
      setSubColumns((prev) =>
        prev.map((col) =>
          normalizePathKey(col.path) === oldKey ? { ...col, path: newPath } : col
        )
      );
    }
  };

  const getItemDragProps = (
    entry: FileEntry,
    isListRow = false
  ): React.HTMLAttributes<HTMLElement> => {
    const dropAttrs: Record<string, string> = isDroppableFolder(entry)
      ? {
          "data-drop-folder-path": entry.path,
          "data-drop-folder-name": entry.name,
        }
      : {};
    if (!isDraggableEntry(entry) || isRenamingEntry(entry)) {
      return dropAttrs as React.HTMLAttributes<HTMLElement>;
    }
    return {
      ...dropAttrs,
      onPointerDown: (e: React.PointerEvent) => {
        if (e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey) return;
        const target = e.target as HTMLElement | null;
        if (target?.closest(".list-disclosure-btn")) return;
        if (isListRow && !target?.closest(".list-icon-slot, .list-name-text")) {
          // In List view, dragging from empty row space or metadata columns starts marquee selection
          return;
        }
        onStartItemDrag?.(entry, e);
      },
    } as React.HTMLAttributes<HTMLElement>;
  };

  const openBackgroundContextMenu = (e: React.MouseEvent, targetDir: string) => {
    if (!targetDir || targetDir.startsWith("virtual://") || isTrashView || isSearchView) {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    setMultiMenu(null);
    const menuWidth = 220;
    const menuHeight = 290;
    const x = Math.min(e.clientX, Math.max(8, window.innerWidth - menuWidth - 8));
    const y = Math.min(e.clientY, Math.max(8, window.innerHeight - menuHeight - 8));
    setBgMenu({ x, y, targetDir });
  };

  const openMultiContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setBgMenu(null);
    const menuWidth = 220;
    const menuHeight = 220;
    const x = Math.min(e.clientX, Math.max(8, window.innerWidth - menuWidth - 8));
    const y = Math.min(e.clientY, Math.max(8, window.innerHeight - menuHeight - 8));
    setMultiMenu({ x, y });
  };

  const selectRangeInList = (
    orderedEntries: FileEntry[],
    clickedEntry: FileEntry
  ) => {
    const clickedKey = normalizePathKey(clickedEntry.path);
    const anchor =
      selectionAnchorPath ??
      (selectedEntries.length > 0 ? selectedEntries[0].path : null);
    if (!anchor) {
      onSelect(clickedEntry);
      return;
    }
    const anchorKey = normalizePathKey(anchor);
    const anchorIdx = orderedEntries.findIndex(
      (item) => normalizePathKey(item.path) === anchorKey
    );
    const clickedIdx = orderedEntries.findIndex(
      (item) => normalizePathKey(item.path) === clickedKey
    );
    if (anchorIdx === -1 || clickedIdx === -1) {
      onSelect(clickedEntry);
      return;
    }
    const start = Math.min(anchorIdx, clickedIdx);
    const end = Math.max(anchorIdx, clickedIdx);
    const range = orderedEntries.slice(start, end + 1);
    onSelectEntries(range, anchor);
  };

  const startMarqueeSelection = (
    downEvent: React.PointerEvent<HTMLElement>,
    scopeEl: HTMLElement,
    orderedEntries: FileEntry[],
    onBeforeSelect?: () => void,
    options?: { allowListRowWhitespace?: boolean }
  ) => {
    if (downEvent.button !== 0 || renamingPath || loading || orderedEntries.length === 0) {
      return;
    }
    const target = downEvent.target as HTMLElement | null;
    const blockedSelector = options?.allowListRowWhitespace
      ? ".list-icon-slot, .list-name-text, .list-disclosure-btn, .list-header, .col-resize-handle, .bg-context-menu, button, input, a"
      : ".icon-tile, .list-row, .miller-row, .gallery-thumb, .list-header, .col-resize-handle, .miller-resize-handle, .bg-context-menu, button, input, a";
    if (target?.closest(blockedSelector)) {
      return;
    }
    // Ignore clicks on scrollbars
    const scopeRectInit = scopeEl.getBoundingClientRect();
    if (
      downEvent.clientX > scopeRectInit.left + scopeEl.clientWidth ||
      downEvent.clientY > scopeRectInit.top + scopeEl.clientHeight
    ) {
      return;
    }

    marqueeCleanupRef.current?.();
    setBgMenu(null);
    setMultiMenu(null);

    const startX = downEvent.clientX;
    const startY = downEvent.clientY;
    const pointerId = downEvent.pointerId;
    const additive = downEvent.shiftKey;
    const initialSelected = additive ? [...selectedEntries] : [];
    const entryByKey = new Map<string, FileEntry>();
    for (const item of orderedEntries) {
      entryByKey.set(normalizePathKey(item.path), item);
    }

    let active = false;
    let lastSignature = "";

    const cleanup = () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("blur", onCancel);
      document.body.classList.remove("is-marquee-selecting");
      setMarqueeRect(null);
      marqueeCleanupRef.current = null;
    };

    const onPointerMove = (moveEvent: PointerEvent) => {
      if (moveEvent.pointerId !== pointerId) return;
      if (!active) {
        if (Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY) < 4) {
          return;
        }
        active = true;
        document.body.classList.add("is-marquee-selecting");
        onBeforeSelect?.();
      }

      const bounds = scopeEl.getBoundingClientRect();
      const clampedX = Math.max(bounds.left, Math.min(bounds.right, moveEvent.clientX));
      const clampedY = Math.max(bounds.top, Math.min(bounds.bottom, moveEvent.clientY));
      const clampedStartX = Math.max(bounds.left, Math.min(bounds.right, startX));
      const clampedStartY = Math.max(bounds.top, Math.min(bounds.bottom, startY));

      const left = Math.min(clampedStartX, clampedX);
      const top = Math.min(clampedStartY, clampedY);
      const right = Math.max(clampedStartX, clampedX);
      const bottom = Math.max(clampedStartY, clampedY);

      setMarqueeRect({
        left,
        top,
        width: right - left,
        height: bottom - top,
      });

      const hitEntries: FileEntry[] = [];
      const seenKeys = new Set<string>();
      if (additive) {
        for (const existing of initialSelected) {
          const key = normalizePathKey(existing.path);
          if (!seenKeys.has(key)) {
            seenKeys.add(key);
            hitEntries.push(existing);
          }
        }
      }

      const nodes = scopeEl.querySelectorAll<HTMLElement>("[data-selectable-path]");
      nodes.forEach((node) => {
        const elRect = node.getBoundingClientRect();
        if (
          elRect.width === 0 ||
          elRect.height === 0 ||
          elRect.right < left ||
          elRect.left > right ||
          elRect.bottom < top ||
          elRect.top > bottom
        ) {
          return;
        }
        const rawPath = node.getAttribute("data-selectable-path");
        if (!rawPath) return;
        const key = normalizePathKey(rawPath);
        if (seenKeys.has(key)) return;
        const matched = entryByKey.get(key);
        if (matched) {
          seenKeys.add(key);
          hitEntries.push(matched);
        }
      });

      const signature = hitEntries.map((e) => normalizePathKey(e.path)).join("\0");
      if (signature !== lastSignature) {
        lastSignature = signature;
        onSelectEntries(hitEntries, hitEntries[0]?.path ?? null);
      }
    };

    const onPointerUp = (upEvent: PointerEvent) => {
      if (upEvent.pointerId !== pointerId) return;
      const wasActive = active;
      cleanup();
      if (wasActive) {
        const suppressClick = (clickEvent: MouseEvent) => {
          clickEvent.preventDefault();
          clickEvent.stopPropagation();
        };
        window.addEventListener("click", suppressClick, { capture: true, once: true });
        window.setTimeout(() => {
          window.removeEventListener("click", suppressClick, true);
        }, 0);
      }
    };

    const onCancel = () => {
      cleanup();
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("blur", onCancel);
    marqueeCleanupRef.current = cleanup;
  };
  const sortedEntries = useMemo(
    () => sortEntries(entries, sortConfig),
    [entries, sortConfig]
  );

  // Miller Columns sub-columns state (columns beyond index 0)
  const [subColumns, setSubColumns] = useState<MillerColumn[]>([]);
  const [columnPreview, setColumnPreview] = useState<FileEntry | null>(null);
  const columnsScrollRef = useRef<HTMLDivElement | null>(null);
  const pathbarRef = useRef<HTMLDivElement | null>(null);
  const columnReqIdRef = useRef(0);

  // Keep the rightmost (current) breadcrumb visible when navigating into deep paths
  useEffect(() => {
    const el = pathbarRef.current;
    if (el) {
      el.scrollLeft = el.scrollWidth;
    }
  }, [breadcrumbs]);

  const isSearchView = Boolean(searchQuery && searchQuery.length > 0);

  // Resizable column widths (List View & Miller Columns)
  const [listColWidths, setListColWidths] = useState({
    name: 340,
    path: 260,
    date: 170,
    size: 92,
    kind: 160,
  });
  const [defaultMillerWidth, setDefaultMillerWidth] = useState<number>(230);
  const [millerWidths, setMillerWidths] = useState<Record<number, number>>({});

  // List View inline folder disclosure state & Miller Columns persistence refs
  const [expandedFolders, setExpandedFolders] = useState<Record<string, ExpandedFolderState>>({});
  const listRowElsRef = useRef<Map<string, HTMLDivElement>>(new Map());
  const lastHandledRevealSeqRef = useRef<number>(0);
  const onSelectRef = useRef(onSelect);
  onSelectRef.current = onSelect;
  const expandedPathsRef = useRef<string[]>(expandedPaths);
  expandedPathsRef.current = expandedPaths;
  const onExpandedPathsChangeRef = useRef(onExpandedPathsChange);
  onExpandedPathsChangeRef.current = onExpandedPathsChange;
  const columnPathsRef = useRef<string[]>(columnPaths);
  columnPathsRef.current = columnPaths;
  const onColumnPathsChangeRef = useRef(onColumnPathsChange);
  onColumnPathsChangeRef.current = onColumnPathsChange;
  const restoreSeqRef = useRef(0);
  const lastRestoreContextRef = useRef<{
    tabId: string;
    currentPath: string;
    viewMode: ViewMode;
    showHidden: boolean;
  } | null>(null);

  // Restore saved expanded folders (List View) or sub-columns (Miller Columns) when root location, view mode, hidden visibility, or refreshSeq changes
  useEffect(() => {
    setColumnPreview(null);
    const seq = ++restoreSeqRef.current;
    let cancelled = false;

    const prevCtx = lastRestoreContextRef.current;
    const isInPlaceRefresh =
      prevCtx !== null &&
      prevCtx.tabId === tabId &&
      prevCtx.currentPath === currentPath &&
      prevCtx.viewMode === viewMode &&
      prevCtx.showHidden === showHidden;
    lastRestoreContextRef.current = { tabId, currentPath, viewMode, showHidden };

    // 1. Miller Columns restoration
    if (viewMode === "columns" && currentPath && columnPathsRef.current.length > 0 && isTauriRuntime()) {
      const savedCols = columnPathsRef.current;
      setExpandedFolders({});

      let initialCols: MillerColumn[] | null = null;
      if (!isInPlaceRefresh) {
        // Synchronously hydrate any cached sub-columns on frame 0
        initialCols = [];
        for (let i = 0; i < savedCols.length; i++) {
          const colPath = savedCols[i];
          const cached = getCachedDirectory(colPath, showHidden);
          if (!cached) break;
          initialCols.push({
            path: cached.currentPath,
            entries: cached.entries,
            selectedPath: savedCols[i + 1] ?? null,
            loading: false,
            error: null,
          });
        }
        setSubColumns(initialCols);
        if (initialCols.length > 0) {
          requestAnimationFrame(() => {
            if (columnsScrollRef.current) {
              columnsScrollRef.current.scrollLeft = columnsScrollRef.current.scrollWidth;
            }
          });
        }
      } else {
        // In-place refresh: prune removed sub-columns without collapsing intact ones on frame 0
        const savedColKeys = new Set(savedCols.map((p) => normalizePathKey(p)));
        setSubColumns((prev) => {
          const kept = prev.filter((c) => savedColKeys.has(normalizePathKey(c.path)));
          return kept.length === prev.length ? prev : kept;
        });
      }

      // Silently revalidate all saved columns in parallel; truncate at first missing folder
      (async () => {
        const results = await Promise.all(
          savedCols.map(async (colPath) => {
            try {
              const listing = await invoke<DirectoryListing>("list_directory", {
                path: colPath,
                showHidden,
              });
              setCachedDirectory(colPath, showHidden, listing);
              return { path: listing.currentPath, entries: listing.entries, ok: true as const };
            } catch {
              invalidateCachedDirectory(colPath);
              return { path: colPath, entries: [] as FileEntry[], ok: false as const };
            }
          })
        );

        if (cancelled || seq !== restoreSeqRef.current) return;

        const validCols: MillerColumn[] = [];
        const validPaths: string[] = [];
        for (const r of results) {
          if (!r.ok) break;
          validPaths.push(r.path);
          validCols.push({
            path: r.path,
            entries: r.entries,
            selectedPath: null,
            loading: false,
            error: null,
          });
        }
        for (let i = 0; i < validCols.length - 1; i++) {
          validCols[i].selectedPath = validCols[i + 1].path;
        }

        if (isInPlaceRefresh) {
          setSubColumns(validCols);
        } else {
          const baseCols = initialCols ?? [];
          let changed = validCols.length !== baseCols.length;
          if (!changed) {
            for (let i = 0; i < validCols.length; i++) {
              if (
                validCols[i].path !== baseCols[i].path ||
                validCols[i].selectedPath !== baseCols[i].selectedPath ||
                !entriesEqual(validCols[i].entries, baseCols[i].entries)
              ) {
                changed = true;
                break;
              }
            }
          }

          if (changed) {
            setSubColumns(validCols);
            requestAnimationFrame(() => {
              if (columnsScrollRef.current) {
                columnsScrollRef.current.scrollLeft = columnsScrollRef.current.scrollWidth;
              }
            });
          }
        }
        if (validPaths.length !== savedCols.length) {
          onColumnPathsChangeRef.current(validPaths);
        }
      })();

      return () => {
        cancelled = true;
      };
    }

    setSubColumns([]);

    // 2. List View expanded folders restoration
    const savedPaths = expandedPathsRef.current;
    if (viewMode !== "list" || !currentPath || savedPaths.length === 0 || !isTauriRuntime()) {
      setExpandedFolders({});
      return;
    }

    let initialExpanded: Record<string, ExpandedFolderState> | null = null;
    if (!isInPlaceRefresh) {
      // Synchronously hydrate any cached expanded folders on frame 0
      initialExpanded = {};
      for (const folderPath of savedPaths) {
        const cached = getCachedDirectory(folderPath, showHidden);
        if (cached) {
          const key = normalizePathKey(folderPath);
          initialExpanded[key] = {
            path: cached.currentPath,
            entries: cached.entries,
            loading: false,
            error: null,
          };
        }
      }
      setExpandedFolders(initialExpanded);
    } else {
      // In-place refresh: immediately prune deleted folders while keeping intact expanded folders open
      const savedKeySet = new Set(savedPaths.map((p) => normalizePathKey(p)));
      setExpandedFolders((prev) => {
        const prevKeys = Object.keys(prev);
        if (prevKeys.every((k) => savedKeySet.has(k))) return prev;
        const next: Record<string, ExpandedFolderState> = {};
        for (const k of prevKeys) {
          if (savedKeySet.has(k)) {
            next[k] = prev[k];
          }
        }
        return next;
      });
    }

    // Silently revalidate all saved expanded folders in the background
    (async () => {
      const results = await Promise.all(
        savedPaths.map(async (folderPath) => {
          try {
            const listing = await invoke<DirectoryListing>("list_directory", {
              path: folderPath,
              showHidden,
            });
            setCachedDirectory(folderPath, showHidden, listing);
            return {
              folderPath: listing.currentPath,
              entries: listing.entries,
              ok: true as const,
            };
          } catch {
            invalidateCachedDirectory(folderPath);
            return { folderPath, entries: [] as FileEntry[], ok: false as const };
          }
        })
      );

      if (cancelled || seq !== restoreSeqRef.current) return;

      const restored: Record<string, ExpandedFolderState> = {};
      const validPaths: string[] = [];
      for (const r of results) {
        if (r.ok) {
          const key = normalizePathKey(r.folderPath);
          restored[key] = {
            path: r.folderPath,
            entries: r.entries,
            loading: false,
            error: null,
          };
          validPaths.push(r.folderPath);
        }
      }

      if (isInPlaceRefresh) {
        setExpandedFolders(restored);
      } else {
        const base = initialExpanded ?? {};
        let changed = Object.keys(base).length !== validPaths.length;
        if (!changed) {
          for (const key of Object.keys(restored)) {
            const prev = base[key];
            if (!prev || !entriesEqual(prev.entries, restored[key].entries)) {
              changed = true;
              break;
            }
          }
        }
        if (changed) {
          setExpandedFolders(restored);
        }
      }
      if (validPaths.length !== savedPaths.length) {
        onExpandedPathsChangeRef.current(validPaths);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [tabId, currentPath, viewMode, showHidden, refreshSeq]);

  const toggleExpandFolder = async (folderPath: string) => {
    const key = normalizePathKey(folderPath);
    if (expandedFolders[key]) {
      const nextMap = { ...expandedFolders };
      delete nextMap[key];
      setExpandedFolders(nextMap);
      onExpandedPathsChange(Object.values(nextMap).map((v) => v.path));
      return;
    }

    const existingPaths = Object.values(expandedFolders).map((v) => v.path);
    const nextPaths = existingPaths.some((p) => normalizePathKey(p) === key)
      ? existingPaths
      : [...existingPaths, folderPath];
    onExpandedPathsChange(nextPaths);

    if (!isTauriRuntime()) {
      setExpandedFolders((prev) => ({
        ...prev,
        [key]: { path: folderPath, entries: [], loading: false, error: null },
      }));
      return;
    }

    const cached = getCachedDirectory(folderPath, showHidden);
    if (cached) {
      // Instant expand from cache, then silently revalidate in background
      setExpandedFolders((prev) => ({
        ...prev,
        [key]: { path: cached.currentPath, entries: cached.entries, loading: false, error: null },
      }));
      try {
        const fresh = await invoke<DirectoryListing>("list_directory", {
          path: folderPath,
          showHidden,
        });
        setCachedDirectory(folderPath, showHidden, fresh);
        if (!entriesEqual(cached.entries, fresh.entries)) {
          setExpandedFolders((prev) => {
            if (!prev[key]) return prev;
            return {
              ...prev,
              [key]: {
                path: fresh.currentPath,
                entries: fresh.entries,
                loading: false,
                error: null,
              },
            };
          });
        }
      } catch {
        invalidateCachedDirectory(folderPath);
      }
      return;
    }

    // Cache miss: delay showing the "Loading…" row so fast local folders expand in a single clean paint
    let settled = false;
    const loadingTimer = window.setTimeout(() => {
      if (!settled) {
        setExpandedFolders((prev) => ({
          ...prev,
          [key]: { path: folderPath, entries: [], loading: true, error: null },
        }));
      }
    }, 120);

    try {
      const result = await invoke<DirectoryListing>("list_directory", {
        path: folderPath,
        showHidden,
      });
      settled = true;
      window.clearTimeout(loadingTimer);
      setCachedDirectory(folderPath, showHidden, result);
      setExpandedFolders((prev) => ({
        ...prev,
        [key]: { path: result.currentPath, entries: result.entries, loading: false, error: null },
      }));
    } catch (err) {
      settled = true;
      window.clearTimeout(loadingTimer);
      const lockedDriveRoot = parseBitlockerLockedDrive(err);
      if (lockedDriveRoot && onUnlockDrive) {
        const unlocked = await onUnlockDrive(folderPath, lockedDriveRoot);
        if (unlocked) {
          try {
            const retried = await invoke<DirectoryListing>("list_directory", {
              path: folderPath,
              showHidden,
            });
            setCachedDirectory(folderPath, showHidden, retried);
            setExpandedFolders((prev) => ({
              ...prev,
              [key]: { path: retried.currentPath, entries: retried.entries, loading: false, error: null },
            }));
            return;
          } catch (retryErr) {
            setExpandedFolders((prev) => ({
              ...prev,
              [key]: {
                path: folderPath,
                entries: [],
                loading: false,
                error: typeof retryErr === "string" ? retryErr : String(retryErr),
              },
            }));
            return;
          }
        }
        setExpandedFolders((prev) => ({
          ...prev,
          [key]: {
            path: folderPath,
            entries: [],
            loading: false,
            error: "Locked with BitLocker",
          },
        }));
        return;
      }
      setExpandedFolders((prev) => ({
        ...prev,
        [key]: {
          path: folderPath,
          entries: [],
          loading: false,
          error: typeof err === "string" ? err : String(err),
        },
      }));
    }
  };

  const flatListRows = useMemo<FlatListRow[]>(() => {
    if (viewMode !== "list") return [];
    const rows: FlatListRow[] = [];

    const walk = (items: FileEntry[], depth: number) => {
      const ordered = sortEntries(items, sortConfig);
      for (const entry of ordered) {
        rows.push({ kind: "entry", entry, depth });
        if (entry.isDir) {
          const exp = expandedFolders[normalizePathKey(entry.path)];
          if (exp) {
            if (exp.loading) {
              rows.push({
                kind: "status",
                key: `${entry.path}::__loading`,
                text: "Loading…",
                depth: depth + 1,
              });
            } else if (exp.error) {
              rows.push({
                kind: "status",
                key: `${entry.path}::__error`,
                text: exp.error,
                depth: depth + 1,
              });
            } else if (exp.entries.length > 0) {
              walk(exp.entries, depth + 1);
            }
          }
        }
      }
    };

    walk(entries, 0);
    return rows;
  }, [viewMode, entries, sortConfig, expandedFolders]);

  const flatListEntryItems = useMemo<FileEntry[]>(
    () =>
      flatListRows
        .filter((row): row is { kind: "entry"; entry: FileEntry; depth: number } => row.kind === "entry")
        .map((row) => row.entry),
    [flatListRows]
  );

  // Auto-select first item in Gallery view when entering or changing folder
  useEffect(() => {
    if (viewMode !== "gallery" || loading || sortedEntries.length === 0) return;
    if (!selectedPath || !sortedEntries.some((e) => e.path === selectedPath)) {
      onSelect(sortedEntries[0]);
    }
  }, [viewMode, loading, sortedEntries, selectedPath, onSelect]);

  // Left/Right arrow navigation in Gallery view (with Shift for range extension)
  useEffect(() => {
    if (viewMode !== "gallery" || sortedEntries.length === 0) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      const target = e.target as HTMLElement | null;
      if (
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target?.isContentEditable
      ) {
        return;
      }
      e.preventDefault();
      const idx = sortedEntries.findIndex((item) => item.path === selectedPath);
      const currentIdx = idx === -1 ? 0 : idx;
      const nextIdx =
        e.key === "ArrowRight"
          ? Math.min(sortedEntries.length - 1, currentIdx + 1)
          : Math.max(0, currentIdx - 1);
      if (e.shiftKey) {
        const anchor = selectionAnchorPath ?? sortedEntries[currentIdx]?.path ?? null;
        const anchorIdx = anchor
          ? sortedEntries.findIndex((item) => normalizePathKey(item.path) === normalizePathKey(anchor))
          : currentIdx;
        const safeAnchorIdx = anchorIdx === -1 ? currentIdx : anchorIdx;
        const start = Math.min(safeAnchorIdx, nextIdx);
        const end = Math.max(safeAnchorIdx, nextIdx);
        const range = sortedEntries.slice(start, end + 1);
        onSelectEntries(range, sortedEntries[safeAnchorIdx].path);
      } else {
        onSelect(sortedEntries[nextIdx]);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [viewMode, sortedEntries, selectedPath, selectionAnchorPath, onSelect, onSelectEntries]);

  const handleCanvasClick = (e: React.MouseEvent<HTMLElement>) => {
    if (e.target === e.currentTarget) {
      onSelect(null);
    }
  };

  const handleListHeaderClick = (field: SortField) => {
    if (sortConfig.field === field) {
      onChangeSort({
        ...sortConfig,
        direction: sortConfig.direction === "asc" ? "desc" : "asc",
      });
    } else {
      onChangeSort({
        ...sortConfig,
        field,
        direction: field === "dateModified" || field === "size" ? "desc" : "asc",
      });
    }
  };

  const startListColResize = (
    col: "name" | "path" | "date" | "size" | "kind",
    e: React.MouseEvent<HTMLDivElement>
  ) => {
    e.preventDefault();
    e.stopPropagation();
    const startX = e.clientX;
    const startWidth = listColWidths[col];
    const minWidths = { name: 140, path: 140, date: 110, size: 70, kind: 100 };
    document.body.classList.add("is-resizing-col");

    const onMouseMove = (moveEvent: MouseEvent) => {
      const next = Math.max(
        minWidths[col],
        Math.min(720, startWidth + (moveEvent.clientX - startX))
      );
      setListColWidths((prev) => ({ ...prev, [col]: next }));
    };

    const onMouseUp = () => {
      document.body.classList.remove("is-resizing-col");
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };

    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
  };

  const autoFitListCol = (col: "name" | "path" | "date" | "size" | "kind") => {
    let maxW = 0;
    for (const row of flatListRows) {
      if (row.kind !== "entry") continue;
      if (col === "name") {
        const w = 6 + row.depth * 18 + 16 + 5 + 18 + 5 + measureTextPx(row.entry.name) + 20;
        if (w > maxW) maxW = w;
      } else if (col === "path") {
        const w = measureTextPx(getParentPath(row.entry.path)) + 24;
        if (w > maxW) maxW = w;
      } else if (col === "date") {
        const w = measureTextPx(formatDateModified(row.entry.modifiedMs)) + 24;
        if (w > maxW) maxW = w;
      } else if (col === "size") {
        const w = measureTextPx(formatFileSize(row.entry)) + 24;
        if (w > maxW) maxW = w;
      } else {
        const w = measureTextPx(getKindLabel(row.entry)) + 24;
        if (w > maxW) maxW = w;
      }
    }
    const minWidths = { name: 160, path: 160, date: 120, size: 76, kind: 110 };
    const fitted = Math.max(minWidths[col], Math.min(640, maxW));
    setListColWidths((prev) => ({ ...prev, [col]: fitted }));
  };

  const startMillerColResize = (
    colIndex: number,
    e: React.MouseEvent<HTMLDivElement>
  ) => {
    e.preventDefault();
    e.stopPropagation();
    const startX = e.clientX;
    const resizeAll = e.altKey;
    const startWidth = millerWidths[colIndex] ?? defaultMillerWidth;
    document.body.classList.add("is-resizing-col");

    const onMouseMove = (moveEvent: MouseEvent) => {
      const next = Math.max(150, Math.min(540, startWidth + (moveEvent.clientX - startX)));
      if (resizeAll) {
        setDefaultMillerWidth(next);
        setMillerWidths({});
      } else {
        setMillerWidths((prev) => ({ ...prev, [colIndex]: next }));
      }
    };

    const onMouseUp = () => {
      document.body.classList.remove("is-resizing-col");
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };

    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
  };

  const autoFitMillerCol = (colIndex: number, fitAll: boolean) => {
    const computeFit = (col: MillerColumn) => {
      let maxW = 160;
      for (const entry of col.entries) {
        const w = 16 + 18 + 7 + measureTextPx(entry.name) + (entry.isDir ? 22 : 12) + 16;
        if (w > maxW) maxW = w;
      }
      return Math.max(160, Math.min(520, maxW));
    };

    if (fitAll) {
      const nextWidths: Record<number, number> = {};
      allMillerColumns.forEach((col, i) => {
        nextWidths[i] = computeFit(col);
      });
      setMillerWidths(nextWidths);
    } else if (allMillerColumns[colIndex]) {
      const fitted = computeFit(allMillerColumns[colIndex]);
      setMillerWidths((prev) => ({ ...prev, [colIndex]: fitted }));
    }
  };

  const handleColumnSelect = async (colIndex: number, entry: FileEntry) => {
    // Always update global selectedEntry so Toolbar Share works for any column
    onSelect(entry);
    if (colIndex > 0) {
      setSubColumns((prev) =>
        prev.map((col, i) =>
          i === colIndex - 1 ? { ...col, selectedPath: entry.path } : col
        )
      );
    }

    // Truncate any columns to the right of colIndex
    const baseSubCols = subColumns.slice(0, colIndex).map((col, idx) =>
      idx === colIndex - 1 ? { ...col, selectedPath: entry.path } : col
    );

    if (!entry.isDir) {
      setSubColumns(baseSubCols);
      onColumnPathsChange(baseSubCols.map((c) => c.path));
      setColumnPreview(entry);
      requestAnimationFrame(() => {
        if (columnsScrollRef.current) {
          columnsScrollRef.current.scrollLeft = columnsScrollRef.current.scrollWidth;
        }
      });
      return;
    }

    setColumnPreview(null);
    const reqId = ++columnReqIdRef.current;
    onColumnPathsChange([...baseSubCols.map((c) => c.path), entry.path]);

    if (!isTauriRuntime()) {
      setSubColumns([
        ...baseSubCols,
        {
          path: entry.path,
          entries: [],
          selectedPath: null,
          loading: false,
          error: null,
        },
      ]);
      return;
    }

    const scrollRight = () => {
      requestAnimationFrame(() => {
        if (columnsScrollRef.current) {
          columnsScrollRef.current.scrollLeft = columnsScrollRef.current.scrollWidth;
        }
      });
    };

    const cached = getCachedDirectory(entry.path, showHidden);
    if (cached) {
      setSubColumns([
        ...baseSubCols,
        {
          path: cached.currentPath,
          entries: cached.entries,
          selectedPath: null,
          loading: false,
          error: null,
        },
      ]);
      scrollRight();

      try {
        const fresh = await invoke<DirectoryListing>("list_directory", {
          path: entry.path,
          showHidden,
        });
        setCachedDirectory(entry.path, showHidden, fresh);
        if (reqId !== columnReqIdRef.current) return;
        if (!entriesEqual(cached.entries, fresh.entries)) {
          setSubColumns((prev) => {
            const next = prev.slice(0, colIndex);
            next.push({
              path: fresh.currentPath,
              entries: fresh.entries,
              selectedPath: null,
              loading: false,
              error: null,
            });
            return next;
          });
        }
      } catch {
        invalidateCachedDirectory(entry.path);
      }
      return;
    }

    let settled = false;
    const loadingTimer = window.setTimeout(() => {
      if (!settled && reqId === columnReqIdRef.current) {
        setSubColumns([
          ...baseSubCols,
          {
            path: entry.path,
            entries: [],
            selectedPath: null,
            loading: true,
            error: null,
          },
        ]);
        scrollRight();
      }
    }, 120);

    try {
      const result = await invoke<DirectoryListing>("list_directory", {
        path: entry.path,
        showHidden,
      });
      settled = true;
      window.clearTimeout(loadingTimer);
      setCachedDirectory(entry.path, showHidden, result);
      if (reqId !== columnReqIdRef.current) return;
      setSubColumns((prev) => {
        const next = prev.slice(0, colIndex);
        next.push({
          path: result.currentPath,
          entries: result.entries,
          selectedPath: null,
          loading: false,
          error: null,
        });
        return next;
      });
      scrollRight();
    } catch (err) {
      settled = true;
      window.clearTimeout(loadingTimer);
      if (reqId !== columnReqIdRef.current) return;
      const lockedDriveRoot = parseBitlockerLockedDrive(err);
      if (lockedDriveRoot && onUnlockDrive) {
        const unlocked = await onUnlockDrive(entry.path, lockedDriveRoot);
        if (reqId !== columnReqIdRef.current) return;
        if (unlocked) {
          try {
            const retried = await invoke<DirectoryListing>("list_directory", {
              path: entry.path,
              showHidden,
            });
            setCachedDirectory(entry.path, showHidden, retried);
            if (reqId !== columnReqIdRef.current) return;
            setSubColumns((prev) => {
              const next = prev.slice(0, colIndex);
              next.push({
                path: retried.currentPath,
                entries: retried.entries,
                selectedPath: null,
                loading: false,
                error: null,
              });
              return next;
            });
            scrollRight();
            return;
          } catch (retryErr) {
            if (reqId !== columnReqIdRef.current) return;
            setSubColumns((prev) => {
              const next = prev.slice(0, colIndex);
              next.push({
                path: entry.path,
                entries: [],
                selectedPath: null,
                loading: false,
                error: typeof retryErr === "string" ? retryErr : String(retryErr),
              });
              return next;
            });
            scrollRight();
            return;
          }
        }
        setSubColumns((prev) => {
          const next = prev.slice(0, colIndex);
          next.push({
            path: entry.path,
            entries: [],
            selectedPath: null,
            loading: false,
            error: "Locked with BitLocker",
          });
          return next;
        });
        scrollRight();
        return;
      }
      setSubColumns((prev) => {
        const next = prev.slice(0, colIndex);
        next.push({
          path: entry.path,
          entries: [],
          selectedPath: null,
          loading: false,
          error: typeof err === "string" ? err : String(err),
        });
        return next;
      });
      scrollRight();
    }
  };

  const renderSortArrow = (field: SortField) => {
    if (sortConfig.field !== field) return null;
    return sortConfig.direction === "asc" ? (
      <ChevronUp size={12} strokeWidth={2.2} className="list-sort-icon" />
    ) : (
      <ChevronDown size={12} strokeWidth={2.2} className="list-sort-icon" />
    );
  };

  const galleryActiveItem =
    sortedEntries.find((e) => e.path === selectedPath) ?? sortedEntries[0] ?? null;

  const allMillerColumns: MillerColumn[] = [
    {
      path: currentPath,
      entries: sortedEntries,
      selectedPath: subColumns[0]?.path ?? selectedPath,
      loading: false,
      error: null,
    },
    ...subColumns.map((col) => ({
      ...col,
      entries: sortEntries(col.entries, sortConfig),
    })),
  ];

  // Ctrl/Cmd+A selects all items in the active view (or active Miller column)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== "a") {
        return;
      }
      const target = e.target as HTMLElement | null;
      if (
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target?.isContentEditable ||
        renamingPath ||
        loading
      ) {
        return;
      }
      e.preventDefault();
      if (viewMode === "list") {
        if (flatListEntryItems.length > 0) {
          onSelectEntries(flatListEntryItems, flatListEntryItems[0].path);
        }
      } else if (viewMode === "columns") {
        let targetColIdx = allMillerColumns.length - 1;
        if (selectedPath) {
          const selKey = normalizePathKey(selectedPath);
          const foundIdx = allMillerColumns.findIndex((col) =>
            col.entries.some((item) => normalizePathKey(item.path) === selKey)
          );
          if (foundIdx !== -1) {
            targetColIdx = foundIdx;
          }
        }
        const targetCol = allMillerColumns[targetColIdx];
        if (targetCol && targetCol.entries.length > 0) {
          setColumnPreview(null);
          if (targetColIdx < allMillerColumns.length - 1) {
            const nextSubCols = subColumns.slice(0, targetColIdx);
            setSubColumns(nextSubCols);
            onColumnPathsChange(nextSubCols.map((c) => c.path));
          }
          onSelectEntries(targetCol.entries, targetCol.entries[0].path);
        }
      } else if (sortedEntries.length > 0) {
        onSelectEntries(sortedEntries, sortedEntries[0].path);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    allMillerColumns,
    flatListEntryItems,
    loading,
    onColumnPathsChange,
    onSelectEntries,
    renamingPath,
    selectedPath,
    sortedEntries,
    subColumns,
    viewMode,
  ]);

  // Reveal, highlight, and scroll the target directory into view when switching to List or Columns view
  useEffect(() => {
    if (!revealRequest || loading) return;
    if (revealRequest.seq === lastHandledRevealSeqRef.current) return;
    if (!currentPath || normalizePathKey(currentPath) !== normalizePathKey(revealRequest.anchorRoot)) {
      return;
    }

    const targetKey = normalizePathKey(revealRequest.path);

    if (viewMode === "list") {
      const matched = flatListRows.find(
        (row) => row.kind === "entry" && normalizePathKey(row.entry.path) === targetKey
      );
      if (!matched || matched.kind !== "entry") return;

      lastHandledRevealSeqRef.current = revealRequest.seq;
      onSelectRef.current(matched.entry);
      requestAnimationFrame(() => {
        const el = listRowElsRef.current.get(targetKey);
        el?.scrollIntoView({ block: "center", behavior: "auto" });
      });
      return;
    }

    if (viewMode === "columns") {
      const colIdx = subColumns.findIndex(
        (col) => !col.loading && normalizePathKey(col.path) === targetKey
      );
      if (colIdx === -1) return;

      lastHandledRevealSeqRef.current = revealRequest.seq;
      const parentEntries = colIdx === 0 ? sortedEntries : subColumns[colIdx - 1]?.entries ?? [];
      const targetEntry = parentEntries.find((e) => normalizePathKey(e.path) === targetKey);
      if (targetEntry) {
        onSelectRef.current(targetEntry);
      }

      requestAnimationFrame(() => {
        const container = columnsScrollRef.current;
        if (!container) return;
        const selectedRows = container.querySelectorAll<HTMLElement>(".miller-row.selected");
        selectedRows.forEach((rowEl) => {
          rowEl.scrollIntoView({ block: "center", inline: "nearest", behavior: "auto" });
        });
        container.scrollLeft = container.scrollWidth;
      });
    }
  }, [revealRequest, loading, currentPath, viewMode, flatListRows, subColumns, sortedEntries]);

  const renderBody = () => {
    if (error) {
      return (
        <div className="canvas-state error-state">
          <p className="state-title">Unable to open location</p>
          <p className="state-subtitle">{error}</p>
        </div>
      );
    }

    if (loading) {
      return (
        <div className="canvas-state">
          <div className="finder-spinner" aria-hidden="true" />
          <p className="state-subtitle">{loadingMessage || "Loading…"}</p>
        </div>
      );
    }

    if (sortedEntries.length === 0) {
      return (
        <div className="canvas-state">
          <p className="state-subtitle">{emptyMessage || "This folder is empty"}</p>
        </div>
      );
    }

    if (viewMode === "list") {
      const listGridStyle: React.CSSProperties = {
        gridTemplateColumns: isSearchView
          ? `${listColWidths.name}px ${listColWidths.path}px ${listColWidths.date}px ${listColWidths.size}px ${listColWidths.kind}px`
          : `${listColWidths.name}px ${listColWidths.date}px ${listColWidths.size}px ${listColWidths.kind}px`,
      };
      return (
        <div className="list-view" onClick={handleCanvasClick}>
          <div className="list-scroll-container">
            <div className="list-header" role="row" style={listGridStyle}>
              <div className="list-col-hdr-wrap">
                <button
                  type="button"
                  className={`list-col-hdr col-name ${sortConfig.field === "name" ? "active" : ""}`}
                  onClick={() => handleListHeaderClick("name")}
                >
                  <span>Name</span>
                  {renderSortArrow("name")}
                </button>
                <div
                  className="col-resize-handle"
                  onMouseDown={(e) => startListColResize("name", e)}
                  onDoubleClick={() => autoFitListCol("name")}
                  title="Drag to resize (double-click to auto-fit)"
                  aria-hidden="true"
                />
              </div>
              {isSearchView && (
                <div className="list-col-hdr-wrap">
                  <div className="list-col-hdr col-path col-static" role="columnheader">
                    <span>Path</span>
                  </div>
                  <div
                    className="col-resize-handle"
                    onMouseDown={(e) => startListColResize("path", e)}
                    onDoubleClick={() => autoFitListCol("path")}
                    title="Drag to resize (double-click to auto-fit)"
                    aria-hidden="true"
                  />
                </div>
              )}
              <div className="list-col-hdr-wrap">
                <button
                  type="button"
                  className={`list-col-hdr col-date ${sortConfig.field === "dateModified" ? "active" : ""}`}
                  onClick={() => handleListHeaderClick("dateModified")}
                >
                  <span>Date Modified</span>
                  {renderSortArrow("dateModified")}
                </button>
                <div
                  className="col-resize-handle"
                  onMouseDown={(e) => startListColResize("date", e)}
                  onDoubleClick={() => autoFitListCol("date")}
                  title="Drag to resize (double-click to auto-fit)"
                  aria-hidden="true"
                />
              </div>
              <div className="list-col-hdr-wrap">
                <button
                  type="button"
                  className={`list-col-hdr col-size ${sortConfig.field === "size" ? "active" : ""}`}
                  onClick={() => handleListHeaderClick("size")}
                >
                  <span>Size</span>
                  {renderSortArrow("size")}
                </button>
                <div
                  className="col-resize-handle"
                  onMouseDown={(e) => startListColResize("size", e)}
                  onDoubleClick={() => autoFitListCol("size")}
                  title="Drag to resize (double-click to auto-fit)"
                  aria-hidden="true"
                />
              </div>
              <div className="list-col-hdr-wrap">
                <button
                  type="button"
                  className={`list-col-hdr col-kind ${sortConfig.field === "kind" ? "active" : ""}`}
                  onClick={() => handleListHeaderClick("kind")}
                >
                  <span>Kind</span>
                  {renderSortArrow("kind")}
                </button>
                <div
                  className="col-resize-handle"
                  onMouseDown={(e) => startListColResize("kind", e)}
                  onDoubleClick={() => autoFitListCol("kind")}
                  title="Drag to resize (double-click to auto-fit)"
                  aria-hidden="true"
                />
              </div>
            </div>

            <div
              className={`list-body ${!isSearchView && !isTrashView && currentPath && !currentPath.startsWith("virtual://") && isDropTarget(currentPath) ? "is-drop-target" : ""}`}
              role="rowgroup"
              data-drop-folder-path={
                !isSearchView && !isTrashView && currentPath && !currentPath.startsWith("virtual://")
                  ? currentPath
                  : undefined
              }
              data-drop-folder-name={
                !isSearchView && !isTrashView && currentPath && !currentPath.startsWith("virtual://")
                  ? breadcrumbs[breadcrumbs.length - 1]?.name
                  : undefined
              }
              onClick={handleCanvasClick}
              onPointerDown={(e) =>
                startMarqueeSelection(e, e.currentTarget, flatListEntryItems, undefined, {
                  allowListRowWhitespace: true,
                })
              }
            >
              {flatListRows.map((row, idx) => {
                if (row.kind === "status") {
                  return (
                    <div
                      key={row.key}
                      role="row"
                      style={listGridStyle}
                      className={`list-row list-status-row ${idx % 2 === 1 ? "alt" : ""}`}
                    >
                      <span
                        className="list-cell col-name"
                        style={{ paddingLeft: `${8 + row.depth * 18 + 20}px` }}
                      >
                        <span className="list-status-text">{row.text}</span>
                      </span>
                      {isSearchView && <span className="list-cell col-path" />}
                      <span className="list-cell col-date" />
                      <span className="list-cell col-size" />
                      <span className="list-cell col-kind" />
                    </div>
                  );
                }

                const { entry, depth } = row;
                const entryKey = normalizePathKey(entry.path);
                const isSelected = isEntrySelected(entry);
                const isExpanded = Boolean(expandedFolders[entryKey]);
                const isRenaming = isRenamingEntry(entry);
                return (
                  <div
                    key={entry.path}
                    ref={(el) => {
                      if (el) {
                        listRowElsRef.current.set(entryKey, el);
                      } else {
                        listRowElsRef.current.delete(entryKey);
                      }
                    }}
                    role="row"
                    tabIndex={0}
                    style={listGridStyle}
                    data-selectable-path={entry.path}
                    className={`list-row ${idx % 2 === 1 ? "alt" : ""} ${isSelected ? "selected" : ""} ${isRenaming ? "is-renaming" : ""} ${isDropTarget(entry.path) ? "is-drop-target" : ""} ${isCutEntry(entry.path) ? "is-cut" : ""}`}
                    {...getItemDragProps(entry, true)}
                    onClick={(e) => {
                      e.stopPropagation();
                      if (isRenaming) return;
                      if (e.shiftKey) {
                        e.preventDefault();
                        selectRangeInList(flatListEntryItems, entry);
                        return;
                      }
                      if (entry.isDir && (e.ctrlKey || e.metaKey)) {
                        e.preventDefault();
                        onOpenFolderInNewTab?.(entry.path);
                        return;
                      }
                      onSelect(entry);
                    }}
                    onAuxClick={(e) => {
                      if (e.button === 1 && entry.isDir) {
                        e.preventDefault();
                        e.stopPropagation();
                        onOpenFolderInNewTab?.(entry.path);
                      }
                    }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      if (selectedEntries.length > 1 && isEntrySelected(entry)) {
                        openMultiContextMenu(e);
                        return;
                      }
                      setMultiMenu(null);
                      onSelect(entry);
                      onContextMenu(entry);
                    }}
                    onDoubleClick={(e) => {
                      e.stopPropagation();
                      if (isRenaming) return;
                      if (entry.isDir) {
                        onOpenFolder(entry.path);
                      } else {
                        onOpenItem(entry);
                      }
                    }}
                  >
                    <span
                      className="list-cell col-name"
                      style={{ paddingLeft: `${6 + depth * 18}px` }}
                    >
                      {entry.isDir ? (
                        <button
                          type="button"
                          className={`list-disclosure-btn ${isExpanded ? "expanded" : ""}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            void toggleExpandFolder(entry.path);
                          }}
                          onDoubleClick={(e) => e.stopPropagation()}
                          aria-label={isExpanded ? `Collapse ${entry.name}` : `Expand ${entry.name}`}
                          aria-expanded={isExpanded}
                        >
                          <ChevronRight size={13} strokeWidth={2.2} />
                        </button>
                      ) : (
                        <span className="list-disclosure-spacer" aria-hidden="true" />
                      )}
                      <span className="list-icon-slot">
                        <FileIcon
                          name={entry.name}
                          isDir={entry.isDir}
                          entryKind={entry.entryKind}
                          extension={entry.extension}
                          iconDataUrl={entry.iconDataUrl}
                          isLocked={entry.isLocked}
                          size={18}
                        />
                      </span>
                      {isRenaming ? (
                        <InlineRenameInput
                          entry={entry}
                          variant="list"
                          onCommit={(nextName) => void handleRenameCommit(entry, nextName)}
                          onCancel={() => onCancelRename?.()}
                        />
                      ) : (
                        <span className="list-name-text">{entry.name}</span>
                      )}
                    </span>
                    {isSearchView && (
                      <span className="list-cell col-path" title={entry.path}>
                        {getParentPath(entry.path)}
                      </span>
                    )}
                    <span className="list-cell col-date">
                      {formatDateModified(entry.modifiedMs)}
                    </span>
                    <span className="list-cell col-size">
                      {formatFileSize(entry)}
                    </span>
                    <span className="list-cell col-kind">
                      {getKindLabel(entry)}
                    </span>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      );
    }

    if (viewMode === "columns") {
      return (
        <div className="columns-view" ref={columnsScrollRef}>
          {allMillerColumns.map((col, colIdx) => {
            const colWidth = millerWidths[colIdx] ?? defaultMillerWidth;
            return (
              <div
                key={`${colIdx}-${col.path}`}
                className="miller-column"
                style={{ width: `${colWidth}px`, minWidth: `${colWidth}px` }}
              >
                <div
                  className={`miller-column-scroll ${col.path && !col.path.startsWith("virtual://") && isDropTarget(col.path) ? "is-drop-target" : ""}`}
                  onClick={(e) => {
                    const el = e.target as HTMLElement | null;
                    if (e.target === e.currentTarget || el?.classList.contains("miller-empty")) {
                      setColumnPreview(null);
                      if (colIdx < allMillerColumns.length - 1) {
                        const nextSubCols = subColumns.slice(0, colIdx);
                        setSubColumns(nextSubCols);
                        onColumnPathsChange(nextSubCols.map((c) => c.path));
                      }
                      onSelect(null);
                    }
                  }}
                  onPointerDown={(e) =>
                    startMarqueeSelection(e, e.currentTarget, col.entries, () => {
                      setColumnPreview(null);
                      if (colIdx < allMillerColumns.length - 1) {
                        const nextSubCols = subColumns.slice(0, colIdx);
                        setSubColumns(nextSubCols);
                        onColumnPathsChange(nextSubCols.map((c) => c.path));
                      }
                    })
                  }
                  onContextMenu={(e) => openBackgroundContextMenu(e, col.path)}
                  data-drop-folder-path={col.path && !col.path.startsWith("virtual://") ? col.path : undefined}
                >
                  {col.loading ? (
                    <div className="miller-empty">
                      <div className="finder-spinner" aria-hidden="true" />
                    </div>
                  ) : col.error ? (
                    <div className="miller-empty">{col.error}</div>
                  ) : col.entries.length === 0 ? (
                    <div className="miller-empty">Empty folder</div>
                  ) : (
                    col.entries.map((entry) => {
                      const entryKey = normalizePathKey(entry.path);
                      const isMultiSelected = selectedEntries.length > 1 && isEntrySelected(entry);
                      const isSelected =
                        isMultiSelected ||
                        (selectedEntries.length <= 1 &&
                          col.selectedPath !== null &&
                          normalizePathKey(col.selectedPath) === entryKey);
                      const isTrail =
                        colIdx < allMillerColumns.length - 1 &&
                        normalizePathKey(allMillerColumns[colIdx + 1].path) === entryKey;
                      const isRenaming = isRenamingEntry(entry);
                      if (isRenaming) {
                        return (
                          <div
                            key={entry.path}
                            className="miller-row selected is-renaming"
                            title={entry.isLocked ? `${entry.name} (BitLocker Locked)` : entry.name}
                          >
                            <span className="miller-icon-slot">
                              <FileIcon
                                name={entry.name}
                                isDir={entry.isDir}
                                entryKind={entry.entryKind}
                                extension={entry.extension}
                                iconDataUrl={entry.iconDataUrl}
                                isLocked={entry.isLocked}
                                size={18}
                              />
                            </span>
                            <InlineRenameInput
                              entry={entry}
                              variant="column"
                              onCommit={(nextName) => void handleRenameCommit(entry, nextName)}
                              onCancel={() => onCancelRename?.()}
                            />
                            {entry.isDir && (
                              <ChevronRight size={13} strokeWidth={2} className="miller-chevron" />
                            )}
                          </div>
                        );
                      }
                      return (
                        <button
                          key={entry.path}
                          type="button"
                          data-selectable-path={entry.path}
                          className={`miller-row ${isSelected ? "selected" : ""} ${isTrail && !isSelected ? "trail" : ""} ${isDropTarget(entry.path) ? "is-drop-target" : ""} ${isCutEntry(entry.path) ? "is-cut" : ""}`}
                          {...getItemDragProps(entry)}
                          onClick={(e) => {
                            if (e.shiftKey) {
                              e.preventDefault();
                              e.stopPropagation();
                              setColumnPreview(null);
                              if (colIdx < allMillerColumns.length - 1) {
                                const nextSubCols = subColumns.slice(0, colIdx);
                                setSubColumns(nextSubCols);
                                onColumnPathsChange(nextSubCols.map((c) => c.path));
                              }
                              selectRangeInList(col.entries, entry);
                              return;
                            }
                            if (entry.isDir && (e.ctrlKey || e.metaKey)) {
                              e.preventDefault();
                              e.stopPropagation();
                              onOpenFolderInNewTab?.(entry.path);
                              return;
                            }
                            void handleColumnSelect(colIdx, entry);
                          }}
                          onAuxClick={(e) => {
                            if (e.button === 1 && entry.isDir) {
                              e.preventDefault();
                              e.stopPropagation();
                              onOpenFolderInNewTab?.(entry.path);
                            }
                          }}
                          onContextMenu={(e) => {
                            e.preventDefault();
                            e.stopPropagation();
                            if (selectedEntries.length > 1 && isEntrySelected(entry)) {
                              openMultiContextMenu(e);
                              return;
                            }
                            setMultiMenu(null);
                            onSelect(entry);
                            if (colIdx > 0) {
                              setSubColumns((prev) =>
                                prev.map((c, i) =>
                                  i === colIdx - 1 ? { ...c, selectedPath: entry.path } : c
                                )
                              );
                            }
                            onContextMenu(entry);
                          }}
                          onDoubleClick={() => {
                            if (entry.isDir) {
                              onOpenFolder(entry.path);
                            } else {
                              onOpenItem(entry);
                            }
                          }}
                          title={entry.isLocked ? `${entry.name} (BitLocker Locked)` : entry.name}
                        >
                          <span className="miller-icon-slot">
                            <FileIcon
                              name={entry.name}
                              isDir={entry.isDir}
                              entryKind={entry.entryKind}
                              extension={entry.extension}
                              iconDataUrl={entry.iconDataUrl}
                              isLocked={entry.isLocked}
                              size={18}
                            />
                          </span>
                          <span className="miller-label">{entry.name}</span>
                          {entry.isDir && (
                            <ChevronRight size={13} strokeWidth={2} className="miller-chevron" />
                          )}
                        </button>
                      );
                    })
                  )}
                </div>
                <div
                  className="miller-resize-handle"
                  onMouseDown={(e) => startMillerColResize(colIdx, e)}
                  onDoubleClick={(e) => autoFitMillerCol(colIdx, e.altKey)}
                  title="Drag to resize (Alt-drag for all, double-click to auto-fit)"
                  aria-hidden="true"
                />
              </div>
            );
          })}

          {columnPreview && (
            <div className="miller-preview">
              <div className="preview-icon-wrap">
                <FileIcon
                  name={columnPreview.name}
                  isDir={columnPreview.isDir}
                  entryKind={columnPreview.entryKind}
                  extension={columnPreview.extension}
                  iconDataUrl={columnPreview.iconDataUrl}
                  size={104}
                />
              </div>
              <div className="preview-name">{columnPreview.name}</div>
              <div className="preview-kind">{getKindLabel(columnPreview)}</div>

              <div className="preview-meta">
                <div className="preview-meta-row">
                  <span className="meta-key">Kind</span>
                  <span className="meta-val">{getKindLabel(columnPreview)}</span>
                </div>
                <div className="preview-meta-row">
                  <span className="meta-key">Size</span>
                  <span className="meta-val">{formatFileSize(columnPreview)}</span>
                </div>
                <div className="preview-meta-row">
                  <span className="meta-key">Modified</span>
                  <span className="meta-val">{formatDateModified(columnPreview.modifiedMs)}</span>
                </div>
              </div>

              <button
                type="button"
                className="preview-open-btn"
                onClick={() => onOpenItem(columnPreview)}
              >
                Open
              </button>
            </div>
          )}
        </div>
      );
    }

    if (viewMode === "gallery") {
      return (
        <div className="gallery-view">
          <div className="gallery-stage">
            {galleryActiveItem && (
              <FilePreview
                entry={galleryActiveItem}
                isRenaming={isRenamingEntry(galleryActiveItem)}
                renameInput={
                  <InlineRenameInput
                    entry={galleryActiveItem}
                    variant="gallery"
                    onCommit={(nextName) => void handleRenameCommit(galleryActiveItem, nextName)}
                    onCancel={() => onCancelRename?.()}
                  />
                }
                dragProps={getItemDragProps(galleryActiveItem)}
                onClick={(e) => {
                  if (galleryActiveItem.isDir && (e.ctrlKey || e.metaKey)) {
                    e.preventDefault();
                    e.stopPropagation();
                    onOpenFolderInNewTab?.(galleryActiveItem.path);
                  }
                }}
                onAuxClick={(e) => {
                  if (e.button === 1 && galleryActiveItem.isDir) {
                    e.preventDefault();
                    e.stopPropagation();
                    onOpenFolderInNewTab?.(galleryActiveItem.path);
                  }
                }}
                onContextMenu={(e) => {
                  e.preventDefault();
                  e.stopPropagation();
                  onContextMenu(galleryActiveItem);
                }}
                onDoubleClick={() => {
                  if (galleryActiveItem.isDir) {
                    onOpenFolder(galleryActiveItem.path);
                  } else {
                    onOpenItem(galleryActiveItem);
                  }
                }}
                onOpenExternal={() => {
                  if (galleryActiveItem.isDir) {
                    onOpenFolder(galleryActiveItem.path);
                  } else {
                    onOpenItem(galleryActiveItem);
                  }
                }}
              />
            )}
          </div>

          <div
            className="gallery-strip"
            role="listbox"
            aria-label="Items strip"
            aria-multiselectable="true"
            onPointerDown={(e) => startMarqueeSelection(e, e.currentTarget, sortedEntries)}
          >
            {sortedEntries.map((entry) => {
              const isSelected =
                selectedEntries.length > 0
                  ? isEntrySelected(entry)
                  : galleryActiveItem?.path === entry.path;
              return (
                <button
                  key={entry.path}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  data-selectable-path={entry.path}
                  className={`gallery-thumb ${isSelected ? "selected" : ""} ${isDropTarget(entry.path) ? "is-drop-target" : ""} ${isCutEntry(entry.path) ? "is-cut" : ""}`}
                  {...getItemDragProps(entry)}
                  onClick={(e) => {
                    if (e.shiftKey) {
                      e.preventDefault();
                      e.stopPropagation();
                      selectRangeInList(sortedEntries, entry);
                      return;
                    }
                    if (entry.isDir && (e.ctrlKey || e.metaKey)) {
                      e.preventDefault();
                      e.stopPropagation();
                      onOpenFolderInNewTab?.(entry.path);
                      return;
                    }
                    onSelect(entry);
                  }}
                  onAuxClick={(e) => {
                    if (e.button === 1 && entry.isDir) {
                      e.preventDefault();
                      e.stopPropagation();
                      onOpenFolderInNewTab?.(entry.path);
                    }
                  }}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (selectedEntries.length > 1 && isEntrySelected(entry)) {
                      openMultiContextMenu(e);
                      return;
                    }
                    setMultiMenu(null);
                    onSelect(entry);
                    onContextMenu(entry);
                  }}
                  onDoubleClick={() => {
                    if (entry.isDir) {
                      onOpenFolder(entry.path);
                    } else {
                      onOpenItem(entry);
                    }
                  }}
                  title={entry.isLocked ? `${entry.name} (BitLocker Locked)` : entry.name}
                >
                  <div className="gallery-thumb-box">
                    <FileIcon
                      name={entry.name}
                      isDir={entry.isDir}
                      entryKind={entry.entryKind}
                      extension={entry.extension}
                      iconDataUrl={entry.iconDataUrl}
                      isLocked={entry.isLocked}
                      size={44}
                    />
                  </div>
                  <span className="gallery-thumb-label">{entry.name}</span>
                </button>
              );
            })}
          </div>
        </div>
      );
    }

    // Default: Icons View
    return (
      <div className="icon-grid" onClick={handleCanvasClick}>
        {sortedEntries.map((entry) => {
          const isSelected = isEntrySelected(entry);
          const isRenaming = isRenamingEntry(entry);
          if (isRenaming) {
            return (
              <div
                key={entry.path}
                className="icon-tile selected is-renaming"
                onClick={(e) => e.stopPropagation()}
                title={entry.isLocked ? `${entry.name} (BitLocker Locked)` : entry.name}
              >
                <div className="icon-thumb">
                  <FileIcon
                    name={entry.name}
                    isDir={entry.isDir}
                    entryKind={entry.entryKind}
                    extension={entry.extension}
                    iconDataUrl={entry.iconDataUrl}
                    isLocked={entry.isLocked}
                    size={62}
                  />
                </div>
                <InlineRenameInput
                  entry={entry}
                  variant="icon"
                  onCommit={(nextName) => void handleRenameCommit(entry, nextName)}
                  onCancel={() => onCancelRename?.()}
                />
              </div>
            );
          }
          return (
            <button
              key={entry.path}
              type="button"
              data-selectable-path={entry.path}
              className={`icon-tile ${isSelected ? "selected" : ""} ${isDropTarget(entry.path) ? "is-drop-target" : ""} ${isCutEntry(entry.path) ? "is-cut" : ""}`}
              {...getItemDragProps(entry)}
              onClick={(e) => {
                e.stopPropagation();
                if (e.shiftKey) {
                  e.preventDefault();
                  selectRangeInList(sortedEntries, entry);
                  return;
                }
                if (entry.isDir && (e.ctrlKey || e.metaKey)) {
                  e.preventDefault();
                  onOpenFolderInNewTab?.(entry.path);
                  return;
                }
                onSelect(entry);
              }}
              onAuxClick={(e) => {
                if (e.button === 1 && entry.isDir) {
                  e.preventDefault();
                  e.stopPropagation();
                  onOpenFolderInNewTab?.(entry.path);
                }
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                e.stopPropagation();
                if (selectedEntries.length > 1 && isEntrySelected(entry)) {
                  openMultiContextMenu(e);
                  return;
                }
                setMultiMenu(null);
                onSelect(entry);
                onContextMenu(entry);
              }}
              onDoubleClick={(e) => {
                e.stopPropagation();
                if (entry.isDir) {
                  onOpenFolder(entry.path);
                } else {
                  onOpenItem(entry);
                }
              }}
              title={entry.isLocked ? `${entry.name} (BitLocker Locked)` : entry.name}
            >
              <div className="icon-thumb">
                <FileIcon
                  name={entry.name}
                  isDir={entry.isDir}
                  entryKind={entry.entryKind}
                  extension={entry.extension}
                  iconDataUrl={entry.iconDataUrl}
                  isLocked={entry.isLocked}
                  size={62}
                />
              </div>
              <span className="icon-label">{entry.name}</span>
            </button>
          );
        })}
      </div>
    );
  };

  const canEmptyTrash = isTrashView && !loading && !emptyingTrash && sortedEntries.length > 0;

  return (
    <div className="finder-main-wrapper">
      {bitlockerNotice && (
        <div className="bitlocker-banner" role="status" aria-live="polite">
          <div className="bitlocker-banner-info">
            <Lock size={14} strokeWidth={2} className="bitlocker-banner-icon" aria-hidden="true" />
            <span className="bitlocker-banner-text">{bitlockerNotice.message}</span>
          </div>
          <div className="bitlocker-banner-actions">
            <button
              type="button"
              className="bitlocker-unlock-btn"
              onClick={() => onRetryUnlockDrive?.()}
            >
              Unlock…
            </button>
            <button
              type="button"
              className="bitlocker-dismiss-btn"
              onClick={() => onDismissBitlockerNotice?.()}
              aria-label="Dismiss BitLocker notice"
              title="Dismiss"
            >
              <X size={13} strokeWidth={2.2} />
            </button>
          </div>
        </div>
      )}

      {renameError && (
        <div className="rename-error-banner" role="alert">
          <div className="rename-error-info">
            <AlertCircle size={14} strokeWidth={2} className="rename-error-icon" aria-hidden="true" />
            <span className="rename-error-text">{renameError}</span>
          </div>
          <button
            type="button"
            className="rename-error-dismiss"
            onClick={() => onDismissRenameError?.()}
            aria-label="Dismiss rename error"
            title="Dismiss"
          >
            <X size={13} strokeWidth={2.2} />
          </button>
        </div>
      )}

      {isSearchView && (
        <div className="search-header-panel" role="region" aria-label="Search results">
          <div className="search-header-info">
            <Search size={14} strokeWidth={1.9} className="search-header-icon" aria-hidden="true" />
            <span className="search-header-query" title={`Search: "${searchQuery}"`}>
              Search: &ldquo;{searchQuery}&rdquo;
            </span>
            {searchScopeName && (
              <span className="search-header-scope">in {searchScopeName}</span>
            )}
            <span className="search-header-count">
              {loading
                ? "Searching…"
                : `${sortedEntries.length} ${sortedEntries.length === 1 ? "item" : "items"}`}
            </span>
          </div>
          <div className="search-header-actions">
            <label
              className="search-subfolders-toggle"
              title="Uncheck to search only the current folder and exclude subfolders"
            >
              <input
                type="checkbox"
                checked={searchIncludeSubfolders}
                onChange={() => onToggleSearchSubfolders?.()}
              />
              <span>Include subfolders</span>
            </label>
            <button
              type="button"
              className="trash-empty-btn"
              onClick={() => onClearSearch?.()}
              title="Clear search and return to folder"
            >
              Clear
            </button>
          </div>
        </div>
      )}

      {isTrashView && (
        <div className="trash-header-panel" role="region" aria-label="Trash actions">
          <div className="trash-header-info">
            <Trash2 size={14} strokeWidth={1.85} className="trash-header-icon" aria-hidden="true" />
            <span className="trash-header-text">
              {loading
                ? "Loading Trash…"
                : sortedEntries.length === 0
                  ? "Trash is empty"
                  : `${sortedEntries.length} ${sortedEntries.length === 1 ? "item" : "items"} in Trash`}
            </span>
          </div>
          <button
            type="button"
            className="trash-empty-btn"
            disabled={!canEmptyTrash}
            onClick={() => setConfirmEmptyOpen(true)}
            title={
              sortedEntries.length === 0
                ? "Trash is already empty"
                : "Permanently erase all items in the Trash"
            }
          >
            {emptyingTrash ? "Emptying…" : "Empty"}
          </button>
        </div>
      )}

      <main
        className={`finder-canvas view-${viewMode}`}
        onClick={handleCanvasClick}
        onPointerDown={(e) => {
          if (viewMode === "icons") {
            startMarqueeSelection(e, e.currentTarget, sortedEntries);
          }
        }}
        onContextMenu={(e) => openBackgroundContextMenu(e, currentPath)}
        aria-label="Folder contents"
      >
        {renderBody()}
      </main>

      {marqueeRect && (
        <div
          className="selection-marquee"
          style={{
            left: `${marqueeRect.left}px`,
            top: `${marqueeRect.top}px`,
            width: `${marqueeRect.width}px`,
            height: `${marqueeRect.height}px`,
          }}
          aria-hidden="true"
        />
      )}

      {multiMenu && selectedEntries.length > 1 && (() => {
        const count = selectedEntries.length;
        const folderItems = selectedEntries.filter((item) => item.isDir);
        const allFolders = folderItems.length === count;
        const copyableItems = selectedEntries.filter(
          (item) =>
            item.entryKind !== "app" &&
            item.entryKind !== "drive" &&
            !item.path.startsWith("virtual://") &&
            !item.path.startsWith("trash://")
        );
        const deletableItems = isTrashView
          ? []
          : selectedEntries.filter(
              (item) =>
                (item.entryKind === "file" || item.entryKind === "folder") &&
                !item.path.startsWith("virtual://") &&
                !item.path.startsWith("app://") &&
                !item.path.startsWith("trash://")
            );
        const realPathItems = selectedEntries.filter(
          (item) => !item.path.startsWith("virtual://") && !item.path.startsWith("trash://")
        );

        return (
          <div
            ref={multiMenuRef}
            className="bg-context-menu"
            role="menu"
            aria-label={`${count} items actions`}
            style={{ left: `${multiMenu.x}px`, top: `${multiMenu.y}px` }}
            onContextMenu={(e) => e.preventDefault()}
          >
            <div className="bg-context-menu-header">{count} items selected</div>

            {isTrashView ? (
              <button
                type="button"
                role="menuitem"
                className="bg-context-menu-item destructive"
                disabled={!canEmptyTrash}
                onClick={() => {
                  setMultiMenu(null);
                  setConfirmEmptyOpen(true);
                }}
              >
                <Trash2 size={14} strokeWidth={1.8} />
                <span>Empty Trash…</span>
              </button>
            ) : (
              <>
                {allFolders ? (
                  <button
                    type="button"
                    role="menuitem"
                    className="bg-context-menu-item"
                    onClick={() => {
                      const targets = [...folderItems];
                      setMultiMenu(null);
                      onOpenFoldersInNewTabs?.(targets);
                    }}
                  >
                    <FolderOpen size={14} strokeWidth={1.8} />
                    <span>Open in New Tabs</span>
                  </button>
                ) : (
                  <>
                    <button
                      type="button"
                      role="menuitem"
                      className="bg-context-menu-item"
                      onClick={() => {
                        const targets = [...selectedEntries];
                        setMultiMenu(null);
                        onOpenItems?.(targets);
                      }}
                    >
                      <ExternalLink size={14} strokeWidth={1.8} />
                      <span>Open</span>
                    </button>
                    {folderItems.length > 0 && (
                      <button
                        type="button"
                        role="menuitem"
                        className="bg-context-menu-item"
                        onClick={() => {
                          const targets = [...folderItems];
                          setMultiMenu(null);
                          onOpenFoldersInNewTabs?.(targets);
                        }}
                      >
                        <FolderOpen size={14} strokeWidth={1.8} />
                        <span>
                          Open {folderItems.length}{" "}
                          {folderItems.length === 1 ? "Folder" : "Folders"} in New{" "}
                          {folderItems.length === 1 ? "Tab" : "Tabs"}
                        </span>
                      </button>
                    )}
                  </>
                )}

                <div className="bg-context-menu-sep" />

                <button
                  type="button"
                  role="menuitem"
                  className="bg-context-menu-item"
                  disabled={copyableItems.length === 0}
                  onClick={() => {
                    const targets = [...copyableItems];
                    setMultiMenu(null);
                    onCopyFiles?.(targets);
                  }}
                >
                  <Copy size={14} strokeWidth={1.8} />
                  <span>Copy {count} Items</span>
                  <span className="bg-context-menu-shortcut">Ctrl+C</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  className="bg-context-menu-item"
                  disabled={deletableItems.length === 0}
                  onClick={() => {
                    const targets = [...deletableItems];
                    setMultiMenu(null);
                    onCutFiles?.(targets);
                  }}
                >
                  <Scissors size={14} strokeWidth={1.8} />
                  <span>Cut {count} Items</span>
                  <span className="bg-context-menu-shortcut">Ctrl+X</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  className="bg-context-menu-item"
                  disabled={realPathItems.length === 0}
                  onClick={() => {
                    const targets = [...realPathItems];
                    setMultiMenu(null);
                    onCopyPaths?.(targets);
                  }}
                >
                  <Link size={14} strokeWidth={1.8} />
                  <span>Copy Paths</span>
                </button>

                <div className="bg-context-menu-sep" />

                <button
                  type="button"
                  role="menuitem"
                  className="bg-context-menu-item destructive"
                  disabled={deletableItems.length === 0}
                  onClick={() => {
                    const targets = [...deletableItems];
                    setMultiMenu(null);
                    onDeleteEntries?.(targets);
                  }}
                >
                  <Trash2 size={14} strokeWidth={1.8} />
                  <span>Move to Trash</span>
                  <span className="bg-context-menu-shortcut">Del</span>
                </button>
              </>
            )}
          </div>
        );
      })()}

      {bgMenu && (
        <div
          ref={bgMenuRef}
          className="bg-context-menu"
          role="menu"
          aria-label="Folder actions"
          style={{ left: `${bgMenu.x}px`, top: `${bgMenu.y}px` }}
          onContextMenu={(e) => e.preventDefault()}
        >
          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              const targetDir = bgMenu.targetDir;
              setBgMenu(null);
              onNewFolderInDir?.(targetDir, true);
            }}
          >
            <FolderPlus size={14} strokeWidth={1.8} />
            <span>New Folder</span>
          </button>
          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              const targetDir = bgMenu.targetDir;
              setBgMenu(null);
              onNewFileInDir?.(targetDir, "New Text Document", "txt");
            }}
          >
            <FilePlus size={14} strokeWidth={1.8} />
            <span>New Text Document</span>
          </button>
          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              const targetDir = bgMenu.targetDir;
              setBgMenu(null);
              onNewFileInDir?.(targetDir, "New Document", "md");
            }}
          >
            <FileText size={14} strokeWidth={1.8} />
            <span>New Markdown File</span>
          </button>

          <div className="bg-context-menu-sep" />

          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              const targetDir = bgMenu.targetDir;
              setBgMenu(null);
              onPasteInDir?.(targetDir);
            }}
          >
            <ClipboardPaste size={14} strokeWidth={1.8} />
            <span>Paste</span>
            <span className="bg-context-menu-shortcut">Ctrl+V</span>
          </button>

          <div className="bg-context-menu-sep" />

          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              setBgMenu(null);
              onRefresh?.();
            }}
          >
            <RefreshCw size={14} strokeWidth={1.8} />
            <span>Refresh</span>
          </button>
          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              const targetDir = bgMenu.targetDir;
              setBgMenu(null);
              onOpenInTerminalDir?.(targetDir);
            }}
          >
            <Terminal size={14} strokeWidth={1.8} />
            <span>Open in Terminal</span>
          </button>
          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              const targetDir = bgMenu.targetDir;
              setBgMenu(null);
              onCopyFolderPath?.(targetDir);
            }}
          >
            <Copy size={14} strokeWidth={1.8} />
            <span>Copy Folder Path</span>
          </button>
          <button
            type="button"
            role="menuitem"
            className="bg-context-menu-item"
            onClick={() => {
              const targetDir = bgMenu.targetDir;
              setBgMenu(null);
              onRevealFolderInExplorer?.(targetDir);
            }}
          >
            <FolderOpen size={14} strokeWidth={1.8} />
            <span>Show in File Explorer</span>
          </button>
        </div>
      )}

      {confirmEmptyOpen && (
        <div
          className="finder-modal-backdrop"
          role="presentation"
          onClick={() => setConfirmEmptyOpen(false)}
        >
          <div
            className="finder-modal-dialog"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="empty-trash-title"
            aria-describedby="empty-trash-desc"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="finder-modal-icon">
              <Trash2 size={28} strokeWidth={1.6} />
            </div>
            <h2 id="empty-trash-title" className="finder-modal-title">
              Are you sure you want to permanently erase the items in the Trash?
            </h2>
            <p id="empty-trash-desc" className="finder-modal-desc">
              You can&apos;t undo this action.
            </p>
            <div className="finder-modal-actions">
              <button
                type="button"
                className="finder-modal-btn secondary"
                onClick={() => setConfirmEmptyOpen(false)}
              >
                Cancel
              </button>
              <button
                type="button"
                className="finder-modal-btn destructive"
                onClick={() => {
                  setConfirmEmptyOpen(false);
                  onEmptyTrash?.();
                }}
              >
                Empty Trash
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Bottom Path Bar */}
      <div
        ref={pathbarRef}
        className="finder-pathbar"
        aria-label="Path bar"
        onWheel={(e) => {
          const el = pathbarRef.current;
          if (!el || el.scrollWidth <= el.clientWidth) return;
          if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
            el.scrollLeft += e.deltaY;
          }
        }}
      >
        {breadcrumbs.map((crumb, index) => {
          const isLast = index === breadcrumbs.length - 1;
          return (
            <React.Fragment key={crumb.path}>
              {index > 0 && (
                <ChevronRight
                  size={12}
                  strokeWidth={2}
                  className="pathbar-sep"
                  aria-hidden="true"
                />
              )}
              <button
                type="button"
                className={`pathbar-crumb ${isLast ? "current" : ""} ${isDropTarget(crumb.path) ? "is-drop-target" : ""}`}
                data-drop-folder-path={!crumb.path.startsWith("virtual://") ? crumb.path : undefined}
                data-drop-folder-name={crumb.name}
                title={crumb.path}
                onClick={(e) => {
                  if (e.ctrlKey || e.metaKey) {
                    e.preventDefault();
                    onOpenFolderInNewTab?.(crumb.path);
                    return;
                  }
                  if (!isLast || isSearchView) onOpenFolder(crumb.path);
                }}
                onAuxClick={(e) => {
                  if (e.button === 1) {
                    e.preventDefault();
                    onOpenFolderInNewTab?.(crumb.path);
                  }
                }}
              >
                {renderBreadcrumbIcon(crumb, index, homePath)}
                <span>{crumb.name}</span>
              </button>
            </React.Fragment>
          );
        })}
      </div>

      {/* Bottom Status Bar */}
      <footer className="finder-statusbar">
        <span>
          {loading
            ? loadingMessage || "Loading…"
            : selectedEntries.length > 0
              ? `${selectedEntries.length} of ${sortedEntries.length} ${sortedEntries.length === 1 ? "item" : "items"} selected`
              : `${sortedEntries.length} ${sortedEntries.length === 1 ? "item" : "items"}`}
        </span>
      </footer>
    </div>
  );
};
