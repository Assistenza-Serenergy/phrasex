import { invoke } from "@tauri-apps/api/core";

/** shared = part of a library someone shared with this user (read-only). */
export type Folder = { id: number; parentId: number | null; name: string; hotkey: string; color: string; shared: boolean };
export type Entry = {
  id: number;
  folderId: number | null;
  name: string;
  trigger: string;
  body: string;
  immediate: boolean;
  caseSensitive: boolean;
  enabled: boolean;
  hotkey: string;
  color: string; // "" default, "folder" = same as its folder, or "#rrggbb"
  uses: number;
  shared: boolean;
};
export type Library = { folders: Folder[]; entries: Entry[]; paused: boolean };
export type Lang = "it" | "en";
export type Settings = {
  lang: string;
  popupHotkey: string;
  autostart: boolean;
  runAsAdmin: boolean;
  excludedApps: string[];
  clipHistory: boolean;
  clipHotkey: string;
  shotAreaHotkey: string; // "" = off
  shotFullHotkey: string;
  splitHotkey: string;
  fixDoubleCaps: boolean;
  capitalizeSentences: boolean;
  popupSort: "uses" | "name" | "tree";
  shareWith: string[];
  theme: "system" | "light" | "dark";
};
export type SyncStatus = { configured: boolean; email: string; name: string; last: string; error: string; shareError: string };
export type Clip = { id: number; text: string; image: string }; // image = data: URL of a copied picture
/** An open window of another app. app = "" on Windows (the title says it); icon = data: URL, or "". */
export type OpenWindow = { app: string; title: string; icon: string };
export type TrashItem = { id: number; label: string; isFolder: boolean; deletedAt: string };
export type FormField = {
  label: string;
  kind: "text" | "multiline" | "date" | "check" | "choice";
  options: string[];
  checkText: string;
};

export const api = {
  library: () => invoke<Library>("library"),
  saveEntry: (entry: Entry) => invoke<number>("save_entry", { entry }),
  deleteEntry: (id: number) => invoke<void>("delete_entry", { id }),
  addFolder: (parentId: number | null, name: string) => invoke<number>("add_folder", { parentId, name }),
  renameFolder: (id: number, name: string) => invoke<void>("rename_folder", { id, name }),
  setFolderHotkey: (id: number, hotkey: string) => invoke<void>("set_folder_hotkey", { id, hotkey }),
  reorderEntries: (ids: number[]) => invoke<void>("reorder_entries", { ids }),
  sortFolder: (folderId: number | null) => invoke<void>("sort_folder", { folderId }),
  updateAvailable: () => invoke<string | null>("update_available"),
  updateCheck: () => invoke<string | null>("update_check"),
  updateInstall: () => invoke<void>("update_install"),
  permissionMissing: () => invoke<boolean>("permission_missing"),
  askPermission: () => invoke<void>("ask_permission"),
  setFolderColor: (id: number, color: string) => invoke<void>("set_folder_color", { id, color }),
  applyFolderColor: (id: number) => invoke<void>("apply_folder_color", { id }),
  pasteItems: (folders: number[], entries: number[], target: number | null) => invoke<{ phrases: number; folders: number }>("paste_items", { folders, entries, target }),
  moveFolder: (id: number, parentId: number | null) => invoke<void>("move_folder", { id, parentId }),
  deleteFolder: (id: number) => invoke<void>("delete_folder", { id }),
  setPaused: (paused: boolean) => invoke<void>("set_paused", { paused }),
  settings: () => invoke<Settings>("settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  runningApps: () => invoke<string[]>("running_apps"),
  popupInsert: (id: number) => invoke<void>("popup_insert", { id }),
  popupHide: () => invoke<void>("popup_hide"),
  formPending: () => invoke<FormField[] | null>("form_pending"),
  clips: () => invoke<Clip[]>("clips"),
  clipInsert: (id: number) => invoke<void>("clip_insert", { id }),
  clipDelete: (id: number) => invoke<void>("clip_delete", { id }),
  clipClear: () => invoke<void>("clip_clear"),
  clipToPhrase: (id: number) => invoke<number>("clip_to_phrase", { id }),
  exportData: (folderId: number | null = null) => invoke<string>("export_data", { folderId }),
  importData: (content: string, fileName: string) =>
    invoke<{ phrases: number; folders: number }>("import_data", { content, fileName }),
  trash: () => invoke<TrashItem[]>("trash"),
  trashRestore: (id: number) => invoke<{ phrases: number; folders: number }>("trash_restore", { id }),
  choicePick: (id: number | null) => invoke<void>("choice_pick", { id }),
  choiceReveal: (height: number) => invoke<void>("choice_reveal", { height }),
  splitReveal: (height: number) => invoke<void>("split_reveal", { height }),
  splitApply: (picks: number[], stacked: boolean) => invoke<number[]>("split_apply", { picks, stacked }),
  undo: () => invoke<boolean>("undo"),
  redo: () => invoke<boolean>("redo"),
  undoGroup: (on: boolean) => invoke<void>("undo_group", { on }),
  setNoExpand: (on: boolean) => invoke<void>("set_no_expand", { on }),
  setRecordingHotkey: (on: boolean) => invoke<void>("set_recording_hotkey", { on }),
  trashClear: () => invoke<void>("trash_clear"),
  trashDelete: (id: number) => invoke<void>("trash_delete", { id }),
  installAutocorrect: () => invoke<number>("install_autocorrect"),
  openBackups: () => invoke<void>("open_backups"),
  syncStatus: () => invoke<SyncStatus>("sync_status"),
  syncLogin: () => invoke<SyncStatus>("sync_login"),
  syncCancelLogin: () => invoke<void>("sync_cancel_login"),
  syncLogout: () => invoke<SyncStatus>("sync_logout"),
  syncNow: () => invoke<SyncStatus>("sync_now"),
  formSubmit: (answers: Record<string, string> | null) => invoke<void>("form_submit", { answers }),
};
