// The settings page ("Ajustes", ⌘,): a page in the main area, like VS
// Code's settings editor, made of sections. Each section owns a key of
// desktop.json (through `getSetting`/`setSetting`); new ones come from
// `registerSettingsSection`.

import { invoke } from "@tauri-apps/api/core";
import {
  actionsFor, allActions, comboOf, formatCombo, getOverrides, isBindable, isDefault, keysFor, setOverrides,
} from "./keymap";

// ── store (desktop.json) ────────────────────────────────────────────────

let store: Record<string, unknown> = {};
const listeners: ((key: string) => void)[] = [];

export async function loadSettings() {
  try {
    store = (await invoke<Record<string, unknown>>("get_settings")) ?? {};
  } catch {
    store = {};
  }
  setOverrides(store.keybindings as Record<string, string[]> | undefined);
}

export function getSetting<T>(key: string): T | undefined {
  return store[key] as T | undefined;
}

export async function setSetting(key: string, value: unknown) {
  if (value === undefined) delete store[key];
  else store[key] = value;
  listeners.forEach((f) => f(key));
  await invoke("set_settings", { settings: store });
}

export function onSettingChange(f: (key: string) => void) {
  listeners.push(f);
}

// ── page ────────────────────────────────────────────────────────────────

export interface SettingsSection {
  id: string;
  title: string;
  /// Fill `host` (called every time the section is shown). `filter` is the
  /// search box's text, lower case.
  render: (host: HTMLElement, filter: string) => void;
}

const sections: SettingsSection[] = [];
let current = "";
let filter = "";

export function registerSettingsSection(s: SettingsSection) {
  const i = sections.findIndex((x) => x.id === s.id);
  if (i >= 0) sections[i] = s;
  else sections.push(s);
}

const h = (tag: string, cls = "", text = "") => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
};

/// Draw the settings page into `host` (the main area), on `section` if given.
export function renderSettings(host: HTMLElement, section?: string) {
  if (section) current = section;
  if (!sections.some((s) => s.id === current)) current = sections[0]?.id ?? "";
  host.replaceChildren();
  const page = h("div", "settings");
  const head = h("div", "settings-head");
  const search = h("input") as HTMLInputElement;
  search.placeholder = "Buscar ajustes";
  search.spellcheck = false;
  search.value = filter;
  head.append(h("h1", "", "Ajustes"), search);
  const body = h("div", "settings-body");
  const nav = h("nav", "settings-nav");
  const content = h("div", "settings-content");
  const draw = () => {
    nav.replaceChildren();
    for (const s of sections) {
      const b = h("button", s.id === current ? "on" : "", s.title);
      b.onclick = () => {
        current = s.id;
        draw();
      };
      nav.append(b);
    }
    content.replaceChildren();
    const s = sections.find((x) => x.id === current);
    if (s) {
      content.append(h("h2", "", s.title));
      const box = h("div", "settings-section");
      content.append(box);
      s.render(box, filter.toLowerCase());
    }
  };
  search.oninput = () => {
    filter = search.value;
    draw();
  };
  body.append(nav, content);
  page.append(head, body);
  host.append(page);
  draw();
}

// ── keyboard shortcuts section ──────────────────────────────────────────

async function saveKeys() {
  await setSetting("keybindings", Object.keys(getOverrides()).length ? getOverrides() : undefined);
}

function setKeys(id: string, keys: string[] | null) {
  const o = getOverrides();
  if (keys === null) delete o[id];
  else o[id] = keys;
  setOverrides(o);
  return saveKeys();
}

