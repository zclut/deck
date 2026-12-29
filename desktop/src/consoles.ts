// Every open console in one page, whatever is folded in the left bar: the
// last used first, and those not used for days together, to close them.

import { invoke } from "@tauri-apps/api/core";
import { el } from "./ext";
import { t } from "./i18n";

export interface ConsoleRow {
  id: string;
  title: string;
  project: string;
  color?: string | null;
  branch: string;
  kind: string;
  running: boolean;
  /// What its agent does.
  state: "waiting" | "done" | "working" | "idle" | null;
}
export interface ConsolesHost {
  list(): ConsoleRow[];
  icon(kind: string): HTMLElement;
  open(id: string): void;
  /// Close them, asking first when they are many.
  close(rows: ConsoleRow[], ask: boolean): void;
}

const DAY = 24 * 3600 * 1000;
/// Days without use to be offered to close.
export const STALE_DAYS = 3;

let host: ConsolesHost;
let page: HTMLElement | null = null;
let timer = 0;
let drawn = "";

// ── when each one was used ──────────────────────────────────────────────

/// `seen`: last looked at or written to while this window had it. `first`:
/// when it was first known, for those nothing else is known of.
interface Use {
  seen?: number;
  first: number;
}
const uses = new Map<string, Use>(JSON.parse(localStorage.getItem("consolesUsed") || "[]"));
let told: Record<string, { last: number; program: string | null }> = {};

export function used(id: string, at = Date.now()) {
  const u = uses.get(id);
  if (u) u.seen = at;
  else uses.set(id, { seen: at, first: at });
}

/// Keep what is known, without the consoles that are gone.
export function saveUses() {
  const ids = new Set(host.list().map((x) => x.id));
  if (!ids.size) return; // not loaded yet, or none
  for (const id of uses.keys()) if (!ids.has(id)) uses.delete(id);
  for (const id of ids) if (!uses.has(id)) uses.set(id, { first: Date.now() });
  localStorage.setItem("consolesUsed", JSON.stringify([...uses]));
}

/// `sure`: false when it may be longer.
function lastUse(id: string): { at: number; sure: boolean } {
  const u = uses.get(id);
  const at = Math.max(u?.seen ?? 0, told[id]?.last ?? 0);
  return at ? { at, sure: true } : { at: u?.first ?? Date.now(), sure: false };
}

function ago(at: number): string {
  const min = Math.max(0, Math.floor((Date.now() - at) / 60_000));
  if (min < 1) return t("now", "ahora");
  if (min < 60) return `${min} min`;
  if (min < 48 * 60) return `${Math.floor(min / 60)} h`;
  return t(`${Math.floor(min / 1440)} days`, `${Math.floor(min / 1440)} días`);
}

// ── the page ────────────────────────────────────────────────────────────

const STATES = { waiting: t("Needs you", "Te necesita"), done: t("Finished", "Ha terminado"), working: t("Working", "Trabajando") };

export function initConsoles(h: ConsolesHost) {
  host = h;
}

const ask = async () => {
  told = (await invoke<typeof told>("consoles_used").catch(() => null)) ?? told;
  drawConsoles();
};

export function renderConsoles(into: HTMLElement) {
  page = el("div", "ib-page cs-page");
  drawn = "";
  into.replaceChildren(page);
  clearInterval(timer);
  timer = window.setInterval(() => {
    if (!page?.isConnected) clearInterval(timer);
    else if (!document.hidden && page.offsetParent) ask();
  }, 30_000);
  drawConsoles();
  ask();
}

/// The page comes back: what it had may be old.
export function backToConsoles() {
  drawConsoles();
  ask();
}

