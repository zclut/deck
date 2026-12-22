// What the agents, bots and tasks panes need from the main window. main.ts
// fills it in (`setCtx`) so these modules never import main.ts.

import { currentLang, t } from "./i18n";

export interface WsChoice {
  path: string;
  label: string;
}

export interface Ctx {
  workspaces(): WsChoice[];
  activeWs(): string | null;
  /// Size for a tab started now (the active terminal's).
  termSize(): { rows: number; cols: number };
  /// Show the tab `id` of the workspace `ws` (after the tree reloads).
  focusTab(ws: string, id: string): Promise<void>;
  toast(msg: unknown): void;
  confirm(text: string, yes?: string): Promise<boolean>;
}

export let ctx: Ctx;
export function setCtx(c: Ctx) {
  ctx = c;
}

export const el = <K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
};

export function button(text: string, title: string, onclick: (e: MouseEvent) => void, cls = "icon"): HTMLButtonElement {
  const b = el("button", cls, text);
  b.title = title;
  b.onclick = (e) => {
    e.stopPropagation();
    onclick(e);
  };
  return b;
}

/// A labelled form row.
export function field(label: string, input: HTMLElement, hint = ""): HTMLElement {
  const row = el("label", "f-row");
  row.append(el("span", "f-label", label), input);
  if (hint) row.append(el("span", "f-hint", hint));
  return row;
}

export function input(value: string, placeholder = ""): HTMLInputElement {
  const i = el("input");
  i.value = value;
  i.placeholder = placeholder;
  i.spellcheck = false;
  return i;
}

export function select(options: [string, string][], value: string): HTMLSelectElement {
  const s = el("select");
  for (const [v, label] of options) {
    const o = el("option", "", label);
    o.value = v;
    s.append(o);
  }
  s.value = value;
  return s;
}

export function checkbox(label: string, on: boolean): [HTMLElement, HTMLInputElement] {
  const row = el("label", "check");
  const c = el("input");
  c.type = "checkbox";
  c.checked = on;
  row.append(c, document.createTextNode(label));
  return [row, c];
}

/// "en 5 min", "hace 2 h", or a date.
export function relTime(sec: number | null | undefined): string {
  if (!sec) return "—";
  const d = sec - Date.now() / 1000;
  const a = Math.abs(d);
  const s = a < 60 ? "<1 min" : a < 3600 ? `${Math.round(a / 60)} min` : a < 86400 ? `${Math.round(a / 3600)} h` : `${Math.round(a / 86400)} d`;
  return d >= 0 ? t(`in ${s}`, `en ${s}`) : t(`${s} ago`, `hace ${s}`);
}

export function dateTime(sec: number): string {
  return new Date(sec * 1000).toLocaleString(currentLang(), { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

export function wsLabel(path: string | null | undefined): string {
  if (!path) return t("current workspace", "workspace actual");
  return ctx.workspaces().find((w) => w.path === path)?.label ?? path.split("/").pop() ?? path;
}
