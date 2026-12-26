// Under the chat's message box: the model and effort in one menu, and how
// full the context window is.

import { el } from "./ext";
import { t } from "./i18n";

export interface Context {
  used: number;
  /// null: the agent has not told it.
  size: number | null;
  /// What fills it, when asked with /context.
  parts?: [string, number][];
}
export interface Options {
  agent: string | null;
  model: string | null;
  effort: string | null;
  /// Newest of each family first; `more` go in their own menu.
  models: [string, string][];
  more: [string, string][];
  /// The one new sessions use, if known.
  standard: string | null;
  context: Context | null;
  disabled: boolean;
  setModel(id: string): void;
  setEffort(id: string): void;
  run(command: string): void;
}

export const EFFORTS: [string, string][] = [
  ["low", t("Low", "Bajo")],
  ["medium", t("Medium", "Medio")],
  ["high", t("High", "Alto")],
  ["xhigh", t("Extra high", "Muy alto")],
  ["max", t("Max", "Máximo")],
];

/// Claude's window when it has not said: what it uses for its current
/// models before summing up by itself (the model may take more).
const CLAUDE_WINDOW = 400_000;

export const short = (n: number) =>
  n < 1000 ? String(n) : n < 999_500 ? `${(n / 1000).toFixed(n < 9950 ? 1 : 0).replace(/\.0$/, "")}k` : `${(n / 1e6).toFixed(1).replace(/\.0$/, "")}M`;

export function windowOf(c: Context): { size: number; sure: boolean } {
  if (c.size && c.used <= c.size) return { size: c.size, sure: true };
  return { size: c.used > CLAUDE_WINDOW ? 1_000_000 : CLAUDE_WINDOW, sure: false };
}

// ── menus ───────────────────────────────────────────────────────────────

let close: (() => void) | null = null;
export const closeOptions = () => close?.();

/// Open `box` over `at`, aligned to its right side.
function open(at: HTMLElement, box: HTMLElement, keys: (e: KeyboardEvent) => void) {
  const mine = [box];
  const place = () => {
    const r = at.getBoundingClientRect();
    box.style.right = `${Math.max(8, innerWidth - r.right)}px`;
    box.style.bottom = `${innerHeight - r.top + 6}px`;
  };
  const out = (e: Event) => {
    if (!mine.some((m) => m.contains(e.target as Node)) && !at.contains(e.target as Node)) done();
  };
  const key = (e: KeyboardEvent) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      if (mine.length > 1) mine.pop()!.remove();
      else {
        done();
        at.focus();
      }
    } else keys(e);
  };
  const done = () => {
    mine.forEach((m) => m.remove());
    removeEventListener("mousedown", out, true);
    removeEventListener("resize", done);
    at.classList.remove("on");
    if (close === done) close = null;
  };
  close?.();
  close = done;
  document.body.append(box);
  place();
  at.classList.add("on");
  box.tabIndex = -1;
  box.addEventListener("keydown", key);
  box.focus();
  addEventListener("mousedown", out, true);
  addEventListener("resize", done);
  return {
    done,
    /// A menu beside `row`; only one at a time.
    side(row: HTMLElement, sub: HTMLElement) {
      while (mine.length > 1) mine.pop()!.remove();
      mine.push(sub);
      sub.tabIndex = -1;
      sub.addEventListener("keydown", key);
      document.body.append(sub);
      const b = box.getBoundingClientRect();
      const r = row.getBoundingClientRect();
      const w = sub.offsetWidth;
      sub.style.left = `${b.right + 4 + w < innerWidth ? b.right + 4 : Math.max(8, b.left - w - 4)}px`;
      sub.style.top = `${Math.max(8, Math.min(r.top - 4, innerHeight - sub.offsetHeight - 8))}px`;
    },
  };
}

function row(label: string, right: string, on: boolean, go: () => void, badge = ""): HTMLElement {
  const b = el("button", "cm-row" + (on ? " cur" : ""));
  b.append(el("span", "cm-name", label));
  if (badge) b.append(el("span", "cm-badge", badge));
  b.append(el("span", "cm-right", on ? "✓" : right));
  b.onclick = go;
  return b;
}

/// ↑ ↓ through a menu's rows.
function arrows(e: KeyboardEvent) {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
  e.preventDefault();
  const rows = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>(".cm-row")];
  const i = rows.indexOf(document.activeElement as HTMLElement);
  const n = e.key === "ArrowDown" ? i + 1 : i < 0 ? rows.length - 1 : i - 1;
  rows[(n + rows.length) % rows.length]?.focus();
}