/// Wait for a key combination; resolves null on Escape / click outside.
function recordCombo(into: HTMLElement): Promise<string | null> {
  return new Promise((resolve) => {
    into.classList.add("recording");
    into.textContent = "Pulsa la combinación… (⎋ cancela)";
    const done = (v: string | null) => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("mousedown", click, true);
      into.classList.remove("recording");
      resolve(v);
    };
    const key = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) return done(null);
      const c = comboOf(e);
      if (c && isBindable(c)) done(c);
      else if (c) into.textContent = "Usa ⌘, ⌃ o ⌥ (o una tecla F)…";
    };
    const click = (e: MouseEvent) => {
      if (!into.contains(e.target as Node)) done(null);
    };
    window.addEventListener("keydown", key, true);
    window.addEventListener("mousedown", click, true);
  });
}

function renderShortcuts(host: HTMLElement, filter: string) {
  host.append(h("p", "muted", "Haz clic en un atajo para grabar otro. Los cambios se guardan en desktop.json."));
  const table = h("div", "keys");
  const groups = new Map<string, ReturnType<typeof allActions>>();
  for (const a of allActions()) {
    const text = `${a.label} ${a.group} ${a.id} ${keysFor(a.id).map(formatCombo).join(" ")}`.toLowerCase();
    if (filter && !text.includes(filter)) continue;
    groups.set(a.group, [...(groups.get(a.group) ?? []), a]);
  }
  const redraw = () => {
    host.replaceChildren();
    renderShortcuts(host, filter);
  };
  for (const [group, list] of groups) {
    table.append(h("div", "keys-group", group));
    for (const a of list) {
      const row = h("div", "keys-row" + (isDefault(a.id) ? "" : " changed"));
      const label = h("div", "keys-label");
      label.append(h("span", "", a.label), h("span", "keys-id", a.id));
      const cell = h("div", "keys-cell");
      const keys = keysFor(a.id);
      const conflicts = new Set<string>();
      for (const k of keys) {
        const others = actionsFor(k).filter((x) => x.id !== a.id);
        const chip = h("span", "kbd" + (others.length ? " conflict" : ""), formatCombo(k));
        if (others.length) {
          chip.title = `También lo usa: ${others.map((x) => x.label).join(", ")}`;
          others.forEach((x) => conflicts.add(x.label));
        }
        const x = h("span", "kbd-x", "✕");
        x.title = "Quitar este atajo";
        x.onclick = (e) => {
          e.stopPropagation();
          setKeys(a.id, keys.filter((y) => y !== k)).then(redraw);
        };
        chip.append(x);
        cell.append(chip);
      }
      if (!keys.length) cell.append(h("span", "muted", "—"));
      const rec = h("button", "keys-rec", "+");
      rec.title = "Grabar un atajo nuevo";
      const record = async (replace: boolean) => {
        const c = await recordCombo(rec);
        rec.textContent = "+";
        if (!c) return;
        const next = replace ? [c] : [...keys.filter((y) => y !== c), c];
        await setKeys(a.id, next);
        redraw();
      };
      rec.onclick = (e) => {
        e.stopPropagation();
        record(false);
      };
      cell.onclick = () => record(true);
      cell.title = "Clic para grabar un atajo (sustituye los actuales)";
      cell.append(rec);
      const tail = h("div", "keys-tail");
      if (conflicts.size) {
        const warn = h("span", "keys-warn", `Conflicto con ${[...conflicts].join(", ")}`);
        warn.title = warn.textContent ?? "";
        tail.append(warn);
      }
      if (!isDefault(a.id)) {
        const reset = h("button", "", "Restablecer");
        reset.title = `Por defecto: ${a.keys.map(formatCombo).join(", ") || "ninguno"}`;
        reset.onclick = () => setKeys(a.id, null).then(redraw);
        tail.append(reset);
      }
      row.append(label, cell, tail);
      table.append(row);
    }
  }
  if (!groups.size) table.append(h("p", "muted", "Ningún atajo coincide."));
  host.append(table);
  if (Object.keys(getOverrides()).length) {
    const all = h("button", "", "Restablecer todos los atajos");
    all.onclick = () => {
      setOverrides({});
      saveKeys().then(redraw);
    };
    host.append(all);
  }
}

registerSettingsSection({ id: "shortcuts", title: "Atajos de teclado", render: renderShortcuts });
