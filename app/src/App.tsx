import { useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type Dispatch, type DragEvent, type HTMLAttributes, type MouseEvent, type RefObject, type SetStateAction } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type Entry, type Folder, type Library, type Settings, type SyncStatus, type TrashItem } from "./api";
import { errText, resolveLang, translator, type Key, type T, isMac, local } from "./i18n";
import { HotkeyInput, hotkeyText, undoKey } from "./HotkeyInput";
import { exportLibrary, importPicked, IMPORT_ACCEPT, SettingsView } from "./Settings";
import logo from "../src-tauri/icons/icon.png";
import { applyTheme } from "./theme";
import { AccountIcon, ExportIcon, FolderFill, FolderIcon, GearIcon, ImportIcon, PhraseFill, PhraseIcon, TrashIcon } from "./icons";

type Sel = { kind: "folder" | "entry"; id: number } | null;
type Item = NonNullable<Sel>;
type Band = { x0: number; y0: number; x1: number; y1: number };
const keyOf = (i: Item) => (i.kind === "folder" ? "f" : "e") + i.id;
type Tree = { folders: Map<number | null, Folder[]>; entries: Map<number | null, Entry[]> };
type FolderOption = { id: number; label: string };
type TrashSel = number | "all" | null; // a trashed item, the trash node itself, or nothing
type Menu = { x: number; y: number; target: Sel; trash?: TrashSel; move?: boolean }; // move = folder list for "Sposta in"
type MenuItem = [label: string, run: () => unknown, danger?: boolean] | null;
/** Props spread on a tree row: drag source, drop target, context menu. */
type RowAttrs = (item: Sel, dropFolder?: number | null) => HTMLAttributes<HTMLDivElement>;
const DRAG_TYPE = "application/x-phrasex";
/** Folder colours ("" = default yellow); mid tones that read on both themes. */
const PALETTE = ["#d64545", "#e8833a", "#3fa45b", "#2f7de1", "#8a5cd6", "#d14f9b", "#8a8a8a", "#ffffff"];
/** A stored colour if it is a real "#rrggbb" (synced or shared data could carry anything), else "". */
const hex = (c: string) => (/^#[0-9a-f]{6}$/i.test(c) ? c : "");
const tint = (color: string) => (hex(color) ? ({ "--folder": hex(color) } as CSSProperties) : undefined);

/** Swatches (special ones first: [value, css colour, label]), the palette, then any colour via the Windows dialog. */
function ColorPicker({ value, special, onChange, t }: { value: string; special: [string, string, string][]; onChange: (c: string) => void; t: T }) {
  const custom = ![...special.map((s) => s[0]), ...PALETTE].includes(value);
  const swatch = (c: string, bg: string, label: string) => (
    <button key={c || "default"} type="button" role="radio" aria-checked={value === c} aria-label={label} title={label}
      className={value === c ? "swatch on" : "swatch"} style={{ background: bg }} onClick={() => onChange(c)} />
  );
  return (
    <div className="swatches" role="radiogroup">
      {special.map(([c, bg, label]) => swatch(c, bg, label))}
      {PALETTE.map((c) => swatch(c, c, c))}
      <label className={custom ? "swatch custom on" : "swatch custom"} title={t("folderColorCustom")} style={custom && hex(value) ? { background: value } : undefined}>
        <input type="color" aria-label={t("folderColorCustom")} value={hex(value) || "#e0a526"} onChange={(e) => onChange(e.target.value)} />
      </label>
    </div>
  );
}

/** Same edits? Usage count and the shared flag are not edits (expanding a phrase must not make it "changed"). */
const sameEdit = (a: Entry, b: Entry) => JSON.stringify({ ...a, uses: 0, shared: false }) === JSON.stringify({ ...b, uses: 0, shared: false });

function push<K, V>(map: Map<K, V[]>, key: K, value: V) {
  const list = map.get(key);
  if (list) list.push(value);
  else map.set(key, [value]);
}

export default function App() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const lang = resolveLang(settings?.lang ?? "");
  const t = useMemo(() => translator(lang), [lang]);
  const [view, setView] = useState<"library" | "settings">("library");
  const [lib, setLib] = useState<Library | null>(null);
  const [sel, setSel] = useState<Sel>(null);
  const [draft, setDraft] = useState<Entry | null>(null);
  // What the editors started from (or last saved): "changed" means changed here, not by a sync from another PC.
  const [base, setBase] = useState<Entry | null>(null);
  const [folderBase, setFolderBase] = useState({ name: "", hotkey: "" });
  const [folderName, setFolderName] = useState("");
  const [folderHotkey, setFolderHotkey] = useState("");
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [collapsed, setCollapsed] = useState<Set<number>>(() => new Set());
  const [msg, setMsg] = useState<{ text: string; error: boolean; title?: string; undo?: number[] } | null>(null); // undo = trash ids to restore
  const nameRef = useRef<HTMLInputElement>(null);
  // Selects the name once the new item is on the page: any earlier, and its value arrives after and drops the selection.
  const [naming, setNaming] = useState(0);
  useLayoutEffect(() => void (naming && nameRef.current?.select()), [naming]);
  const fileRef = useRef<HTMLInputElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [accountMenu, setAccountMenu] = useState<{ x: number; y: number } | null>(null); // click on the name: settings / sign out
  const dragged = useRef<Item[] | null>(null); // dataTransfer can't be read during dragover
  const [multi, setMulti] = useState<Item[]>([]); // group selection (box or Ctrl+click), shown over the editor
  const [band, setBand] = useState<Band | null>(null); // selection box being drawn, in tree content coordinates
  const [moveTarget, setMoveTarget] = useState("");
  const multiKeys = useMemo(() => new Set(multi.map(keyOf)), [multi]);
  const isSel = (kind: Item["kind"], id: number) =>
    multi.length ? multiKeys.has(kind[0] + id) : sel?.kind === kind && sel.id === id;
  const [dropKey, setDropKey] = useState<string | null>(null); // "f<id>" or "root"
  const [trash, setTrash] = useState<TrashItem[]>([]);
  const [trashSel, setTrashSel] = useState<TrashSel>(null);
  const [trashOpen, setTrashOpen] = useState(true);
  const [trashMulti, setTrashMulti] = useState<number[]>([]); // group selection inside the trash
  const loadTrash = () => api.trash().then(setTrash).catch(() => {});
  // Google account in the toolbar (like the sync section in Settings)
  const [sync, setSync] = useState<SyncStatus | null>(null);
  const [loggingIn, setLoggingIn] = useState(false);
  useEffect(() => {
    void api.syncStatus().then(setSync).catch(() => {});
    const un = listen<SyncStatus>("sync-status", (ev) => setSync(ev.payload));
    return () => void un.then((f) => f());
  }, []);
  useEffect(() => {
    if (!msg) return;
    const id = setTimeout(() => setMsg(null), msg.error || msg.undo?.length || msg.title ? 8000 : 3000); // the message disappears by itself
    return () => clearTimeout(id);
  }, [msg]);
  useEffect(() => void loadTrash(), []);
  useEffect(() => applyTheme(settings?.theme), [settings?.theme]);
  // a newer version on GitHub: one click installs it
  const [update, setUpdate] = useState<string | null>(null);
  const [updating, setUpdating] = useState(false);
  useEffect(() => {
    void api.updateAvailable().then(setUpdate).catch(() => {});
    const un = listen<string | null>("update-available", (ev) => setUpdate(ev.payload));
    return () => void un.then((f) => f());
  }, []);

  // The text field written in last. Its own Ctrl+Z comes first (a piece of text at a time), until something else changes.
  const typedIn = useRef<EventTarget | null>(null);
  const typed = useRef(0);
  useEffect(() => {
    const onInput = (e: Event) => {
      typed.current++;
      typedIn.current = (e.target as Element).matches("textarea, input:not([type=checkbox])") ? e.target : null;
    };
    const onFocus = (e: FocusEvent) => {
      if (e.target !== typedIn.current) typedIn.current = null;
    };
    document.addEventListener("input", onInput, true);
    document.addEventListener("focusin", onFocus);
    return () => {
      document.removeEventListener("input", onInput, true);
      document.removeEventListener("focusin", onFocus);
    };
  }, []);

  async function refresh(autosaved = false) {
    if (!autosaved) typedIn.current = null;
    const l = await api.library();
    setLib(l);
    return l;
  }

  // macOS lets Phrase X type in the other apps only after the user allows it: checked until then, and on coming back here
  const [noPermission, setNoPermission] = useState(false);
  useEffect(() => {
    if (!isMac) return;
    const check = () => void api.permissionMissing().then(setNoPermission).catch(() => {});
    check();
    window.addEventListener("focus", check);
    const timer = noPermission ? setInterval(check, 1000) : undefined;
    return () => {
      window.removeEventListener("focus", check);
      clearInterval(timer);
    };
  }, [noPermission]);

  useEffect(() => {
    // Phrases expand in this window too, except in fields marked data-noexpand (abbreviation, shortcut, search).
    const onFocus = (e: FocusEvent) => void api.setNoExpand(!!(e.target as Element | null)?.closest?.("[data-noexpand]")).catch(() => {});
    document.addEventListener("focusin", onFocus);
    return () => document.removeEventListener("focusin", onFocus);
  }, []);

  useEffect(() => {
    Promise.all([api.library(), api.settings()])
      .then(([l, s]) => {
        setLib(l);
        setSettings(s);
        // First run: store the system language so the tray menu matches.
        if (!s.lang) void api.saveSettings({ ...s, lang: resolveLang("") }).catch(() => {});
      })
      .catch((e) => setMsg({ text: String(e), error: true }));
    const unPaused = listen<boolean>("paused", (ev) => setLib((l) => l && { ...l, paused: ev.payload }));
    const unSettings = listen("open-settings", () => setView("settings"));
    // The Mac's Edit menu. The keys come here first, as everywhere.
    const unTravel = listen<"undo" | "redo">("travel", (ev) => void undoOrRedo(ev.payload, document.activeElement));
    // Cloud sync brought changes from another PC.
    const unSynced = listen("library-changed", () => {
      void api.library().then((l) => onSynced.current(l)).catch(() => {});
      void api.settings().then(setSettings).catch(() => {}); // settings travel with the library
    });
    // A clipboard item turned into a phrase from the popup: show it in the editor.
    const unEntry = listen<number>("open-entry", async (ev) => {
      const l = await api.library();
      setLib(l);
      setView("library");
      applySelection({ kind: "entry", id: ev.payload }, l);
    });
    return () => {
      void unPaused.then((f) => f());
      void unSettings.then((f) => f());
      void unTravel.then((f) => f());
      void unSynced.then((f) => f());
      void unEntry.then((f) => f());
    };
  }, []);

  const tree = useMemo<Tree>(() => {
    const folders = new Map<number | null, Folder[]>();
    const entries = new Map<number | null, Entry[]>();
    for (const f of lib?.folders ?? []) push(folders, f.parentId, f);
    for (const e of lib?.entries ?? []) push(entries, e.folderId, e);
    return { folders, entries };
  }, [lib]);

  const folderOptions = useMemo(() => {
    const out: FolderOption[] = [];
    const walk = (parent: number | null, depth: number) => {
      for (const f of tree.folders.get(parent) ?? []) {
        out.push({ id: f.id, label: "   ".repeat(depth) + f.name });
        walk(f.id, depth + 1);
      }
    };
    walk(null, 0);
    return out;
  }, [tree]);

  const results = useMemo(() => {
    const q = deferredQuery.trim().toLowerCase();
    if (!q) return null;
    const has = (s: string) => s.toLowerCase().includes(q);
    // a matching folder is shown with its content; phrases inside it are not listed twice
    const matched = (lib?.folders ?? []).filter((f) => has(f.name));
    const folders = matched.filter((f) => !matched.some((o) => o.id !== f.id && isInside(f.parentId, o.id)));
    const entries = (lib?.entries ?? []).filter(
      (e) => !folders.some((f) => isInside(e.folderId, f.id)) && [e.name, e.trigger, e.body, e.hotkey].some(has),
    );
    return { folders, entries };
  }, [lib, deferredQuery]);

  const selectedEntry = sel?.kind === "entry" ? lib?.entries.find((e) => e.id === sel.id) : undefined;
  const selectedFolder = sel?.kind === "folder" ? lib?.folders.find((f) => f.id === sel.id) : undefined;
  const dirty = !!draft && !!base && !sameEdit(draft, base);
  const folderRenamed = !!selectedFolder && folderName.trim() !== "" && folderName !== folderBase.name;
  const folderDirty = folderRenamed || (!!selectedFolder && folderHotkey !== folderBase.hotkey);
  // libraries shared with this user are read-only: nothing new goes inside them
  const sharedFolders = useMemo(() => new Set((lib?.folders ?? []).filter((f) => f.shared).map((f) => f.id)), [lib]);
  const isShared = (i: Item) => (i.kind === "folder" ? sharedFolders.has(i.id) : !!lib?.entries.find((e) => e.id === i.id)?.shared);
  const readOnly = !!(selectedEntry?.shared || selectedFolder?.shared);
  const selectedParent = sel?.kind === "folder" ? sel.id : (selectedEntry?.folderId ?? null);
  const targetFolderId = selectedParent !== null && sharedFolders.has(selectedParent) ? null : selectedParent;

  function applySelection(next: Sel, l: Library | null) {
    setSel(next);
    const e = next?.kind === "entry" ? l?.entries.find((x) => x.id === next.id) : undefined;
    const f = next?.kind === "folder" ? l?.folders.find((x) => x.id === next.id) : undefined;
    setDraft(e ? { ...e } : null);
    setBase(e ?? null);
    setFolderName(f?.name ?? "");
    setFolderHotkey(f?.hotkey ?? "");
    setFolderBase({ name: f?.name ?? "", hotkey: f?.hotkey ?? "" });
  }

  // A sync brought changes: an editor with nothing unsaved shows them; unsaved edits stay and win.
  const onSynced = useRef((_: Library) => {});
  onSynced.current = (l) => {
    setLib(l);
    if (!dirty && !folderDirty) applySelection(sel, l);
  };

  function fail(e: unknown): false {
    setMsg({ text: errText(t, e), error: true });
    return false;
  }

  /** Saves pending edits. Returns the up-to-date library, or false if saving failed. */
  async function saveCurrent(): Promise<Library | null | false> {
    let l = lib;
    try {
      if (dirty && draft) {
        try {
          await api.saveEntry(draft);
        } catch (e) {
          if (!String(e).startsWith("hotkey_unavailable")) throw e;
          if (draft.hotkey !== selectedEntry?.hotkey) fail(e); // saved, only the shortcut is taken
        }
        setBase(draft); // the draft itself stays as typed: autosave must not touch what is being written
        l = await refresh(true);
      }
      if (folderDirty && selectedFolder) {
        if (folderRenamed) await api.renameFolder(selectedFolder.id, folderName);
        let warning: unknown = null;
        if (folderHotkey !== folderBase.hotkey) {
          try {
            await api.setFolderHotkey(selectedFolder.id, folderHotkey);
          } catch (e) {
            if (!String(e).startsWith("hotkey_unavailable")) throw e;
            warning = e; // saved, only the shortcut is taken
          }
        }
        setFolderBase({ name: folderName, hotkey: folderHotkey });
        l = await refresh(true);
        if (warning) fail(warning);
      }
      return l;
    } catch (e) {
      return fail(e);
    }
  }

  // Autosave (no Save button): edits are written shortly after the last keystroke, one save at a time.
  const saving = useRef<Promise<unknown>>(Promise.resolve());
  useEffect(() => {
    if (!dirty && !folderDirty) return;
    const id = setTimeout(() => (saving.current = saving.current.then(saveCurrent)), 600);
    return () => clearTimeout(id);
  }, [draft, folderName, folderHotkey]); // eslint-disable-line react-hooks/exhaustive-deps

  async function select(next: Sel) {
    const l = await saveCurrent();
    if (l !== false) {
      applySelection(next, l);
      setMulti([]);
      setView("library");
      setTrashSel(null);
      setTrashMulti([]);
    }
    return l !== false;
  }

  async function openTrash(which: TrashSel, group: number[] = []) {
    if (!(await select(null))) return;
    setTrashSel(which);
    setTrashMulti(group);
  }

  /** Ctrl+click on a trashed row: add it to / remove it from the trash group. */
  function toggleTrash(id: number) {
    const base = trashMulti.length ? trashMulti : typeof trashSel === "number" ? [trashSel] : [];
    const next = base.includes(id) ? base.filter((x) => x !== id) : [...base, id];
    void openTrash(next.length === 1 ? next[0] : "all", next.length > 1 ? next : []);
  }

  async function restoreTrash(ids: number[]) {
    let phrases = 0, folders = 0;
    try {
      await asOne(async () => {
        for (const id of ids) {
          const r = await api.trashRestore(id);
          phrases += r.phrases;
          folders += r.folders;
        }
      });
      setMsg({ text: t("restored", { phrases, folders }), error: false });
      await refresh();
    } catch (e) {
      fail(e);
    }
    setTrashMulti([]);
    if (trashSel !== null) setTrashSel("all");
    void loadTrash();
  }

  /** What the user does as one thing is one Ctrl+Z, however many calls it takes. */
  async function asOne(change: () => Promise<void>) {
    await api.undoGroup(true);
    try {
      await change();
    } finally {
      await api.undoGroup(false);
    }
  }

  /** Ctrl+Z: library, trash and settings as before the last change (deleted, moved, renamed, edited...). Ctrl+Y: the opposite. */
  const pendingSettings = useRef(async () => {});
  const travel = useRef(async (_: "undo" | "redo") => {});
  travel.current = async (which) => {
    if ((await saveCurrent()) === false) {
      // refused because of the shortcut, so never saved: that is what goes back
      if (which === "undo" && base) setDraft((d) => d && { ...d, hotkey: base.hotkey });
      if (which === "undo") setFolderHotkey(folderBase.hotkey);
      return;
    }
    try {
      await pendingSettings.current();
      if (!(await api[which]())) return setMsg({ text: t(which === "undo" ? "nothingToUndo" : "nothingToRedo"), error: false });
      const l = await refresh();
      applySelection(sel, l);
      setMulti((m) => m.filter((i) => (i.kind === "entry" ? l.entries : l.folders).some((x) => x.id === i.id)));
      setSettings(await api.settings());
      void loadTrash();
      if (trashSel !== null) setTrashSel("all");
      setMsg({ text: t(which === "undo" ? "undone" : "redone"), error: false });
    } catch (e) {
      fail(e);
    }
  };
  const travelling = useRef(false);
  async function undoOrRedo(which: "undo" | "redo", el: Element | null) {
    if (el && el === typedIn.current) {
      const before = typed.current;
      document.execCommand(which); // the field's own
      if (typed.current !== before) return;
    }
    if (travelling.current) return; // key held down: one at a time
    travelling.current = true;
    await saving.current;
    await travel.current(which);
    setTimeout(() => (travelling.current = false), 50); // once what came back is on the page
  }

  async function deleteForever(ids: number[] | "all") {
    try {
      if (ids === "all") await api.trashClear();
      else await asOne(async () => {
        for (const id of ids) await api.trashDelete(id);
      });
    } catch (e) {
      fail(e);
    }
    setTrashMulti([]);
    if (trashSel !== null) setTrashSel("all");
    void loadTrash();
  }

  function expand(id: number | null) {
    if (id !== null) setCollapsed((c) => (c.has(id) ? new Set([...c].filter((x) => x !== id)) : c));
  }

  async function newEntry(folderId = targetFolderId) {
    if ((await saveCurrent()) === false) return;
    try {
      const id = await api.saveEntry({
        id: 0, folderId, name: t("newEntry"), trigger: "", body: "",
        immediate: true, caseSensitive: false, enabled: true, hotkey: "", color: "", uses: 0, shared: false, // user: always expand right away
      });
      expand(folderId);
      applySelection({ kind: "entry", id }, await refresh());
      setView("library");
      setNaming((n) => n + 1);
    } catch (e) {
      fail(e);
    }
  }

  async function newFolder(parentId = targetFolderId) {
    if ((await saveCurrent()) === false) return;
    try {
      const id = await api.addFolder(parentId, t("newFolder"));
      expand(parentId);
      applySelection({ kind: "folder", id }, await refresh());
      setView("library");
      setNaming((n) => n + 1);
    } catch (e) {
      fail(e);
    }
  }

  /** Moves to the trash right away, no confirmation: the status bar offers Undo (the trash keeps a snapshot). */
  async function remove(target: Sel = sel) {
    const group = multi.length && (!target || multiKeys.has(keyOf(target))) ? topLevel(multi) : null;
    const items = (group ?? (target ? [target] : [])).filter((i) => !isShared(i));
    if (!items.length) return;
    try {
      await asOne(async () => {
        for (const it of items) await (it.kind === "entry" ? api.deleteEntry(it.id) : api.deleteFolder(it.id));
      });
      setMulti([]);
      const l = await refresh();
      const fresh = await api.trash();
      setTrash(fresh);
      const undo = fresh.slice(0, items.length).map((x) => x.id); // newest first = the ones just deleted
      setMsg({ text: t("deletedN", { n: items.length }), error: false, undo });
      // keep the current selection unless it was deleted (a folder takes its content with it)
      const still = sel && (sel.kind === "entry" ? l.entries.some((e) => e.id === sel.id) : l.folders.some((f) => f.id === sel.id));
      if (!still) applySelection(null, l);
    } catch (e) {
      fail(e);
    }
  }

  async function undoDelete(ids: number[]) {
    try {
      await asOne(async () => {
        for (const id of [...ids].reverse()) await api.trashRestore(id);
      });
      setMsg({ text: t("undone"), error: false });
      await refresh();
    } catch (e) {
      fail(e);
    }
    void loadTrash();
  }

  /** Ctrl+C in the tree: what Ctrl+V will copy (folders with their content, phrases). */
  const copied = useRef<Item[]>([]);
  async function paste(target = targetFolderId) {
    const items = copied.current;
    if (!items.length || (await saveCurrent()) === false) return;
    try {
      await api.pasteItems(items.filter((i) => i.kind === "folder").map((i) => i.id), items.filter((i) => i.kind === "entry").map((i) => i.id), target);
      expand(target);
      await refresh();
      setMsg({ text: t("pasted"), error: false });
    } catch (e) {
      fail(e);
    }
  }

  /** Arrows and Enter in the tree: rows in screen order, like Explorer. */
  function treeKey(key: string) {
    const rows = [...document.querySelectorAll<HTMLElement>("nav.tree [data-key]")];
    if (!rows.length) return;
    const cur = sel ? rows.findIndex((r) => r.dataset.key === keyOf(sel)) : -1;
    const go = (row?: HTMLElement) => {
      const k = row?.dataset.key;
      if (!k) return;
      void select({ kind: k[0] === "f" ? "folder" : "entry", id: Number(k.slice(1)) }).then(() =>
        requestAnimationFrame(() => document.querySelector<HTMLElement>(`nav.tree [data-key="${k}"] .label`)?.focus()),
      );
    };
    const folder = sel?.kind === "folder" ? sel.id : null;
    if (key === "ArrowDown") go(rows[Math.min(rows.length - 1, cur + 1)]);
    else if (key === "ArrowUp") go(rows[Math.max(0, cur - 1)]);
    else if (key === "ArrowRight" && folder !== null) (collapsed.has(folder) ? toggleFolder(folder) : go(rows[cur + 1]));
    else if (key === "ArrowLeft") {
      if (folder !== null && !collapsed.has(folder)) toggleFolder(folder);
      else if (sel) go(rows.find((r) => r.dataset.key === `f${parentOf(sel)}`));
    } else if (key === "Enter") {
      if (folder !== null) toggleFolder(folder);
      else document.querySelector<HTMLElement>(".editor textarea")?.focus();
    }
  }

  // App shortcuts. On window: after a box selection the focus is on no row, so the app's own onKeyDown wouldn't see them.
  const onKey = useRef((_: KeyboardEvent) => {});
  onKey.current = (e) => {
    if (e.key === "Escape") {
      setMulti([]);
      setTrashMulti([]);
    }
    if (e.defaultPrevented) return; // e.g. a shortcut field recording Ctrl+Shift+N
    const el = e.target as HTMLElement | null;
    const ctrl = e.ctrlKey || e.metaKey;
    const k = e.key.toLowerCase();
    const run = (f: () => unknown) => {
      e.preventDefault();
      void f();
    };
    if (ctrl && k === "n") return run(() => (e.shiftKey ? newFolder() : newEntry()));
    if (ctrl && k === "f") return run(() => (setView("library"), searchRef.current?.select()));
    const back = undoKey(e);
    if (back) return run(() => undoOrRedo(back, el));
    if (el?.closest?.("input, textarea, select, [contenteditable=true]")) return;
    if (view !== "library" || trashSel !== null) return;
    // the Mac key that says "delete" is Backspace
    if (e.key === "Delete" || (isMac && e.key === "Backspace")) return run(() => remove(multi.length ? null : sel));
    if (e.key === "F2" && sel && !isShared(sel)) return run(() => rename(sel));
    if (ctrl && k === "c" && (multi.length || sel)) {
      copied.current = topLevel(multi.length ? multi : [sel!]);
      return run(() => setMsg({ text: t("copied", { n: copied.current.length }), error: false }));
    }
    if (ctrl && k === "v") return run(() => paste());
    const inTree = !el || el === document.body || !!el.closest?.("nav.tree");
    if (inTree && !ctrl && ["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Enter"].includes(e.key)) run(() => treeKey(e.key));
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => onKey.current(e);
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, []);

  async function rename(target: NonNullable<Sel>) {
    await select(target);
    setNaming((n) => n + 1);
  }

  /** Copy of a phrase without abbreviation and shortcut (both must be unique). */
  async function duplicate(id: number) {
    const l = await saveCurrent();
    const e = l && l.entries.find((x) => x.id === id);
    if (!e) return;
    try {
      const copy = await api.saveEntry({ ...e, id: 0, name: `${e.name} ${t("copySuffix")}`.trim(), trigger: "", hotkey: "", uses: 0 });
      applySelection({ kind: "entry", id: copy }, await refresh());
      setView("library");
      setNaming((n) => n + 1);
    } catch (err) {
      fail(err);
    }
  }

  /** True if folder `id` is `ancestor` or lies somewhere below it. */
  function isInside(id: number | null, ancestor: number) {
    for (let cur = id; cur !== null; cur = lib?.folders.find((f) => f.id === cur)?.parentId ?? null) {
      if (cur === ancestor) return true;
    }
    return false;
  }

  /** Folder that contains an item (null = top level). */
  function parentOf(i: Item) {
    return (i.kind === "entry" ? lib?.entries.find((e) => e.id === i.id)?.folderId : lib?.folders.find((f) => f.id === i.id)?.parentId) ?? null;
  }

  /** Drops items that are already inside another selected folder (the folder takes them along). */
  function topLevel(items: Item[]) {
    const folders = items.filter((i) => i.kind === "folder").map((i) => i.id);
    return items.filter((i) => !folders.some((f) => isInside(parentOf(i), f)));
  }

  function canDrop(items: Item[] | null, folderId: number | null) {
    if (!items?.length || items.some((i) => isShared(i) || (i.kind === "folder" && isInside(folderId, i.id)))) return false;
    if (folderId !== null && sharedFolders.has(folderId)) return false;
    return items.some((i) => parentOf(i) !== folderId);
  }

  /** Dragged phrase dropped before/after another phrase of the same folder: manual order. */
  async function reorder(id: number, targetId: number, after: boolean, folderId: number | null) {
    const ids = (tree.entries.get(folderId) ?? []).map((e) => e.id).filter((x) => x !== id);
    ids.splice(ids.indexOf(targetId) + (after ? 1 : 0), 0, id);
    try {
      await api.reorderEntries(ids);
      await refresh();
    } catch (e) {
      fail(e);
    }
  }

  /** "Ordina A-Z": the folder's phrases go back to alphabetical order. */
  async function sortFolder(folderId: number | null) {
    try {
      await api.sortFolder(folderId);
      await refresh();
    } catch (e) {
      fail(e);
    }
  }

  async function moveTo(items: Item[], folderId: number | null) {
    const l = await saveCurrent();
    if (!l) return;
    try {
      await asOne(async () => {
        for (const item of items) {
          if (parentOf(item) === folderId) continue;
          if (item.kind === "entry") {
            const e = l.entries.find((x) => x.id === item.id);
            if (e) await api.saveEntry({ ...e, folderId });
          } else {
            await api.moveFolder(item.id, folderId);
          }
        }
      });
      setMsg({ text: t("moved"), error: false });
    } catch (e) {
      fail(e);
    }
    expand(folderId);
    try {
      applySelection(sel, await refresh()); // re-read the editor: its folder may have changed
    } catch (e) {
      fail(e);
    }
  }

  function dragOver(e: DragEvent, folderId: number | null, key: string) {
    e.stopPropagation();
    if (!canDrop(dragged.current, folderId)) return; // no preventDefault = drop refused
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (dropKey !== key) setDropKey(key);
  }

  function drop(e: DragEvent, folderId: number | null) {
    e.preventDefault();
    e.stopPropagation();
    const items = dragged.current;
    dragged.current = null;
    setDropKey(null);
    if (items && canDrop(items, folderId)) void moveTo(items, folderId);
  }

  function openMenu(e: MouseEvent, target: Sel) {
    e.preventDefault();
    e.stopPropagation();
    if (target && !multiKeys.has(keyOf(target))) void select(target); // right-click inside the group keeps it
    setMenu({ x: e.clientX, y: e.clientY, target });
  }

  /** Ctrl+click: add to / remove from the group instead of opening. */
  function toggleMulti(item: Item) {
    const base = multi.length ? multi : sel ? [sel] : [];
    const k = keyOf(item);
    setMulti(base.some((i) => keyOf(i) === k) ? base.filter((i) => keyOf(i) !== k) : [...base, item]);
  }

  const rowAttrs: RowAttrs = (item, dropFolder) => {
    const attrs: HTMLAttributes<HTMLDivElement> = {
      onContextMenu: (e) => openMenu(e, item),
      onClickCapture: (e) => {
        if (!item || !(e.ctrlKey || e.metaKey)) return;
        e.preventDefault();
        e.stopPropagation();
        toggleMulti(item);
      },
    };
    if (dropFolder === undefined) return attrs; // search results: menu only
    const key = dropFolder === null ? "root" : `f${dropFolder}`;
    return {
      ...attrs,
      draggable: !(item && isShared(item)),
      onDragStart: (e) => {
        e.stopPropagation();
        dragged.current = item && multiKeys.has(keyOf(item)) ? topLevel(multi) : item ? [item] : null;
        e.dataTransfer.effectAllowed = "move";
        e.dataTransfer.setData(DRAG_TYPE, JSON.stringify(item));
      },
      onDragEnd: () => {
        dragged.current = null;
        setDropKey(null);
      },
      onDragOver: (e) => {
        // one phrase over another phrase of its own folder: drop line above/below it (manual order)
        const d = dragged.current;
        if (item?.kind === "entry" && d?.length === 1 && d[0].kind === "entry" && d[0].id !== item.id && parentOf(d[0]) === dropFolder && !isShared(item)) {
          e.preventDefault();
          e.stopPropagation();
          e.dataTransfer.dropEffect = "move";
          const r = e.currentTarget.getBoundingClientRect();
          const k = (e.clientY < r.top + r.height / 2 ? "b" : "a") + item.id;
          if (dropKey !== k) setDropKey(k);
          return;
        }
        dragOver(e, dropFolder, key);
      },
      onDrop: (e) => {
        const d = dragged.current?.[0];
        if (item?.kind === "entry" && d && dropKey && /^[ab]\d/.test(dropKey)) {
          e.preventDefault();
          e.stopPropagation();
          const after = dropKey[0] === "a";
          dragged.current = null;
          setDropKey(null);
          void reorder(d.id, item.id, after, dropFolder);
          return;
        }
        drop(e, dropFolder);
      },
    };
  };

  async function importFile(input: HTMLInputElement) {
    const r = await importPicked(t, input);
    if (!r) return;
    setMsg(r);
    if (!r.error) await refresh().catch(fail);
  }

  async function exportData(folderId: number | null = null) {
    setMsg(await exportLibrary(t, folderId));
  }

  function menuItems(m: Menu): MenuItem[] {
    const mi = (k: Key, run: () => unknown): MenuItem => [t(k), run, DANGER.has(k)];
    const { target, trash: trashTarget } = m;
    if (trashTarget === "all") return [mi("trashClear", () => deleteForever("all"))];
    if (typeof trashTarget === "number") {
      const ids = trashMulti.length > 1 && trashMulti.includes(trashTarget) ? trashMulti : [trashTarget];
      return [mi("trashRestore", () => restoreTrash(ids)), null, mi("trashDeleteForever", () => deleteForever(ids))];
    }
    const inGroup = !!target && multiKeys.has(keyOf(target)) && multi.length > 1;
    if (target && !inGroup && isShared(target)) return []; // read-only: no menu
    const moving = (inGroup ? topLevel(multi) : target ? [target] : []).filter((i) => !isShared(i));
    if (m.move) {
      const dests: [string, number | null][] = [[t("moveRoot"), null], ...folderOptions.map((o): [string, number] => [o.label.replace(/^ +/, (sp) => "\u00a0".repeat(sp.length)), o.id])];
      return dests.filter(([, id]) => canDrop(moving, id)).map(([label, id]) => [label, () => moveTo(moving, id)]);
    }
    const moveItem = mi("ctxMoveTo", () => setMenu({ ...m, move: true })); // runs after the menu closes: reopens it as the folder list
    const copyItem = mi("ctxCopy", () => (copied.current = moving.length ? moving : target ? [target] : []));
    const pasteItem = (to: number | null) => (copied.current.length ? mi("ctxPaste", () => paste(to)) : null);
    if (inGroup) return [copyItem, moveItem, null, mi("ctxDeleteSelected", () => remove(target))];
    if (!target) {
      return [
        mi("ctxNewRootFolder", () => newFolder(null)),
        mi("newEntry", () => newEntry(null)),
        pasteItem(null),
        null,
        mi("ctxImport", () => fileRef.current?.click()),
        mi("ctxExportAll", () => exportData()),
        mi("ctxSortAZ", () => sortFolder(null)),
      ];
    }
    if (target.kind === "folder") {
      return [
        mi("ctxNewSubfolder", () => newFolder(target.id)),
        mi("ctxNewPhraseHere", () => newEntry(target.id)),
        mi("ctxNewRootFolder", () => newFolder(null)),
        null,
        mi("ctxRename", () => rename(target)),
        copyItem,
        pasteItem(target.id),
        moveItem,
        mi("ctxExportFolder", () => exportData(target.id)),
        mi("ctxSortAZ", () => sortFolder(target.id)),
        null,
        mi("delete", () => remove(target)),
      ];
    }
    const folderId = lib?.entries.find((e) => e.id === target.id)?.folderId ?? null;
    return [
      mi("newEntry", () => newEntry(folderId)), // on a phrase: lands next to it, in its folder
      mi("ctxNewRootFolder", () => newFolder(null)),
      null,
      mi("ctxRename", () => rename(target)),
      mi("ctxDuplicate", () => duplicate(target.id)),
      copyItem,
      moveItem,
      null,
      mi("delete", () => remove(target)),
    ];
  }

  /** Rows touched by the selection box: library items, or else trashed items (never both). */
  function bandHits(nav: HTMLElement, b: Band): { items: Item[]; trashed: number[] } {
    const r = nav.getBoundingClientRect();
    const top = Math.min(b.y0, b.y1), bottom = Math.max(b.y0, b.y1);
    const items: Item[] = [], trashed: number[] = [];
    nav.querySelectorAll<HTMLElement>("[data-key], [data-tkey]").forEach((el) => {
      const q = el.getBoundingClientRect();
      const y0 = q.top - r.top + nav.scrollTop, y1 = q.bottom - r.top + nav.scrollTop;
      if (y1 <= top || y0 >= bottom) return;
      const k = el.dataset.key;
      if (k) items.push({ kind: k[0] === "f" ? "folder" : "entry", id: Number(k.slice(1)) });
      else trashed.push(Number(el.dataset.tkey));
    });
    return items.length ? { items, trashed: [] } : { items, trashed };
  }

  function bandPoint(nav: HTMLElement, e: { clientX: number; clientY: number }) {
    const r = nav.getBoundingClientRect();
    return { x: e.clientX - r.left + nav.scrollLeft, y: e.clientY - r.top + nav.scrollTop };
  }

  function installUpdate() {
    setUpdating(true);
    api.updateInstall().catch((e) => (setUpdating(false), fail(e)));
  }

  async function googleLogin() {
    setLoggingIn(true);
    try {
      setSync(await api.syncLogin());
    } catch (e) {
      if (String(e) !== "google_login_cancelled") fail(e);
    } finally {
      setLoggingIn(false);
    }
  }

  async function togglePause() {
    if (!lib) return;
    try {
      await api.setPaused(!lib.paused);
      await refresh();
    } catch (e) {
      fail(e);
    }
  }

  function toggleFolder(id: number) {
    setCollapsed((c) => {
      const next = new Set(c);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }

  /** CSS colour of a folder's icon ("" stored = default yellow). */
  function folderColor(id: number | null) {
    const f = id === null ? undefined : lib?.folders.find((x) => x.id === id);
    return hex(f?.color ?? "") || "var(--folder)";
  }
  /** Phrase icon colour: its own, its folder's ("folder"), or none (default light blue). */
  const phraseColor = (e: Entry) => (e.color === "folder" ? (e.folderId === null ? "" : folderColor(e.folderId)) : hex(e.color));
  const treeProps = { tree, collapsed, isSel, onSelect: select, onToggle: toggleFolder, row: rowAttrs, dropKey, phraseColor, t };
  const group = topLevel(multi);
  const groupTarget = moveTarget === "" ? null : Number(moveTarget);

  return (
    <div className="app">
      <header className="toolbar">
        <div className="brand">
          <img src={logo} alt="" width={23} height={23} />
          <span>Phrase X</span>
        </div>
        <button className="accent" title={`${t("newEntry")} (${local("Ctrl+N")})`} onClick={() => newEntry()}>{PhraseIcon}<span>{t("newEntry")}</span></button>
        <button title={`${t("newFolder")} (${t("kbdNewFolder")})`} onClick={() => newFolder()}>{FolderIcon}<span>{t("newFolder")}</span></button>
        <button onClick={() => remove()} disabled={!sel && !multi.length} title={t("delete")}>{TrashIcon}<span>{t("delete")}</span></button>
        <button onClick={() => fileRef.current?.click()} title={t("importTitle")}>{ImportIcon}<span>{t("importShort")}</span></button>
        <button onClick={() => exportData()} title={t("exportTitle")}>{ExportIcon}<span>{t("exportShort")}</span></button>
        <input ref={fileRef} type="file" accept={IMPORT_ACCEPT} hidden onChange={(e) => void importFile(e.currentTarget)} />
        <input
          ref={searchRef}
          className="search"
          type="search"
          data-noexpand
          value={query}
          placeholder={t("search")}
          aria-label={t("search")}
          title={local("Ctrl+F")}
          onChange={(e) => setQuery(e.target.value)}
        />
        <span className="spacer" />
        {sync?.configured ? (
          sync.email ? (
            <button
              className="account"
              title={sync.email}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                setAccountMenu({ x: r.left, y: r.bottom + 4 });
              }}
            >
              {AccountIcon}
              <span>{sync.name || sync.email}</span>
            </button>
          ) : (
            <button title={loggingIn ? t("syncLoggingIn") : t("syncLogin")} onClick={() => void (loggingIn ? api.syncCancelLogin() : googleLogin())}>
              {AccountIcon}
              <span>{loggingIn ? t("syncLoggingIn") : t("syncLogin")}</span>
            </button>
          )
        ) : null}
        {update ? (
          <button
            className="accent"
            disabled={updating}
            title={t("updateTitle", { v: update })}
            onClick={installUpdate}
          >
            {updating ? t("updating") : t("update")}
          </button>
        ) : null}
        {lib?.paused ? <button className="paused-badge" onClick={togglePause} title={t("resume")}>{t("paused")}</button> : null}
        <button className={view === "settings" ? "on" : undefined} title={t("settings")} onClick={() => setView(view === "settings" ? "library" : "settings")}>
          {GearIcon}<span>{t("settings")}</span>
        </button>
      </header>
      {noPermission ? (
        <p className="permission">
          <span>{t("permissionHint")}</span>
          <button className="paused-badge" onClick={() => void api.askPermission().catch(fail)}>{t("permission")}</button>
        </p>
      ) : null}

      <main className="panes">
        <nav
          className={dropKey === "root" ? "tree drop" : "tree"}
          aria-label={t("search")}
          onPointerDown={(e) => {
            // empty area of the tree or of a row (beside the name); the name itself is clicked or dragged
            // (Ctrl+click is the right click of a Mac)
            if (e.button !== 0 || (isMac && e.ctrlKey) || results || (e.target as Element).closest("button")) return;
            e.currentTarget.setPointerCapture(e.pointerId);
            const { x, y } = bandPoint(e.currentTarget, e);
            setBand({ x0: x, y0: y, x1: x, y1: y });
          }}
          onPointerMove={(e) => {
            if (!band) return;
            const { x, y } = bandPoint(e.currentTarget, e);
            const next = { ...band, x1: x, y1: y };
            setBand(next);
            const h = bandHits(e.currentTarget, next);
            setMulti(h.items);
            setTrashMulti(h.trashed);
          }}
          onPointerUp={(e) => {
            if (!band) return;
            const { items: hits, trashed } = bandHits(e.currentTarget, band);
            const click = Math.abs(band.x1 - band.x0) < 4 && Math.abs(band.y1 - band.y0) < 4;
            setBand(null);
            const ctrl = click && (e.ctrlKey || e.metaKey);
            if (ctrl && hits[0]) toggleMulti(hits[0]);
            else if (ctrl && trashed[0]) toggleTrash(trashed[0]);
            else if (trashed.length) void openTrash(trashed.length === 1 ? trashed[0] : "all", trashed.length > 1 ? trashed : []);
            else if (click || hits.length < 2) {
              setMulti([]);
              void select(hits[0] ?? null); // click beside a name opens it; on the empty area new items go to the top level
            }
          }}
          onDoubleClick={(e) => {
            // anywhere on a folder's row opens/closes it (the tree captures the pointer, so look under it)
            const hit = document.elementFromPoint(e.clientX, e.clientY);
            const id = hit?.closest(".chevron") ? null : /^f(\d+)$/.exec(hit?.closest<HTMLElement>("[data-key]")?.dataset.key ?? "")?.[1];
            if (id) toggleFolder(Number(id));
          }}
          onContextMenu={(e) => openMenu(e, null)}
          onDragOver={(e) => (results ? undefined : dragOver(e, null, "root"))}
          onDragLeave={(e) => {
            if (e.target === e.currentTarget) setDropKey(null);
          }}
          onDrop={(e) => drop(e, null)}
        >
          {band ? (
            <div
              className="band"
              style={{ left: Math.min(band.x0, band.x1), top: Math.min(band.y0, band.y1), width: Math.abs(band.x1 - band.x0), height: Math.abs(band.y1 - band.y0) }}
            />
          ) : null}
          {results ? (
            results.folders.length || results.entries.length ? (
              <>
                {results.folders.map((f) => <TreeFolder key={f.id} folder={f} depth={0} {...treeProps} />)}
                {results.entries.map((e) => <EntryRow key={e.id} entry={e} depth={0} selected={isSel("entry", e.id)} onSelect={select} attrs={rowAttrs({ kind: "entry", id: e.id })} color={phraseColor(e)} t={t} />)}
              </>
            ) : (
              <p className="muted pad">{t("noResults")}</p>
            )
          ) : (
            <>
              {(tree.folders.get(null) ?? []).map((f) => <TreeFolder key={f.id} folder={f} depth={0} {...treeProps} />)}
              {(tree.entries.get(null) ?? []).map((e) => (
                <EntryRow key={e.id} entry={e} depth={0} selected={isSel("entry", e.id)} onSelect={select} attrs={rowAttrs({ kind: "entry", id: e.id }, null)} drop={dropSide(dropKey, e.id)} color={phraseColor(e)} t={t} />
              ))}
              <TrashNode
                items={trash}
                open={trashOpen}
                selected={trashSel}
                group={trashMulti}
                onToggle={() => setTrashOpen(!trashOpen)}
                onSelect={(w) => void openTrash(w)}
                onCtrl={toggleTrash}
                onMenu={(e, w) => {
                  e.preventDefault();
                  e.stopPropagation();
                  if (!(typeof w === "number" && trashMulti.length > 1 && trashMulti.includes(w))) void openTrash(w); // right-click in the group keeps it
                  setMenu({ x: e.clientX, y: e.clientY, target: null, trash: w });
                }}
                t={t}
              />
            </>
          )}
        </nav>
        {accountMenu ? (
          <ContextMenu
            menu={{ ...accountMenu, target: null }}
            items={[
              [t("settings"), () => setView("settings")],
              null,
              [t("syncLogout"), () => api.syncLogout().then(setSync).catch(fail), true],
            ]}
            onClose={() => setAccountMenu(null)}
          />
        ) : null}
        {menu && menuItems(menu).length ? <ContextMenu key={menu.move ? "move" : "main"} menu={menu} items={menuItems(menu)} onClose={() => setMenu(null)} /> : null}

        <section className="detail">
          {view === "settings" && settings ? (
            <SettingsView key={lang} initial={settings} pending={pendingSettings} t={t} update={update} updating={updating} onUpdate={installUpdate} onSaved={(s) => (setSettings(s), void (typedIn.current = null))} onImported={() => void refresh()} />
          ) : trashSel !== null ? (
            <TrashView key={String(trashSel) + trashMulti.join()} items={trash} selected={trashSel} group={trashMulti} onSelect={(w) => void openTrash(w)} onCancelGroup={() => setTrashMulti([])} onRestore={restoreTrash} onDelete={deleteForever} t={t} />
          ) : multi.length > 1 ? (
            <div className="editor">
              <h2>{t("selectedCount", { n: group.length })}</h2>
              <label className="field">
                <span>{t("moveTo")}</span>
                <select value={moveTarget} onChange={(e) => setMoveTarget(e.target.value)}>
                  <option value="">{t("noFolder")}</option>
                  {folderOptions.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
                </select>
              </label>
              <div className="row">
                <button className="primary" disabled={!canDrop(group, groupTarget)} onClick={() => void moveTo(group, groupTarget)}>{t("moveHere")}</button>
                <button onClick={() => void remove()}>{t("delete")}</button>
                <button onClick={() => setMulti([])}>{t("cancel")}</button>
              </div>
            </div>
          ) : draft ? (
            <Editor draft={draft} setDraft={setDraft} folderOptions={folderOptions} folderColor={folderColor(draft.folderId)} readOnly={readOnly} nameRef={nameRef} entries={lib?.entries ?? []} t={t} />
          ) : selectedFolder ? (
            <form className="editor" onSubmit={(e) => e.preventDefault()}>
              <fieldset className="contents" disabled={readOnly}>
              <label className="field">
                <span>{t("folderName")}</span>
                <input ref={nameRef} value={folderName} onChange={(e) => setFolderName(e.target.value)} />
              </label>
              <label className="field">
                <span>{t("folderHotkey")}</span>
                <HotkeyInput value={folderHotkey} placeholder={t("hotkeyHint")} onChange={setFolderHotkey} />
              </label>
              <p className="muted field-note">{t("folderHotkeyTip")}</p>
              <div className="field">
                <span>{t("folderColor")}</span>
                <div className="row">
                  <ColorPicker
                    value={selectedFolder.color}
                    special={[["", "var(--folder)", t("folderColorDefault")]]}
                    onChange={(c) => void api.setFolderColor(selectedFolder.id, c).then(() => refresh()).catch(fail)}
                    t={t}
                  />
                  <button type="button" title={t("applyColorTip")} onClick={() => void api.applyFolderColor(selectedFolder.id).then(() => refresh()).then(() => setMsg({ text: t("colorApplied"), error: false })).catch(fail)}>
                    {t("applyColor")}
                  </button>
                </div>
              </div>
              <div className="row end">
                {readOnly ? <span className="muted">{t("readOnly")}</span> : (
                  <>
                    <button type="button" className="danger" onClick={() => void remove({ kind: "folder", id: selectedFolder.id })}>{TrashIcon}{t("deleteFolder")}</button>
                    <span className="spacer" />
                    <button type="button" onClick={() => void sortFolder(selectedFolder.id)}>{t("ctxSortAZ")}</button>
                  </>
                )}
              </div>
              </fieldset>
            </form>
          ) : (
            <div className="welcome">
              <img src={logo} alt="" width={68} height={68} />
              <h1>{t("emptyTitle")}</h1>
              <p className="muted">{t("emptyHint")}</p>
            </div>
          )}
        </section>
      </main>

      {msg ? (
        <div className={msg.error ? "toast error" : "toast"} role="status" title={msg.title}>
          {msg.text}
          {msg.undo?.length ? <button className="link" onClick={() => void undoDelete(msg.undo!)}>{t("undo")}</button> : null}
        </div>
      ) : null}
    </div>
  );
}

type TreeProps = {
  tree: Tree;
  collapsed: Set<number>;
  isSel: (kind: Item["kind"], id: number) => boolean;
  onSelect: (s: Sel) => void;
  onToggle: (id: number) => void;
  row: RowAttrs;
  dropKey: string | null;
  phraseColor: (e: Entry) => string;
  t: T;
};

function ContextMenu({ menu, items, onClose }: { menu: Menu; items: MenuItem[]; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => ref.current?.querySelector("button")?.focus(), []);
  // keep it on screen (~28px per row, 220px wide)
  const left = Math.max(4, Math.min(menu.x, window.innerWidth - 230));
  const top = Math.max(4, Math.min(menu.y, window.innerHeight - items.length * 28 - 12));
  return (
    <div className="menu-backdrop" onMouseDown={onClose} onContextMenu={(e) => { e.preventDefault(); onClose(); }}>
      <div
        ref={ref}
        className="menu"
        role="menu"
        style={{ left, top }}
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          const buttons = [...(ref.current?.querySelectorAll("button") ?? [])];
          const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
          if (e.key === "Escape") onClose();
          else if (e.key === "ArrowDown") buttons[(i + 1) % buttons.length]?.focus();
          else if (e.key === "ArrowUp") buttons[(i - 1 + buttons.length) % buttons.length]?.focus();
          else return;
          e.preventDefault();
        }}
      >
        {items.map((it, i) =>
          it ? (
            <button key={i} role="menuitem" className={it[2] ? "danger" : ""} onClick={() => { onClose(); void it[1](); }}>
              {it[0]}
            </button>
          ) : (
            <hr key={`sep${i}`} />
          ),
        )}
      </div>
    </div>
  );
}

