import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, type KeyboardEvent } from "react";
import { api } from "./api";
import { isMac } from "./i18n";

const MODIFIER_CODES = new Set(["ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight"]);

/** "KeyK" -> "K", "Digit1" -> "1", "F5" -> "F5", "Space" -> "Space". */
function keyName(code: string) {
  if (code.startsWith("Key")) return code.slice(3);
  if (code.startsWith("Digit")) return code.slice(5);
  return code;
}

/** As the keyboard calls the keys. */
export const hotkeyText = (hotkey: string) => hotkey.replace("Super", isMac ? "Cmd" : "Win");

/** Ctrl+Z, and Ctrl+Y or Ctrl+Shift+Z; with Cmd on a Mac. */
export function undoKey(e: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }): "undo" | "redo" | null {
  if (e.altKey || (isMac ? !e.metaKey || e.ctrlKey : !e.ctrlKey || e.metaKey)) return null;
  const k = e.key.toLowerCase();
  return k === "z" ? (e.shiftKey ? "redo" : "undo") : k === "y" && !e.shiftKey && !isMac ? "redo" : null;
}

function shortcutFrom(e: KeyboardEvent): string | null {
  if (!e.code || e.code === "Unidentified" || MODIFIER_CODES.has(e.code)) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
  const key = keyName(e.code);
  // Without modifiers only function keys and Print Screen make sense as global shortcuts.
  if (!mods.length && !/^(F\d{1,2}|PrintScreen)$/.test(key)) return null;
  return [...mods, key].join("+");
}

/** Click, then press the key combination. Backspace/Delete clears it. `onError`: a shortcut of the Settings is already taken.
 *  `leave`: the field is left once the keys are released, because the shortcuts work only then. Not in the library: there
 *  the next Backspace, meant for the field, would delete the phrase. */
export function HotkeyInput({ value, onChange, onError, leave, placeholder, id }: {
  value: string;
  onChange: (v: string) => void;
  onError?: (e: unknown) => void;
  leave?: boolean;
  placeholder: string;
  id?: string;
}) {
  const recorded = useRef(false);
  const input = useRef<HTMLInputElement>(null);
  const record = (shortcut: string) => {
    recorded.current = true;
    onChange(shortcut);
  };
  const latest = useRef(record);
  latest.current = record;
  // Win + a letter, Fn and all the Mac's combinations never get here as keys: the keyboard listener says what was pressed
  useEffect(() => {
    const un = listen<string>("combo", (ev) => {
      if (document.activeElement === input.current) latest.current(ev.payload);
    });
    return () => void un.then((f) => f());
  }, []);
  return (
    <input
      ref={input}
      id={id}
      className="hotkey"
      readOnly
      data-noexpand
      value={hotkeyText(value)}
      // global shortcuts would swallow the combination: switch them off while recording
      onFocus={() => {
        recorded.current = false;
        void api.setRecordingHotkey(true).catch(() => {});
      }}
      onBlur={() => void api.setRecordingHotkey(false).catch((e) => onError?.(e))}
      placeholder={placeholder}
      onKeyDown={(e) => {
        if (e.key === "Tab" || undoKey(e)) return;
        e.preventDefault();
        if (!e.ctrlKey && !e.altKey && (e.key === "Backspace" || e.key === "Delete")) return record("");
        const s = shortcutFrom(e);
        if (s) record(s);
      }}
      onKeyUp={(e) => {
        // Windows tells only when Print Screen is released
        const s = e.code === "PrintScreen" && shortcutFrom(e);
        if (s) record(s);
        if (leave && recorded.current && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) e.currentTarget.blur();
      }}
    />
  );
}