export function drawConsoles() {
  if (!page?.isConnected || !page.offsetParent) return;
  const now = Date.now();
  const all = host.list().map((c) => ({ ...c, ...lastUse(c.id) })).sort((a, b) => b.at - a.at);
  type Row = (typeof all)[number];
  const busy = (c: Row) => c.state === "working" || c.state === "waiting";
  const stale = (c: Row) => now - c.at >= STALE_DAYS * DAY && !busy(c);
  const live = all.filter((c) => c.running);
  const parts: { name: string; rows: Row[]; close: string }[] = [
    { name: t("Last 24 hours", "Últimas 24 horas"), rows: live.filter((c) => !stale(c) && now - c.at < DAY), close: "" },
    { name: t("Before", "Antes"), rows: live.filter((c) => !stale(c) && now - c.at >= DAY), close: "" },
    { name: t(`Not used for ${STALE_DAYS} days or more`, `Sin usar desde hace ${STALE_DAYS} días o más`), rows: live.filter(stale), close: t("Close all", "Cerrar todas") },
    { name: t("Not running", "Paradas"), rows: all.filter((c) => !c.running), close: t("Close all", "Cerrar todas") },
  ];
  const when = (c: Row) => (c.sure ? ago(c.at) : now - c.at < DAY ? "—" : t(`over ${ago(c.at)}`, `más de ${ago(c.at)}`));
  const program = (c: Row) => (c.kind === "shell" || c.kind === "command" ? told[c.id]?.program ?? "" : "");
  // Only when something changed: not to lose the keyboard or the mouse.
  const text = JSON.stringify(parts.map((p) => p.rows.map((c) => [c.id, c.title, c.project, c.color, c.branch, c.kind, c.state, when(c), program(c)])));
  if (text === drawn) return;
  drawn = text;

  const focus = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>(".cs-page [data-key]")?.dataset.key;
  const top = el("div", "ib-top");
  const h1 = el("h1", "grow", t("Consoles", "Consolas"));
  h1.append(" ", el("span", "ib-n", String(all.length)));
  top.append(h1);
  page.replaceChildren(top);
  if (!all.length) page.append(el("p", "ib-empty muted", t("No open consoles.", "No hay consolas abiertas.")));
  for (const p of parts.filter((x) => x.rows.length)) {
    const sec = el("section", "ib-sec");
    const h2 = el("h2");
    h2.append(el("span", "ib-gname", p.name), el("span", "ib-n grow", String(p.rows.length)));
    if (p.close) {
      const b = el("button", "cs-all", p.close);
      b.dataset.key = `all ${p.name}`;
      b.onclick = () => host.close(p.rows, true);
      h2.append(b);
    }
    const list = el("div", "ib-list");
    for (const c of p.rows) {
      const row = el("div", "cs-row");
      const go = el("button", "cs-go");
      go.dataset.key = `go ${c.id}`;
      const icon = el("span", "ib-icon");
      icon.append(host.icon(c.kind));
      const name = el("span", "ib-name");
      const place = el("span", "ib-place");
      const project = el("span", "ib-project", c.project);
      project.style.color = c.color ?? "";
      place.append(project, el("span", "ib-branch", c.branch));
      const title = el("b", "", c.title);
      const run = program(c);
      if (run) title.append(el("span", "cs-run", run));
      name.append(title, place);
      go.append(icon, name);
      if (c.state && c.state !== "idle") {
        go.dataset.state = c.state;
        go.append(el("span", "ib-pill", STATES[c.state]));
      }
      const time = el("span", "cs-when", when(c));
      time.title = c.sure ? `${t("Last used", "Último uso")}: ${new Date(c.at).toLocaleString()}` : t("Deck doesn't know yet when it was last used", "Deck aún no sabe cuándo se usó por última vez");
      go.append(time);
      go.onclick = () => host.open(c.id);
      const x = el("button", "cs-x", "✕");
      x.dataset.key = `x ${c.id}`;
      x.title = t("Close", "Cerrar");
      x.setAttribute("aria-label", `${x.title} ${c.title}`);
      x.onclick = () => host.close([c], false);
      row.append(go, x);
      list.append(row);
    }
    sec.append(h2, list);
    page.append(sec);
  }
  if (focus) [...page.querySelectorAll<HTMLElement>("[data-key]")].find((e) => e.dataset.key === focus)?.focus();
}