const DANGER = new Set<Key>(["delete", "trashDeleteForever", "trashClear"]);

/** Days left before a trashed item is purged (the store drops it after 30). */
function daysLeft(deletedAt: string) {
  const age = (Date.now() - new Date(deletedAt.replace(" ", "T")).getTime()) / 86_400_000;
  return Math.max(0, Math.ceil(30 - age));
}

type TrashNodeProps = {
  items: TrashItem[];
  open: boolean;
  selected: TrashSel;
  group: number[];
  onToggle: () => void;
  onSelect: (w: TrashSel) => void;
  onCtrl: (id: number) => void;
  onMenu: (e: MouseEvent, w: TrashSel) => void;
  t: T;
};

/** The trash at the bottom of the tree: deleted folders and phrases, greyed, restorable. */
function TrashNode({ items, open, selected, group, onToggle, onSelect, onCtrl, onMenu, t }: TrashNodeProps) {
  const isSel = (id: number) => (group.length ? group.includes(id) : selected === id);
  return (
    <>
      <div className={selected === "all" ? "node trash-node selected" : "node trash-node"} style={{ paddingLeft: 6 }} onContextMenu={(e) => onMenu(e, "all")}>
        <button className={open ? "chevron open" : "chevron"} aria-label={t("trashTitle")} aria-expanded={open} onClick={onToggle}>
          ›
        </button>
        <button className="label" onClick={() => onSelect("all")} onDoubleClick={onToggle}>
          {TrashIcon}
          <span className="name">{t("trashTitle")}</span>
        </button>
        {items.length ? <kbd>{items.length}</kbd> : null}
      </div>
      {open
        ? items.map((it) => (
            <div key={it.id} className={isSel(it.id) ? "node trashed selected" : "node trashed"} style={{ paddingLeft: 6 + 16 + 18 }} data-tkey={it.id} onContextMenu={(e) => onMenu(e, it.id)}>
              <button className="label" onClick={(e) => (e.ctrlKey || e.metaKey ? onCtrl(it.id) : onSelect(it.id))}>
                {it.isFolder ? FolderFill : PhraseFill}
                <span className="name">{it.label || t("unnamed")}</span>
              </button>
            </div>
          ))
        : null}
    </>
  );
}

