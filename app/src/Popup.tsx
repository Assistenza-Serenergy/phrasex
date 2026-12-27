import { useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { api, type Clip, type Entry, type Folder, type Lang, type OpenWindow, type Settings } from "./api";
import { resolveLang, translator } from "./i18n";
import { PhraseFill } from "./icons";
import { Split } from "./Split";
import { applyTheme } from "./theme";

type Item = Entry & { folder: string };
/** phrases/clips = search popup; choose = several phrases share what was typed, pick one; split = windows side by side. */
type Mode = "phrases" | "clips" | "choose" | "split";

/** Position of each phrase as shown in the library: folder by folder (subfolders first), top-level phrases last. */
function treeOrder(folders: Folder[], entries: Entry[]) {
  const pos = new Map<number, number>();
  const walk = (parent: number | null) => {
    for (const f of folders.filter((x) => x.parentId === parent)) {
      walk(f.id);
      for (const e of entries) if (e.folderId === f.id) pos.set(e.id, pos.size);
    }
  };
  walk(null);
  for (const e of entries) if (e.folderId === null || !pos.has(e.id)) pos.set(e.id, pos.size);
  return pos;
}

/** Lower score = better match. */
function score(e: Item, q: string): number {
  const name = e.name.toLowerCase();
  const trig = e.trigger.toLowerCase();
  if (trig === q) return 0;
  if (trig.startsWith(q)) return 1;
  if (name.startsWith(q)) return 2;
  if (name.includes(q) || trig.includes(q)) return 3;
  if (e.body.toLowerCase().includes(q) || e.folder.toLowerCase().includes(q)) return 4;
  return 99;
}

/** Search-and-insert window opened by the global shortcuts: phrases or clipboard history. */
export function Popup() {
  const [lang, setLang] = useState<Lang>("it");
  const t = useMemo(() => translator(lang), [lang]);
  const [mode, setMode] = useState<Mode>("phrases");
  const [items, setItems] = useState<Item[]>([]);
  const [clips, setClips] = useState<Clip[]>([]);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [chooseIds, setChooseIds] = useState<number[]>([]);
  const [open, setOpen] = useState<{ windows: OpenWindow[]; time: number }>({ windows: [], time: 0 });
  const rootRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const itemsRef = useRef<Item[]>([]); // latest library, readable inside show()

  /** Called while the window is still hidden: draw at once from what is already loaded, then refresh. */
  async function show(next: Mode, ids: number[]) {
    flushSync(() => {
      setMode(next);
      setQuery("");
      setIndex(0);
      setChooseIds(ids);
    });
    if (next === "clips") void api.clips().then(setClips);
    const fresh = refresh();
    if (next !== "choose") return void fresh;
    if (!ids.every((id) => itemsRef.current.some((e) => e.id === id))) await fresh; // a phrase new since the last load
    // the chooser is as tall as its content: Rust shows it at that size
    await api.choiceReveal(Math.ceil(rootRef.current?.getBoundingClientRect().height ?? 330));
    rootRef.current?.focus();
  }

  async function refresh() {
    const [lib, settings] = await Promise.all([api.library(), api.settings()]);
    const byId = new Map(lib.folders.map((f) => [f.id, f]));
    const path = (id: number | null): string => {
      const f = id === null ? undefined : byId.get(id);
      return f ? [path(f.parentId), f.name].filter(Boolean).join(" › ") : "";
    };
    // When nothing is typed, the order chosen in Settings; menus follow the same order.
    const tree = treeOrder(lib.folders, lib.entries);
    const order: Record<Settings["popupSort"], (a: Entry, b: Entry) => number> = {
      uses: (a, b) => b.uses - a.uses,
      name: (a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
      tree: (a, b) => tree.get(a.id)! - tree.get(b.id)!,
    };
    itemsRef.current = lib.entries
      .filter((e) => e.enabled)
      .map((e) => ({ ...e, folder: path(e.folderId) }))
      .toSorted(order[settings.popupSort] ?? order.uses);
    flushSync(() => {
      setItems(itemsRef.current);
      setLang(resolveLang(settings.lang));
    });
    applyTheme(settings.theme);
  }

  useEffect(() => {
    void refresh();
    const unShow = listen<{ mode: Mode; ids: number[]; windows?: OpenWindow[] }>("popup-show", ({ payload }) => {
      if (payload.mode === "split") {
        void refresh(); // language and theme for the next time
        setMode("split");
        return setOpen((o) => ({ windows: payload.windows ?? [], time: o.time + 1 }));
      }
      void show(payload.mode === "clips" || payload.mode === "choose" ? payload.mode : "phrases", payload.ids ?? []);
    });
    const unFocus = getCurrentWebviewWindow().onFocusChanged(({ payload: focused }) => {
      if (!focused) void api.popupHide();
      else document.querySelector<HTMLElement>(".chooser, .popup-search")?.focus(); // drawn while hidden: take the keys now
    });
    return () => {
      void unShow.then((f) => f());
      void unFocus.then((f) => f());
    };
  }, []);

  const phraseResults = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    return items
      .map((e) => ({ e, s: score(e, q) }))
      .filter((x) => x.s < 99)
      .sort((a, b) => a.s - b.s || b.e.uses - a.e.uses)
      .map((x) => x.e);
  }, [items, query]);

  const clipResults = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? clips.filter((c) => c.text.toLowerCase().includes(q)) : clips;
  }, [clips, query]);

  // the chooser and the search view are different elements: focus the right one after it renders
  useEffect(() => (mode === "choose" ? rootRef.current : mode === "split" ? null : inputRef.current)?.focus(), [mode, chooseIds]);

  const chosen = useMemo(() => items.filter((e) => chooseIds.includes(e.id)), [chooseIds, items]); // in the items' order
  const count = mode === "phrases" ? phraseResults.length : mode === "clips" ? clipResults.length : chosen.length;
  const current = Math.min(index, Math.max(count - 1, 0));

  function move(delta: number) {
    const next = Math.max(0, Math.min(count - 1, current + delta));
    setIndex(next);
    listRef.current?.children[next]?.scrollIntoView({ block: "nearest" });
  }

  function choose(i: number) {
    if (mode === "choose" && chosen[i]) void api.choicePick(chosen[i].id);
    if (mode === "phrases" && phraseResults[i]) void api.popupInsert(phraseResults[i].id);
    if (mode === "clips" && clipResults[i]) void api.clipInsert(clipResults[i].id);
  }

  function switchMode(next: Mode) {
    if (next === "clips") void api.clips().then(setClips);
    setMode(next);
    setIndex(0);
    inputRef.current?.focus();
  }

  async function deleteClip(id: number) {
    await api.clipDelete(id);
    setClips((c) => c.filter((x) => x.id !== id));
  }

  if (mode === "split") return <Split key={open.time} t={t} windows={open.windows} />; // a new one each time it opens

  if (mode === "choose") {
    const sel = chosen[current];
    return (
      <div
        className="popup chooser"
        ref={rootRef}
        tabIndex={-1}
        onKeyDown={(e) => {
          const digit = Number(e.key);
          if (e.key === "ArrowDown") move(1);
          else if (e.key === "ArrowUp") move(-1);
          else if (e.key === "Enter" || e.key === "Tab") choose(current);
          else if (e.key === "Escape") void api.choicePick(null);
          else if (digit >= 1 && digit <= 9) choose(digit - 1);
          else return;
          e.preventDefault();
        }}
      >
        <div className="chooser-title">{t("chooseTitle")}</div>
        <ul className="popup-list" ref={listRef} role="listbox" aria-label={t("chooseTitle")}>
          {chosen.map((e, i) => (
            <li key={e.id} role="option" aria-selected={i === current} className={i === current ? "active" : undefined} onMouseMove={() => i !== current && setIndex(i)} onClick={() => choose(i)}>
              <div className="popup-row">
                <span className="chooser-num">{i < 9 ? i + 1 : ""}</span>
                <span className="popup-name">{e.name || t("unnamed")}</span>
                {e.trigger ? <kbd>{e.trigger}</kbd> : null}
              </div>
            </li>
          ))}
        </ul>
        {sel ? (
          <div className="chooser-preview">
            <div className="chooser-path">{sel.folder || t("noFolderPath")}</div>
            {/* every phrase stacked in one cell, only the selected one visible: the box keeps the height of the longest */}
            <div className="chooser-bodies">
              {chosen.map((e) => (
                <div key={e.id} className="chooser-body" style={e === sel ? undefined : { visibility: "hidden" }}>{e.body}</div>
              ))}
            </div>
          </div>
        ) : null}
        <footer className="popup-hint"><span>{t("chooseHint")}</span></footer>
      </div>
    );
  }

  return (
    <div
      className="popup"
      onKeyDown={(e) => {
        if (e.key === "ArrowDown") (e.preventDefault(), move(1));
        else if (e.key === "ArrowUp") (e.preventDefault(), move(-1));
        else if (e.key === "Enter") choose(current);
        else if (e.key === "Tab") (e.preventDefault(), switchMode(mode === "phrases" ? "clips" : "phrases"));
        else if (e.key === "Escape") void api.popupHide();
      }}
    >
      <div className="popup-tabs" role="tablist">
        <button role="tab" aria-selected={mode === "phrases"} className={mode === "phrases" ? "on" : undefined} onClick={() => switchMode("phrases")}>
          {t("tabPhrases")}
        </button>
        <button role="tab" aria-selected={mode === "clips"} className={mode === "clips" ? "on" : undefined} onClick={() => switchMode("clips")}>
          {t("tabClips")}
        </button>
      </div>
      <input
        ref={inputRef}
        className="popup-search"
        value={query}
        placeholder={t("popupPlaceholder")}
        aria-label={t("popupPlaceholder")}
        autoFocus
        onChange={(e) => {
          setQuery(e.target.value);
          setIndex(0);
        }}
      />
      <ul className="popup-list" ref={listRef} role="listbox">
        {mode === "phrases"
          ? phraseResults.map((e, i) => (
              <li key={e.id} role="option" aria-selected={i === current} className={i === current ? "active" : undefined} onMouseMove={() => i !== current && setIndex(i)} onClick={() => choose(i)}>
                <div className="popup-row">
                  {PhraseFill}
                  <span className="popup-name">{e.name || t("unnamed")}</span>
                  {e.trigger ? <kbd>{e.trigger}</kbd> : null}
                </div>
                <div className="popup-preview">
                  {e.folder ? <span className="popup-folder">{e.folder} · </span> : null}
                  {e.body.split("\n")[0]}
                </div>
              </li>
            ))
          : clipResults.map((c, i) => (
              <li key={c.id} role="option" aria-selected={i === current} className={i === current ? "active" : undefined} onMouseMove={() => i !== current && setIndex(i)} onClick={() => choose(i)}>
                {c.image ? <img className="clip-img" src={c.image} alt="" /> : <div className="clip-text">{c.text}</div>}
                <div className="clip-actions">
                  {c.image ? null : <button type="button" onClick={(ev) => (ev.stopPropagation(), void api.clipToPhrase(c.id))}>{t("clipToPhrase")}</button>}
                  <button type="button" onClick={(ev) => (ev.stopPropagation(), void deleteClip(c.id))}>{t("clipDelete")}</button>
                </div>
              </li>
            ))}
        {count ? null : <li className="popup-empty">{mode === "clips" && !query ? t("clipEmpty") : t("noResults")}</li>}
      </ul>
      <footer className="popup-hint">
        <span>{mode === "clips" ? t("clipHint") : t("popupHint")}</span>
        {mode === "clips" && clips.length ? (
          <button type="button" onClick={() => void api.clipClear().then(() => setClips([]))}>{t("clipClear")}</button>
        ) : null}
      </footer>
    </div>
  );
}