function modelMenu(at: HTMLElement, o: Options) {
  const box = el("div", "cm");
  const m = open(at, box, (e) => {
    const x = o.models[Number(e.key) - 1];
    if (/^[1-9]$/.test(e.key) && x) {
      e.preventDefault();
      choose(x[0]);
    } else if (e.key === "ArrowRight") (document.activeElement as HTMLElement).dataset.sub && (document.activeElement as HTMLElement).click();
    else arrows(e);
  });
  const choose = (id: string) => {
    m.done();
    if (id !== o.model) o.setModel(id);
  };
  const line = ([id, name]: [string, string], n: string) =>
    row(name, n, id === o.model, () => choose(id), id === o.standard ? t("Default", "Predeterminado") : "");
  const sub = (label: string, value: string, rows: () => HTMLElement[]) => {
    const r = row(label, "", false, () => show(true));
    r.dataset.sub = "1";
    r.querySelector(".cm-right")!.append(value ? `${value} ` : "", el("span", "cm-go", "›"));
    let up = false;
    const show = (focus: boolean) => {
      const s = el("div", "cm");
      s.append(...rows());
      m.side(r, s);
      if (focus) (s.querySelector<HTMLElement>(".cur") ?? s.querySelector<HTMLElement>(".cm-row"))?.focus();
    };
    r.onmouseenter = () => {
      up = true;
      setTimeout(() => up && r.isConnected && show(false), 120);
    };
    r.onmouseleave = () => (up = false);
    return r;
  };
  box.append(...o.models.map((x, i) => line(x, String(i + 1))));
  box.append(el("hr"));
  box.append(sub(t("Effort", "Esfuerzo"), effortName(o.effort), () =>
    EFFORTS.map(([id, name]) => row(name, "", id === o.effort, () => {
      m.done();
      if (id !== o.effort) o.setEffort(id);
    }))));
  if (o.more.length) {
    box.append(el("hr"));
    box.append(sub(t("More models", "Más modelos"), "", () => o.more.map((x) => line(x, ""))));
  }
  box.append(el("p", "cm-hint", t("Also used for new sessions, as in Claude.", "También se usa en sesiones nuevas, como en Claude.")));
}

const effortName = (e: string | null) => EFFORTS.find(([id]) => id === e)?.[1] ?? e ?? "";

const PARTS: Record<string, string> = {
  "System prompt": t("System prompt", "Instrucciones del sistema"),
  "System tools": t("System tools", "Herramientas del sistema"),
  "MCP tools": t("MCP tools", "Herramientas MCP"),
  "Custom agents": t("Custom agents", "Agentes propios"),
  "Memory files": t("Memory files", "Ficheros de memoria"),
  Skills: "Skills",
  Messages: t("Messages", "Mensajes"),
  "Free space": t("Free space", "Libre"),
  "Autocompact buffer": t("Kept for summing up", "Reservado para resumir"),
};

function contextMenu(at: HTMLElement, o: Options) {
  const c = o.context!;
  const { size, sure } = windowOf(c);
  const box = el("div", "cm cm-ctx");
  const m = open(at, box, arrows);
  const pct = Math.round((c.used / size) * 100);
  const top = el("div", "cm-top");
  top.append(el("b", "", t("Context window", "Ventana de contexto")), el("span", "", `${short(c.used)} / ${sure ? "" : "≈ "}${short(size)} (${pct}%)`));
  box.append(top, bar(c));
  if (c.parts?.length) {
    const list = el("div", "cm-parts");
    for (const [name, n] of c.parts) list.append(el("span", "", PARTS[name] ?? name), el("span", "", short(n)));
    box.append(list);
  }
  if (o.agent !== "codex" && !sure) box.append(el("p", "cm-hint", t("The size is an estimate until Claude tells it (Breakdown).", "El tamaño es una estimación hasta que Claude lo diga (Desglose).")));
  const go = (label: string, hint: string, cmd: string) => {
    const b = el("button", "cm-row", label) as HTMLButtonElement;
    b.title = hint;
    b.disabled = o.disabled;
    b.onclick = () => {
      m.done();
      o.run(cmd);
    };
    box.append(b);
  };
  box.append(el("hr"));
  if (o.agent !== "codex") go(c.parts ? t("Update the breakdown", "Actualizar desglose") : t("Breakdown", "Desglose"), "/context", "/context");
  go(t("Sum up the conversation", "Resumir la conversación"), t("Frees context: the agent keeps a summary (/compact)", "Libera contexto: el agente se queda con un resumen (/compact)"), "/compact");
}

function bar(c: Context): HTMLElement {
  const p = Math.min(100, (c.used / windowOf(c).size) * 100);
  const b = el("span", "ch-bar" + (p >= 90 ? " full" : p >= 75 ? " high" : ""));
  const i = el("i");
  i.style.width = `${Math.max(p, 3)}%`;
  b.append(i);
  return b;
}

// ── the row itself ──────────────────────────────────────────────────────

export function drawOptions(host: HTMLElement, o: Options) {
  const pill = el("button", "ch-pill") as HTMLButtonElement;
  const name = [...o.models, ...o.more].find(([id]) => id === o.model)?.[1] ?? o.model;
  pill.append(el("span", "", name ?? t("Model", "Modelo")), el("span", "dim", effortName(o.effort)));
  pill.title = t("Model and effort", "Modelo y esfuerzo");
  pill.disabled = o.disabled;
  // Codex only changes them from its own menu, which shows as a question.
  pill.onclick = () => (pill.classList.contains("on") ? closeOptions() : o.agent === "codex" ? o.run("/model") : modelMenu(pill, o));
  const all: HTMLElement[] = [pill];
  if (o.context) {
    const { size, sure } = windowOf(o.context);
    const b = el("button", "ch-ctx");
    b.append(bar(o.context));
    b.title = t("Context", "Contexto") + `: ${short(o.context.used)} / ${sure ? "" : "≈ "}${short(size)}`;
    b.setAttribute("aria-label", b.title);
    b.onclick = () => (b.classList.contains("on") ? closeOptions() : contextMenu(b, o));
    all.push(b);
  }
  host.replaceChildren(...all);
}