/** Two clicks for what cannot be undone: the first arms it, the second does it (no native popup). */
function ConfirmButton({ label, confirm, onConfirm, t }: { label: Key; confirm: Key; onConfirm: () => unknown; t: T }) {
  const [armed, setArmed] = useState(false);
  return armed ? (
    <>
      <button className="danger-fill" onClick={() => void onConfirm()}>{t(confirm)}</button>
      <button onClick={() => setArmed(false)}>{t("cancel")}</button>
    </>
  ) : (
    <button onClick={() => setArmed(true)}>{t(label)}</button>
  );
}

type TrashViewProps = {
  items: TrashItem[];
  selected: TrashSel;
  group: number[];
  onSelect: (w: TrashSel) => void;
  onCancelGroup: () => void;
  onRestore: (ids: number[]) => unknown;
  onDelete: (ids: number[] | "all") => unknown;
  t: T;
};

function TrashView({ items, selected, group, onSelect, onCancelGroup, onRestore, onDelete, t }: TrashViewProps) {
  if (group.length > 1) {
    return (
      <div className="editor">
        <h2>{t("trashSelected", { n: group.length })}</h2>
        <div className="row">
          <button className="primary" onClick={() => void onRestore(group)}>{t("trashRestore")}</button>
          <ConfirmButton label="trashDeleteForever" confirm="trashConfirmForever" onConfirm={() => onDelete(group)} t={t} />
          <button onClick={onCancelGroup}>{t("cancel")}</button>
        </div>
      </div>
    );
  }
  const it = typeof selected === "number" ? items.find((x) => x.id === selected) : undefined;
  if (it) {
    return (
      <div className="editor">
        <h2>{it.label || t("unnamed")}</h2>
        <p className="muted">{t("trashItemInfo", { kind: t(it.isFolder ? "trashFolder" : "trashPhrase"), date: it.deletedAt.slice(0, 16), days: daysLeft(it.deletedAt) })}</p>
        <div className="row">
          <button className="primary" onClick={() => void onRestore([it.id])}>{t("trashRestore")}</button>
          <ConfirmButton label="trashDeleteForever" confirm="trashConfirmForever" onConfirm={() => onDelete([it.id])} t={t} />
        </div>
      </div>
    );
  }
  return (
    <div className="editor">
      <h2>{t("trashTitle")}</h2>
      <p className="muted">{t("trashHint")}</p>
      {items.length ? (
        <>
          <ul className="trash">
            {items.map((x) => (
              <li key={x.id}>
                {x.isFolder ? FolderFill : PhraseFill}
                <button className="name link-row" onClick={() => onSelect(x.id)}>{x.label || t("unnamed")}</button>
                <span className="muted">{x.deletedAt.slice(0, 16)}</span>
                <button onClick={() => void onRestore([x.id])}>{t("trashRestore")}</button>
              </li>
            ))}
          </ul>
          <div className="row">
            <ConfirmButton label="trashClear" confirm="trashConfirmClear" onConfirm={() => onDelete("all")} t={t} />
          </div>
        </>
      ) : (
        <p className="muted">{t("trashEmpty")}</p>
      )}
    </div>
  );
}

