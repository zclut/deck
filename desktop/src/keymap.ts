// Keyboard shortcuts as a table: action id → default keys → handler. The
// user's overrides (from the settings page, saved in desktop.json) replace
// an action's default keys. A key is written like "cmd+shift+p"; modifiers
// in the order cmd, ctrl, alt, shift (`normalize` puts them so).

export interface Action {
  id: string;
  /// What the settings page shows.
  label: string;
  /// Group in the settings page ("Tabs", "Paneles"…).
  group: string;
  /// Default keys ([] = no shortcut by default).
  keys: string[];
  run: () => void;
  /// Only fire when this says so (the action stays listed anyway).
  when?: () => boolean;
}

const actions = new Map<string, Action>();
let overrides: Record<string, string[]> = {};

export function registerAction(a: Action) {
  actions.set(a.id, a);
}

export function allActions(): Action[] {
  return [...actions.values()];
}

export function getAction(id: string): Action | undefined {
  return actions.get(id);
}

export function setOverrides(o: Record<string, string[]> | undefined) {
  overrides = { ...(o ?? {}) };
}

export function getOverrides(): Record<string, string[]> {
  return { ...overrides };
}

/// The keys an action answers to now.
export function keysFor(id: string): string[] {
  return (overrides[id] ?? actions.get(id)?.keys ?? []).map(normalize);
}

export function isDefault(id: string): boolean {
  return !(id in overrides);
}

/// Actions that share `key` (more than one: a conflict).
export function actionsFor(key: string): Action[] {
  return allActions().filter((a) => keysFor(a.id).includes(key));
}

const MODS = ["cmd", "ctrl", "alt", "shift"] as const;

/// `key` with its modifiers in the canonical order ("shift+cmd+p" → "cmd+shift+p").
export function normalize(key: string): string {
  const parts = key.toLowerCase().split("+");
  const k = parts.pop() ?? "";
  return [...MODS.filter((m) => parts.includes(m)), k].join("+");
}

/// The key part of an event: layout letters and digits by their physical
/// key (⌥ changes e.key on macOS), the rest by what they type.
function baseKey(e: KeyboardEvent): string | null {
  if (["Meta", "Control", "Alt", "Shift", "CapsLock", "Fn"].includes(e.key)) return null;
  if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3).toLowerCase();
  if (/^Digit[0-9]$/.test(e.code)) return e.code.slice(5);
  const named: Record<string, string> = {
    " ": "space", ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right",
    Escape: "escape", Enter: "enter", Tab: "tab", Backspace: "backspace", Delete: "delete",
    "{": "[", "}": "]", "|": "\\", "<": ",", ">": ".", "?": "/", ":": ";", '"': "'", "+": "=", _: "-",
  };
  if (e.key in named) return named[e.key];
  if (/^F\d{1,2}$/.test(e.key)) return e.key.toLowerCase();
  return e.key.toLowerCase();
}

/// "cmd+shift+p" for an event, or null for a bare modifier.
export function comboOf(e: KeyboardEvent): string | null {
  const k = baseKey(e);
  if (!k) return null;
  const on = { ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, cmd: e.metaKey };
  return [...MODS.filter((m) => on[m]), k].join("+");
}

/// Only keys with ⌘, ⌃ or ⌥ (or F1…F12) can be shortcuts: plain keys and
/// ⇧+key are typing.
export function isBindable(key: string): boolean {
  const parts = key.split("+");
  const k = parts[parts.length - 1];
  return parts.some((m) => m === "cmd" || m === "ctrl" || m === "alt") || /^f\d{1,2}$/.test(k);
}

const SYM: Record<string, string> = { ctrl: "⌃", alt: "⌥", shift: "⇧", cmd: "⌘" };
const KEYSYM: Record<string, string> = {
  up: "↑", down: "↓", left: "←", right: "→", enter: "⏎", escape: "⎋", tab: "⇥", backspace: "⌫", delete: "⌦", space: "␣",
};

/// "⇧⌘P", the way macOS menus write it.
export function formatCombo(key: string): string {
  const parts = key.split("+");
  // "cmd++" would split badly; keys never contain "+" (it's "=").
  const k = parts.pop() ?? "";
  const mods = ["ctrl", "alt", "shift", "cmd"].filter((m) => parts.includes(m));
  return mods.map((m) => SYM[m]).join("") + (KEYSYM[k] ?? k.toUpperCase());
}

/// Whether a key event would fire some action (the terminal lets those
/// through to the app).
export function matches(e: KeyboardEvent): boolean {
  const c = comboOf(e);
  if (!c || !isBindable(c)) return false;
  return allActions().some((a) => keysFor(a.id).includes(c) && (!a.when || a.when()));
}

/// Run the action bound to `e`, if any. True when one ran.
export function handleKey(e: KeyboardEvent): boolean {
  if (e.defaultPrevented) return false;
  const c = comboOf(e);
  if (!c || !isBindable(c)) return false;
  for (const a of actions.values()) {
    if (!keysFor(a.id).includes(c)) continue;
    if (a.when && !a.when()) continue;
    e.preventDefault();
    a.run();
    return true;
  }
  return false;
}
