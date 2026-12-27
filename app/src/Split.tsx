import { useLayoutEffect, useRef, useState } from "react";
import { api, type OpenWindow } from "./api";
import { isMac, type T } from "./i18n";
import { WindowIcon } from "./icons";

// not all in columns; the arrangement used last, for three windows and for four
const lastStacked: Record<number, boolean> = { 3: false, 4: true };

/** The open windows: the user picks 2 to 4, in the order they will have on the screen. */
export function Split({ t, windows }: { t: T; windows: OpenWindow[] }) {
  const enough = windows.length > 1;
  const [picks, setPicks] = useState(enough ? [0, 1] : []); // the last two used
  const [index, setIndex] = useState(0);
  const [stackedOf, setStackedOf] = useState({ ...lastStacked });
  const [error, setError] = useState("");
  const rootRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLUListElement>(null);

  // drawn while hidden: Rust shows the window at the size of its content
  useLayoutEffect(() => {
    void api.splitReveal(Math.ceil(rootRef.current?.getBoundingClientRect().height ?? 400)).then(() => rootRef.current?.focus());
  }, []);

  const choice = picks.length > 2; // two windows have one arrangement
  const stacked = choice && stackedOf[picks.length];
  const name = (w: OpenWindow) => w.app || w.title;
  function toggle(i: number) {
    if (!windows[i]) return;
    setError("");
    setIndex(i);
    setPicks((p) => (p.includes(i) ? p.filter((x) => x !== i) : p.length < 4 ? [...p, i] : p));
  }
  function move(delta: number) {
    const next = Math.max(0, Math.min(windows.length - 1, index + delta));
    setIndex(next);
    listRef.current?.children[next]?.scrollIntoView({ block: "nearest" });
  }
  function arrange(asStacked: boolean) {
    lastStacked[picks.length] = asStacked;
    setStackedOf({ ...lastStacked });
  }
  async function go() {
    if (picks.length < 2) return;
    const refused = await api.splitApply(picks, stacked);
    const names = refused.map((i) => windows[i]).map((w) => `«${name(w)}»`).join(", ");
    if (names) setError(t(isMac ? "splitRefused" : "splitRefusedAdmin", { names }));
  }

  return (
    <div
      className="popup chooser split"
      ref={rootRef}
      tabIndex={-1}
      onMouseDown={(e) => e.preventDefault()} // the keys stay here, whatever is clicked
      onKeyDown={(e) => {
        // by position: Option may still be held from the shortcut, and types other characters
        const digit = /^(?:Digit|Numpad)([1-9])$/.exec(e.code);
        if (digit) toggle(Number(digit[1]) - 1);
        else if (e.key === "ArrowDown") move(1);
        else if (e.key === "ArrowUp") move(-1);
        else if (e.code === "Space") toggle(index);
        else if (e.key === "Tab") choice && arrange(!stacked);
        else if (e.key === "Enter") void go();
        else if (e.key === "Escape") void api.popupHide();
        else return;
        e.preventDefault();
      }}
    >
      <div className="chooser-title">{t("splitTitle")}</div>
      {enough ? (
        <ul className="popup-list" ref={listRef} role="listbox" aria-multiselectable aria-label={t("splitTitle")}>
          {windows.map((w, i) => {
            const place = picks.indexOf(i) + 1;
            return (
              <li key={i} role="option" aria-selected={place > 0} className={i === index ? "active" : undefined} onMouseMove={() => i !== index && setIndex(i)} onClick={() => toggle(i)}>
                <div className="popup-row">
                  <span className={place ? "split-place on" : "split-place"}>{place ? `${place}°` : ""}</span>
                  <span className="chooser-num">{i < 9 ? i + 1 : ""}</span>
                  {w.icon ? <img className="split-icon" src={w.icon} alt="" /> : WindowIcon}
                  <span className="popup-name">{name(w)}</span>
                  {w.app && w.title && w.title !== w.app ? <span className="split-window">{w.title}</span> : null}
                </div>
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="split-few">{t("splitFew")}</p>
      )}
      {enough ? (
        <div className="split-layouts">
          {error ? (
            <p className="split-error" role="alert">{error}</p>
          ) : choice ? (
            [false, true].map((b) => (
              <button key={String(b)} type="button" tabIndex={-1} title={t(!b ? "splitColumns" : picks.length === 3 ? "splitBig" : "splitGrid")} aria-pressed={b === stacked} className={b === stacked ? "on" : undefined} onClick={() => arrange(b)}>
                <Screen stacked={b} pictures={picks.map((i) => windows[i].icon)} />
              </button>
            ))
          ) : (
            <Screen stacked={false} pictures={[0, 1].map((n) => windows[picks[n]]?.icon)} empty={picks.length} />
          )}
        </div>
      ) : null}
      <footer className="popup-hint">
        <span>{enough ? t(choice ? "splitKeysLayout" : "splitKeys") : "Esc"}</span>
        {enough ? (
          <button type="button" tabIndex={-1} disabled={picks.length < 2} onClick={() => void go()}>{t("splitGo")}</button>
        ) : null}
      </footer>
    </div>
  );
}

/** A small screen with the windows as they will be; from the one number `empty` on nothing is picked yet. */
function Screen({ stacked, pictures, empty = 9 }: { stacked: boolean; pictures: (string | undefined)[]; empty?: number }) {
  return (
    <span className={!stacked ? "split-screen" : pictures.length === 3 ? "split-screen big" : "split-screen grid"}>
      {pictures.map((src, i) => (
        <span key={i} className={i < empty ? "on" : undefined}>
          {i >= empty ? null : src ? <img src={src} alt="" /> : i + 1}
        </span>
      ))}
    </span>
  );
}