function TreeFolder({ folder, depth, ...p }: TreeProps & { folder: Folder; depth: number }) {
  const open = !p.collapsed.has(folder.id);
  const selected = p.isSel("folder", folder.id);
  const { draggable, ...attrs } = p.row({ kind: "folder", id: folder.id }, folder.id); // drag from the name: beside it = box selection
  return (
    <>
      <div
        className={["node", selected ? "selected" : "", p.dropKey === `f${folder.id}` ? "drop" : ""].join(" ")}
        style={{ paddingLeft: 6 + depth * 16 }}
        data-key={`f${folder.id}`}
        {...attrs}
      >
        <button className={open ? "chevron open" : "chevron"} aria-label={folder.name} aria-expanded={open} onClick={() => p.onToggle(folder.id)}>
          ›
        </button>
        <button className="label" style={tint(folder.color)} draggable={draggable} onClick={() => p.onSelect({ kind: "folder", id: folder.id })}>
          {FolderFill}
          <span className="name">{folder.name}</span>
        </button>
        {folder.hotkey ? <kbd>{hotkeyText(folder.hotkey)}</kbd> : null}
      </div>
      {open ? (
        <>
          {(p.tree.folders.get(folder.id) ?? []).map((f) => <TreeFolder key={f.id} folder={f} depth={depth + 1} {...p} />)}
          {(p.tree.entries.get(folder.id) ?? []).map((e) => (
            <EntryRow key={e.id} entry={e} depth={depth + 1} selected={p.isSel("entry", e.id)} onSelect={p.onSelect} attrs={p.row({ kind: "entry", id: e.id }, folder.id)} drop={dropSide(p.dropKey, e.id)} color={p.phraseColor(e)} t={p.t} />
          ))}
        </>
      ) : null}
    </>
  );
}

