import type { KeyboardEvent } from "react";
import { api } from "./api";
import { isMac } from "./i18n";

const MODIFIER_CODES = new Set(["ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight"]);

/** "KeyK" -> "K", "Digit1" -> "1", "F5" -> "F5", "Space" -> "Space". */
function keyName(code: string) {
  if (code.startsWith("Key")) return code.slice(3);
  if (code.startsWith("Digit")) return code.slice(5);
  return code;
}

function shortcutFrom(e: KeyboardEvent): string | null {
  if (MODIFIER_CODES.has(e.code)) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
  const key = keyName(e.code);
  // Without modifiers only function keys and Print Screen make sense as global shortcuts.
  if (!mods.length && !/^(F\d{1,2}|PrintScreen)$/.test(key)) return null;
  return [...mods, key].join("+");
}

/** Click, then press the key combination. Backspace/Delete clears it. `onError`: a shortcut of the Settings is already taken. */
export function HotkeyInput({ value, onChange, onError, placeholder, id }: {
  value: string;
  onChange: (v: string) => void;
  onError?: (e: unknown) => void;
  placeholder: string;
  id?: string;
}) {
  return (
    <input
      id={id}
      className="hotkey"
      readOnly
      data-noexpand
      value={isMac ? value.replace("Super", "Cmd") : value}
      // global shortcuts would swallow the combination: switch them off while recording
      onFocus={() => void api.setRecordingHotkey(true).catch(() => {})}
      onBlur={() => void api.setRecordingHotkey(false).catch((e) => onError?.(e))}
      placeholder={placeholder}
      onKeyDown={(e) => {
        if (e.key === "Tab") return;
        e.preventDefault();
        if (!e.ctrlKey && !e.altKey && (e.key === "Backspace" || e.key === "Delete")) return onChange("");
        const s = shortcutFrom(e);
        if (s) onChange(s);
      }}
      onKeyUp={(e) => {
        // Windows tells only when Print Screen is released
        const s = e.code === "PrintScreen" && shortcutFrom(e);
        if (s) onChange(s);
      }}
    />
  );
}