type EntryRowProps = { entry: Entry; depth: number; selected: boolean; onSelect: (s: Sel) => void; attrs: HTMLAttributes<HTMLDivElement>; drop?: string; color: string; t: T };

/** "drop-before" / "drop-after" while a phrase is dragged over this one (manual order). */
const dropSide = (dropKey: string | null, id: number) =>
  dropKey === `b${id}` ? "drop-before" : dropKey === `a${id}` ? "drop-after" : undefined;

function EntryRow({ entry, depth, selected, onSelect, attrs, drop, color, t }: EntryRowProps) {
  const cls = ["node", selected ? "selected" : "", entry.enabled ? "" : "disabled", drop ?? ""].join(" ");
  const { draggable, ...rest } = attrs; // drag from the name: beside it = box selection
  return (
    <div className={cls} style={{ paddingLeft: 6 + depth * 16 + 18 }} data-key={`e${entry.id}`} {...rest}>
      <button className="label" style={color ? ({ "--phrase": color } as CSSProperties) : undefined} draggable={draggable} onClick={() => onSelect({ kind: "entry", id: entry.id })}>
        {PhraseFill}
        <span className="name">{entry.name || t("unnamed")}</span>
      </button>
      {entry.trigger ? <kbd>{entry.trigger}</kbd> : entry.hotkey ? <kbd>{hotkeyText(entry.hotkey)}</kbd> : null}
    </div>
  );
}

type EditorProps = {
  draft: Entry;
  setDraft: Dispatch<SetStateAction<Entry | null>>;
  folderOptions: FolderOption[];
  folderColor: string; // css colour of the phrase's folder icon
  nameRef: RefObject<HTMLInputElement>;
  entries: Entry[];
  readOnly: boolean;
  t: T;
};

/** [label, literal macro or a locale key holding a localized example] */
const MACRO_TEMPLATES: [Key, string][] = [
  ["mCursor", "{#cursor}"],
  ["mEnter", "{#enter}"],
  ["mTab", "{#tab}"],
  ["mTomorrow", "{#date +1d}"],
  ["mWeekday", "{#date dddd}"],
  ["mLongDate", "tLongDate"],
  ["mCalc", "tCalc"],
  ["mCounter", "tCounter"],
  ["mRandom", "tRandom"],
  ["mPhrase", "tPhrase"],
  ["mOpen", "tOpen"],
  ["mWait", "{#wait 500}"],
];

const FIELD_TEMPLATES: [Key, Key][] = [
  ["fieldText", "fieldTextLabel"],
  ["fieldMultiline", "fieldMultilineLabel"],
  ["fieldChoice", "fieldChoiceLabel"],
  ["fieldCheck", "fieldCheckLabel"],
  ["fieldDate", "fieldDateLabel"],
];

function Editor({ draft, setDraft, folderOptions, folderColor, readOnly, nameRef, entries, t }: EditorProps) {
  const bodyRef = useRef<HTMLTextAreaElement>(null);
  // Other phrases with the same abbreviation / shortcut: typing it opens a menu to pick one.
  const sharing = (key: "trigger" | "hotkey") => {
    const v = draft[key].trim().toLowerCase();
    return v ? entries.filter((e) => e.id !== draft.id && e[key].toLowerCase() === v).map((e) => e.name || t("unnamed")) : [];
  };
  const sameTrigger = sharing("trigger");
  const sameHotkey = sharing("hotkey");
  const set = <K extends keyof Entry>(key: K, value: Entry[K]) => setDraft((d) => d && { ...d, [key]: value });

  function insert(token: string) {
    bodyRef.current?.focus(); // the caret is where it was
    document.execCommand("insertText", false, token); // keeps Ctrl+Z and fires onChange
  }

  return (
    <form className="editor" onSubmit={(e) => e.preventDefault()}>
      <fieldset className="contents" disabled={readOnly}>
      <label className="field">
        <span>{t("name")}</span>
        <input ref={nameRef} value={draft.name} onChange={(e) => set("name", e.target.value)} />
      </label>
      <label className="field grow">
        <span>{t("body")}</span>
        <textarea
          ref={bodyRef}
          spellCheck
          value={draft.body}
          onChange={(e) => set("body", e.target.value)}
          onKeyDown={(e) => {
            // Tab writes a tab (= next field when the phrase is inserted); Shift+Tab still leaves the box
            if (e.key !== "Tab" || e.shiftKey || e.ctrlKey || e.altKey || e.metaKey) return;
            e.preventDefault();
            document.execCommand("insertText", false, "\t"); // keeps Ctrl+Z and fires onChange
          }}
        />
      </label>
      <div className="macros">
        <span className="muted">{t("insertMacro")}</span>
        <button type="button" onClick={() => insert("{#date}")}>{t("macroDate")}</button>
        <button type="button" onClick={() => insert("{#time}")}>{t("macroTime")}</button>
        <select
          aria-label={t("macroField")}
          value=""
          onChange={(e) => {
            if (e.target.value) insert(`{#input ${t(e.target.value as Key)}}`);
          }}
        >
          <option value="">{t("macroField")}</option>
          {FIELD_TEMPLATES.map(([label, template]) => <option key={label} value={template}>{t(label)}</option>)}
        </select>
        <select
          aria-label={t("macroMore")}
          value=""
          onChange={(e) => {
            const v = e.target.value;
            if (v) insert(v.startsWith("{") ? v : t(v as Key));
          }}
        >
          <option value="">{t("macroMore")}</option>
          {MACRO_TEMPLATES.map(([label, template]) => <option key={label} value={template}>{t(label)}</option>)}
        </select>
      </div>
      <div className="row">
        <label className="field">
          <span>{t("trigger")}</span>
          <input value={draft.trigger} placeholder={t("triggerHint")} title={isMac ? t("triggerMacTip") : undefined} spellCheck={false} data-noexpand onChange={(e) => set("trigger", e.target.value)} />
        </label>
        <label className="field">
          <span>{t("hotkey")}</span>
          <HotkeyInput value={draft.hotkey} placeholder={t("hotkeyHint")} onChange={(v) => set("hotkey", v)} />
        </label>
      </div>
      {sameTrigger.length || sameHotkey.length ? (
        <p className="muted shared-note" title={t("sharedTip")}>
          {sameTrigger.length ? t("sharedTrigger", { names: sameTrigger.join(", ") }) : null}
          {sameTrigger.length && sameHotkey.length ? <br /> : null}
          {sameHotkey.length ? t("sharedHotkey", { names: sameHotkey.join(", ") }) : null}
        </p>
      ) : null}
      <div className="row checks">
        <label className="check">
          <input type="checkbox" checked={draft.caseSensitive} onChange={(e) => set("caseSensitive", e.target.checked)} />
          {t("caseSensitive")}
        </label>
        <label className="check">
          <input type="checkbox" checked={draft.enabled} onChange={(e) => set("enabled", e.target.checked)} />
          {t("enabled")}
        </label>
        <span className="spacer" />
        {readOnly ? <span className="muted">{t("readOnly")}</span> : null}
      </div>
      <div className="row top">
        <label className="field">
          <span>{t("folder")}</span>
          <select value={draft.folderId ?? ""} onChange={(e) => set("folderId", e.target.value ? Number(e.target.value) : null)}>
            <option value="">{t("noFolder")}</option>
            {folderOptions.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
          </select>
        </label>
        <div className="field">
          <span>{t("phraseColor")}</span>
          <label className="check">
            <input type="checkbox" checked={draft.color === "folder"} onChange={(e) => set("color", e.target.checked ? "folder" : "")} />
            {t("phraseColorFolder")}
            <span className="dot" style={{ background: folderColor }} />
          </label>
          {draft.color === "folder" ? null : (
            <ColorPicker value={draft.color} special={[["", "var(--phrase-color)", t("phraseColorDefault")]]} onChange={(c) => set("color", c)} t={t} />
          )}
        </div>
      </div>
      </fieldset>
    </form>
  );
}
