// Deck desktop: the web view. Every terminal is an xterm.js fed by the
// daemon through the Rust backend (`src-tauri`); projects, tabs and git
// come from the same state and code the TUI uses.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";

// ── types from the backend ──────────────────────────────────────────────

type AgentState = "idle" | "working" | "waiting" | "done";
interface TabInfo {
  id: string;
  name: string;
  kind: string;
  status: "running" | "exited" | "stopped";
  code: number | null;
  agent: AgentState | null;
}
interface WsInfo {
  name: string;
  branch: string;
  path: string;
  worktree: boolean;
  missing: boolean;
  activeTab: number;
  tabs: TabInfo[];
}
interface FolderInfo { name: string; path: string; workspaces: WsInfo[] }
interface ProjectInfo { name: string; collapsed: boolean; folders: FolderInfo[] }
interface Tree { projects: ProjectInfo[]; active: number; templates: { label: string; kind: string }[] }
interface Change { section: string; path: string; mark: string; added: number | null; removed: number | null }
interface Usage { provider: "claude" | "codex"; error: string | null; windows: { label: string; used: number; resetsAt: number | null }[] }

// ── state ───────────────────────────────────────────────────────────────

let tree: Tree = { projects: [], active: 0, templates: [] };
let activeWs: string | null = localStorage.getItem("ws");
let activeTab: string | null = null;
let view: "ws" | "board" = "ws";
let boardFilter = "all";
const agents = new Map<string, AgentState>();
const collapsed = new Set<string>(JSON.parse(localStorage.getItem("collapsed") || "[]"));

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const el = (tag: string, cls = "", text = "") => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
};

// ── terminals ───────────────────────────────────────────────────────────

const THEME = {
  background: "#161616", foreground: "#e6e6e6", cursor: "#e6e6e6", selectionBackground: "#3a5a9a",
  black: "#1c1c1e", red: "#e5534b", green: "#3fb67f", yellow: "#e7a33e", blue: "#4f8ff7", magenta: "#c58af9",
  cyan: "#4fc1d6", white: "#d0d0d0", brightBlack: "#6e6e73", brightRed: "#ff7b72", brightGreen: "#6fdca7",
  brightYellow: "#f4c27a", brightBlue: "#8ab4ff", brightMagenta: "#d9a8ff", brightCyan: "#8fe3f0", brightWhite: "#ffffff",
};

class Term {
  term: Terminal;
  fit = new FitAddon();
  box = el("div", "term-box");
  opened = false;
  attached = false;

  constructor(public id: string) {
    this.box.style.height = "100%";
    this.term = new Terminal({
      fontFamily: getComputedStyle(document.documentElement).getPropertyValue("--mono"),
      fontSize: 13,
      lineHeight: 1.15,
      theme: THEME,
      cursorBlink: true,
      allowProposedApi: true,
      macOptionIsMeta: false,
      scrollback: 5000,
    });
    this.term.loadAddon(this.fit);
    this.term.loadAddon(new WebLinksAddon((_e, uri) => invoke("open_file", { path: uri }).catch(() => {})));
    this.term.onData((data) => send(this.id, data, false));
    this.term.onBinary((data) => send(this.id, data, true));
    this.term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      // Option+Tab: the same ESC+Tab a terminal sends (zsh autosuggest-accept).
      if (e.altKey && e.key === "Tab") {
        send(this.id, "\x1b\t", false);
        e.preventDefault();
        return false;
      }
      // ⌘ shortcuts belong to the app, except copy/paste/select all.
      if (e.metaKey && !["c", "v", "a"].includes(e.key.toLowerCase())) return false;
      return true;
    });
  }

  mount(parent: HTMLElement) {
    if (this.box.parentElement !== parent) parent.appendChild(this.box);
    if (!this.opened) {
      this.term.open(this.box);
      this.opened = true;
    }
  }

  size() {
    return { rows: this.term.rows, cols: this.term.cols };
  }
}

const terms = new Map<string, Term>();
function termFor(id: string) {
  let t = terms.get(id);
  if (!t) {
    t = new Term(id);
    terms.set(id, t);
  }
  return t;
}

function send(id: string, data: string, binary: boolean) {
  if (view !== "ws") return;
  invoke("input", { id, data, binary }).catch(toast);
}

const b64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

// ── helpers ─────────────────────────────────────────────────────────────

function allWs(): { p: ProjectInfo; f: FolderInfo; w: WsInfo }[] {
  return tree.projects.flatMap((p) => p.folders.flatMap((f) => f.workspaces.map((w) => ({ p, f, w }))));
}
function currentWs(): WsInfo | undefined {
  return allWs().find((x) => x.w.path === activeWs)?.w;
}
function findTab(id: string) {
  for (const x of allWs()) {
    const t = x.w.tabs.find((t) => t.id === id);
    if (t) return { ...x, t };
  }
}
function agentOf(t: TabInfo): AgentState | null {
  return agents.get(t.id) ?? t.agent;
}

function icon(kind: string): HTMLElement {
  if (kind === "claude") return el("span", "ico claude", "✻");
  if (kind === "codex") return el("span", "ico codex", "✻");
  if (kind === "gemini") return el("span", "ico", "✦");
  if (kind === "shell" || kind === "command") return el("span", "ico muted", "›_");
  if (kind === "editor") return el("span", "ico muted", "✎");
  return el("span", "ico muted", "•");
}

function dotFor(t: TabInfo): HTMLElement {
  const a = agentOf(t);
  if (t.status === "exited") return el("span", `dot ${t.code ? "failed" : "exited"}`);
  if (t.status !== "running") return el("span", "dot exited");
  if (a === "working" || a === "waiting" || a === "done") return el("span", `dot ${a}`);
  return el("span", "dot running");
}

let toastTimer = 0;
function toast(msg: unknown) {
  const t = $("toast");
  t.textContent = String(msg);
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (t.hidden = true), 3500);
}

function confirmBox(text: string, yes = "Cerrar"): Promise<boolean> {
  return new Promise((resolve) => {
    $("confirm-text").textContent = text;
    $("confirm-yes").textContent = yes;
    $("confirm-wrap").hidden = false;
    const done = (v: boolean) => {
      $("confirm-wrap").hidden = true;
      window.removeEventListener("keydown", key, true);
      resolve(v);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") done(false);
      if (e.key === "Enter") done(true);
      e.stopPropagation();
    };
    window.addEventListener("keydown", key, true);
    $("confirm-yes").onclick = () => done(true);
    $("confirm-no").onclick = () => done(false);
  });
}

// ── sidebar ─────────────────────────────────────────────────────────────

function renderTree() {
  const root = $("tree");
  root.replaceChildren();
  for (const p of tree.projects) {
    const box = el("div", "project");
    const head = el("div", "row project-name");
    const folded = collapsed.has(p.name);
    head.append(el("span", "chev", folded ? "▸" : "▾"), el("span", "grow", p.name));
    const waiting = p.folders.some((f) => f.workspaces.some((w) => w.tabs.some((t) => agentOf(t) === "waiting")));
    if (waiting) head.append(el("span", "dot waiting"));
    head.onclick = () => {
      folded ? collapsed.delete(p.name) : collapsed.add(p.name);
      localStorage.setItem("collapsed", JSON.stringify([...collapsed]));
      renderTree();
    };
    box.append(head);
    if (!folded) {
      for (const f of p.folders) {
        const fr = el("div", "row folder");
        fr.append(el("span", "ico", "▤"), el("span", "grow", f.name));
        fr.title = f.path;
        box.append(fr);
        for (const w of f.workspaces) {
          const r = el("div", "row ws" + (w.path === activeWs ? " sel" : "") + (w.missing ? " missing" : ""));
          r.title = w.path;
          r.append(el("span", "br", "⎇"), el("span", "grow", w.worktree ? w.branch : w.name));
          const running = w.tabs.filter((t) => t.status === "running");
          const states = running.map(agentOf);
          if (states.includes("waiting")) r.append(el("span", "dot waiting"));
          else if (states.includes("working")) r.append(el("span", "dot working"));
          else if (running.length) r.append(el("span", "muted", String(running.length)));
          r.onclick = () => selectWs(w.path);
          box.append(r);
          // Every workspace with a console open shows its tabs.
          if (running.length && w.path !== activeWs) {
            const line = el("div", "tabline");
            for (const t of running) line.append(icon(t.kind));
            box.append(line);
          }
        }
      }
    }
    root.append(box);
  }
}

function selectWs(path: string) {
  if (path === activeWs && view === "ws") return;
  activeWs = path;
  localStorage.setItem("ws", path);
  const w = currentWs();
  activeTab = w && w.tabs.length ? w.tabs[Math.min(w.activeTab, w.tabs.length - 1)].id : null;
  setView("ws");
  renderAll();
  refreshGit();
  if (!$("files-pane").hidden) loadFiles();
}

// ── tabs + terminal ─────────────────────────────────────────────────────

function renderTabs() {
  const bar = $("tabs");
  bar.replaceChildren();
  const w = currentWs();
  const tabs = w?.tabs ?? [];
  if (activeTab && !tabs.some((t) => t.id === activeTab)) activeTab = null;
  if (!activeTab && tabs.length) activeTab = tabs[Math.min(w!.activeTab, tabs.length - 1)].id;
  tabs.forEach((t, i) => {
    const b = el("div", "tab" + (t.id === activeTab ? " on" : ""));
    b.title = `${t.name}  ⌘${i + 1}`;
    const x = el("span", "x", "✕");
    x.onclick = (e) => {
      e.stopPropagation();
      closeTab(t.id);
    };
    b.append(icon(t.kind), el("span", "", t.name), dotFor(t), x);
    b.onclick = () => showTab(t.id);
    bar.append(b);
  });
  $("term-empty").hidden = tabs.length > 0;
  showTerm();
}

function showTab(id: string) {
  activeTab = id;
  invoke("select_tab", { id }).catch(() => {});
  renderTabs();
}

/// Put the active tab's terminal in the host and make sure it runs.
function showTerm() {
  const host = $("term-host");
  for (const c of [...host.children]) if (!activeTab || (c as HTMLElement).dataset.id !== activeTab) c.remove();
  const bar = $("term-exited");
  bar.classList.remove("show");
  if (!activeTab || view !== "ws") return;
  const info = findTab(activeTab);
  if (!info) return;
  const t = termFor(activeTab);
  t.box.dataset.id = activeTab;
  t.box.style.transform = "";
  t.box.style.width = "";
  t.mount(host);
  t.term.options.disableStdin = false;
  lastSize = "";
  if (!t.attached) {
    t.attached = true;
    try {
      t.fit.fit();
    } catch {}
    const { rows, cols } = t.size();
    invoke("open_tab", { id: activeTab, rows, cols })
      .then(() => {
        lastSize = "";
        fitActive();
      })
      .catch(toast);
  } else fitActive();
  if (info.t.status === "exited") {
    bar.replaceChildren(
      el("span", "", `Proceso terminado (código ${info.t.code ?? 0}).`),
      Object.assign(el("button", "primary", "Reiniciar"), { onclick: () => restart(info.t.id) }),
    );
    bar.classList.add("show");
  }
  t.term.focus();
}

function restart(id: string) {
  const t = termFor(id);
  t.term.reset();
  const { rows, cols } = t.size();
  invoke("restart_tab", { id, rows, cols })
    .then(() => reload())
    .catch(toast);
}

let lastSize = "";
function fitActive() {
  if (!activeTab || view !== "ws") return;
  const t = terms.get(activeTab);
  if (!t || !t.opened) return;
  try {
    t.fit.fit();
  } catch {
    return;
  }
  const { rows, cols } = t.size();
  const key = `${activeTab}:${rows}x${cols}`;
  if (key !== lastSize) {
    lastSize = key;
    invoke("resize", { id: activeTab, rows, cols }).catch(() => {});
  }
}
new ResizeObserver(() => fitActive()).observe($("term-host"));

async function newTab(label: string) {
  if (!activeWs) return;
  try {
    const id = await invoke<string>("new_tab", { path: activeWs, label });
    activeTab = id;
    await reload();
  } catch (e) {
    toast(e);
  }
}

async function closeTab(id: string) {
  const info = findTab(id);
  if (!info) return;
  if (info.t.status === "running" && !(await confirmBox(`¿Cerrar «${info.t.name}»? Su proceso se detiene.`))) return;
  try {
    await invoke("close_tab", { id });
    const t = terms.get(id);
    t?.term.dispose();
    t?.box.remove();
    terms.delete(id);
    if (activeTab === id) activeTab = null;
    await reload();
  } catch (e) {
    toast(e);
  }
}

function templateMenu(anchor: HTMLElement) {
  const m = $("menu");
  m.replaceChildren();
  tree.templates.forEach((t, i) => {
    const it = el("div", "item");
    it.append(icon(t.kind), el("span", "", t.label), el("span", "k", String(i + 1)));
    it.onclick = () => {
      m.hidden = true;
      newTab(t.label);
    };
    m.append(it);
  });
  const r = anchor.getBoundingClientRect();
  m.style.left = `${Math.min(r.left, window.innerWidth - 200)}px`;
  m.style.top = `${r.bottom + 4}px`;
  m.hidden = false;
  const keys = (e: KeyboardEvent) => {
    const n = Number(e.key);
    if (n >= 1 && n <= tree.templates.length) {
      m.hidden = true;
      newTab(tree.templates[n - 1].label);
    } else if (e.key !== "Escape") return;
    m.hidden = true;
    e.preventDefault();
    e.stopPropagation();
  };
  window.addEventListener("keydown", keys, { capture: true, once: true });
}
document.addEventListener("mousedown", (e) => {
  if (!$("menu").contains(e.target as Node)) $("menu").hidden = true;
});
$("new-tab").onclick = (e) => {
  e.stopPropagation();
  templateMenu($("new-tab"));
};

// ── side panel: changes + files ─────────────────────────────────────────

const SECTIONS: [string, string][] = [
  ["conflicts", "Conflictos"],
  ["staged", "Preparados"],
  ["unstaged", "Cambios"],
  ["untracked", "Nuevos"],
];
let changes: Change[] = [];

async function refreshGit() {
  const ws = activeWs;
  if (!ws || $("ws-view").classList.contains("no-side")) return;
  try {
    const s = await invoke<{ branch: string; ahead: number; behind: number; changes: Change[] }>("git_status", { path: ws });
    if (ws !== activeWs) return;
    changes = s.changes;
    const ab = [s.ahead ? `↑${s.ahead}` : "", s.behind ? `↓${s.behind}` : ""].join(" ").trim();
    $("branch-line").textContent = `⎇ ${s.branch} ${ab}`;
  } catch {
    changes = [];
    $("branch-line").textContent = "sin git";
  }
  renderChanges();
}

function renderChanges() {
  const box = $("changes");
  box.replaceChildren();
  $("changes-count").textContent = changes.length ? String(changes.length) : "";
  for (const [key, title] of SECTIONS) {
    const list = changes.filter((c) => c.section === key);
    if (!list.length) continue;
    box.append(el("div", "sec", `${title} · ${list.length}`));
    for (const c of list) {
      const r = el("div", "change");
      const cb = el("input") as HTMLInputElement;
      cb.type = "checkbox";
      cb.checked = key === "staged";
      cb.title = cb.checked ? "Quitar del commit" : "Preparar para commit";
      cb.onchange = () => stage([c.path], cb.checked);
      const st = el("span", "st");
      if (c.added != null) st.append(el("span", "a", `+${c.added}`), " ", el("span", "r", `−${c.removed ?? 0}`));
      r.append(cb, el("span", `m ${c.mark}`, c.mark), el("span", "n", c.path), st);
      r.ondblclick = () => activeWs && invoke("open_file", { path: `${activeWs}/${c.path}` }).catch(toast);
      box.append(r);
    }
  }
  if (!changes.length) box.append(el("div", "sec", "Sin cambios"));
  const staged = changes.some((c) => c.section === "staged");
  ($("commit-all") as HTMLInputElement).checked ||= !staged && changes.length > 0;
}

async function stage(files: string[], on: boolean) {
  if (!activeWs) return;
  try {
    await invoke("stage", { path: activeWs, files, on });
  } catch (e) {
    toast(e);
  }
  refreshGit();
}

$("commit-btn").onclick = async () => {
  const msg = ($("commit-msg") as HTMLTextAreaElement).value.trim();
  if (!msg) return toast("Escribe el mensaje del commit");
  if (!activeWs) return;
  try {
    const all = ($("commit-all") as HTMLInputElement).checked;
    const line = await invoke<string>("commit", { path: activeWs, message: msg, all });
    ($("commit-msg") as HTMLTextAreaElement).value = "";
    ($("commit-all") as HTMLInputElement).checked = false;
    toast(`Commit ${line}`);
  } catch (e) {
    toast(e);
  }
  refreshGit();
};

let fileList: string[] = [];
async function loadFiles() {
  if (!activeWs) return;
  fileList = await invoke<string[]>("list_files", { path: activeWs }).catch(() => []);
  renderFiles();
}
function renderFiles() {
  const q = ($("files-filter") as HTMLInputElement).value.toLowerCase();
  const box = $("files");
  box.replaceChildren();
  for (const f of fileList.filter((f) => f.toLowerCase().includes(q)).slice(0, 400)) {
    const r = el("div", "file", f);
    r.title = "Doble clic: abrir en su app";
    r.ondblclick = () => invoke("open_file", { path: `${activeWs}/${f}` }).catch(toast);
    box.append(r);
  }
}
$("files-filter").oninput = renderFiles;
$("reveal-btn").onclick = () => activeWs && invoke("reveal", { path: activeWs }).catch(toast);

function sideView(v: "changes" | "files") {
  $("side-changes").classList.toggle("on", v === "changes");
  $("side-files").classList.toggle("on", v === "files");
  $("changes-pane").hidden = v !== "changes";
  $("files-pane").hidden = v !== "files";
  if (v === "files") loadFiles();
}
$("side-changes").onclick = () => sideView("changes");
$("side-files").onclick = () => sideView("files");
$("toggle-side").onclick = () => toggleSide();
function toggleSide() {
  $("ws-view").classList.toggle("no-side");
  localStorage.setItem("side", $("ws-view").classList.contains("no-side") ? "0" : "1");
  refreshGit();
  setTimeout(fitActive, 0);
}
if (localStorage.getItem("side") === "0") $("ws-view").classList.add("no-side");

// ── board ───────────────────────────────────────────────────────────────

const RANK: Record<string, number> = { waiting: 0, working: 1, done: 2, idle: 3 };

function renderBoard() {
  const board = $("board");
  const running = allWs().flatMap((x) => x.w.tabs.filter((t) => t.status === "running").map((t) => ({ ...x, t })));
  const count = (s: AgentState) => running.filter((x) => agentOf(x.t) === s).length;
  const fb = document.querySelectorAll<HTMLButtonElement>("#board-filters button");
  fb.forEach((b) => {
    b.classList.toggle("on", b.dataset.f === boardFilter);
    const n = b.querySelector("span");
    if (n) n.textContent = String(count(b.dataset.f as AgentState) || "");
  });
  const shown = running
    .filter((x) => boardFilter === "all" || agentOf(x.t) === boardFilter)
    .sort((a, b) => (RANK[agentOf(a.t) ?? "idle"] ?? 3) - (RANK[agentOf(b.t) ?? "idle"] ?? 3));
  $("board-empty").hidden = shown.length > 0;
  const keep = new Set(shown.map((x) => x.t.id));
  for (const c of [...board.children]) if (!keep.has((c as HTMLElement).dataset.id!)) c.remove();
  shown.forEach((x, i) => {
    const state = agentOf(x.t);
    let card = board.querySelector<HTMLElement>(`.card[data-id="${CSS.escape(x.t.id)}"]`);
    if (!card) {
      card = el("div", "card");
      card.dataset.id = x.t.id;
      card.append(el("div", "head"), el("div", "screen"));
      card.onclick = () => {
        activeWs = x.w.path;
        localStorage.setItem("ws", x.w.path);
        activeTab = x.t.id;
        setView("ws");
        renderAll();
        refreshGit();
      };
    }
    card.className = "card" + (state === "waiting" ? " waiting" : "");
    const head = card.querySelector(".head")!;
    const where = el("span", "where");
    where.append(document.createTextNode(`${x.p.name}/${x.f.name} · `), el("b", "", x.w.worktree ? x.w.branch : x.w.name), document.createTextNode(` · ${x.t.name}`));
    const label = { working: "trabaja", waiting: "espera", done: "listo", idle: "abierto" }[state ?? "idle"];
    head.replaceChildren(icon(x.t.kind), where, el("span", `pill ${state ?? ""}`, label));
    if (board.children[i] !== card) board.insertBefore(card, board.children[i] ?? null);
    const screen = card.querySelector<HTMLElement>(".screen")!;
    const t = termFor(x.t.id);
    t.mount(screen);
    t.term.options.disableStdin = true;
    if (!t.attached) {
      t.attached = true;
      invoke("open_tab", { id: x.t.id, rows: t.term.rows, cols: t.term.cols }).catch(() => {});
    }
    requestAnimationFrame(() => scaleInto(t, screen));
  });
}

/// Shrink a terminal of the session's real size into a card, showing the
/// lines around the cursor (where agents ask).
function scaleInto(t: Term, screen: HTMLElement) {
  const inner = t.box;
  inner.style.width = "max-content";
  const xt = inner.querySelector<HTMLElement>(".xterm-screen");
  if (!xt) return;
  const w = xt.offsetWidth, h = xt.offsetHeight;
  const s = Math.min(1, (screen.clientWidth - 12) / Math.max(w, 1));
  inner.style.transform = `scale(${s})`;
  const line = h / Math.max(t.term.rows, 1);
  const cursorBottom = (t.term.buffer.active.cursorY + 2) * line;
  const visible = (screen.clientHeight - 12) / s;
  inner.style.top = `${6 + Math.min(0, visible - cursorBottom) * s}px`;
}

document.querySelectorAll<HTMLButtonElement>("#board-filters button").forEach((b) => {
  b.onclick = () => {
    boardFilter = b.dataset.f!;
    renderBoard();
  };
});

function setView(v: "ws" | "board") {
  view = v;
  $("view-ws").classList.toggle("on", v === "ws");
  $("view-board").classList.toggle("on", v === "board");
  $("ws-view").hidden = v !== "ws";
  $("board-view").hidden = v !== "board";
  if (v === "board") {
    $("board").replaceChildren();
    renderBoard();
  } else {
    for (const t of terms.values()) {
      t.box.style.top = "";
      t.box.style.width = "";
      t.box.style.transform = "";
    }
    lastSize = "";
    renderTabs();
  }
}
$("view-ws").onclick = () => setView("ws");
$("view-board").onclick = () => setView("board");

// ── palette (⌘K) ────────────────────────────────────────────────────────

let paletteSel = 0;
function paletteItems() {
  const q = ($("palette-input") as HTMLInputElement).value.toLowerCase();
  const items: { label: string; sub: string; kind: string; go: () => void }[] = [];
  for (const x of allWs()) {
    const label = `${x.p.name} / ${x.f.name} / ${x.w.worktree ? x.w.branch : x.w.name}`;
    items.push({ label, sub: "workspace", kind: "ws", go: () => selectWs(x.w.path) });
    for (const t of x.w.tabs) {
      items.push({
        label: `${label} · ${t.name}`,
        sub: agentOf(t) ?? t.status,
        kind: t.kind,
        go: () => {
          activeWs = x.w.path;
          activeTab = t.id;
          setView("ws");
          renderAll();
          refreshGit();
        },
      });
    }
  }
  return items.filter((i) => q.split(/\s+/).every((w) => i.label.toLowerCase().includes(w)));
}
function renderPalette() {
  const list = $("palette-list");
  list.replaceChildren();
  const items = paletteItems();
  paletteSel = Math.min(paletteSel, Math.max(0, items.length - 1));
  items.slice(0, 60).forEach((it, i) => {
    const r = el("div", "item" + (i === paletteSel ? " sel" : ""));
    r.append(it.kind === "ws" ? el("span", "br", "⎇") : icon(it.kind), el("span", "", it.label), el("span", "sub", it.sub));
    r.onclick = () => {
      closePalette();
      it.go();
    };
    list.append(r);
  });
}
function openPalette() {
  $("palette-wrap").hidden = false;
  ($("palette-input") as HTMLInputElement).value = "";
  paletteSel = 0;
  renderPalette();
  $("palette-input").focus();
}
function closePalette() {
  $("palette-wrap").hidden = true;
  terms.get(activeTab ?? "")?.term.focus();
}
$("palette-input").oninput = () => {
  paletteSel = 0;
  renderPalette();
};
$("palette-input").onkeydown = (e) => {
  const items = paletteItems();
  if (e.key === "ArrowDown") paletteSel = Math.min(paletteSel + 1, items.length - 1);
  else if (e.key === "ArrowUp") paletteSel = Math.max(paletteSel - 1, 0);
  else if (e.key === "Enter") {
    closePalette();
    items[paletteSel]?.go();
    return;
  } else if (e.key === "Escape") return closePalette();
  else return;
  e.preventDefault();
  renderPalette();
};
$("palette-wrap").onmousedown = (e) => {
  if (e.target === $("palette-wrap")) closePalette();
};

// ── shortcuts ───────────────────────────────────────────────────────────

window.addEventListener("keydown", (e) => {
  if (!e.metaKey) return;
  const k = e.key.toLowerCase();
  const tabs = currentWs()?.tabs ?? [];
  const i = tabs.findIndex((t) => t.id === activeTab);
  let handled = true;
  if (k === "t") templateMenu($("new-tab"));
  else if (k === "w") activeTab && closeTab(activeTab);
  else if (k === "k" || k === "p") openPalette();
  else if (k === "e") setView(view === "board" ? "ws" : "board");
  else if (k === "\\") toggleSide();
  else if (e.shiftKey && (k === "]" || k === "}")) tabs.length && showTab(tabs[(i + 1) % tabs.length].id);
  else if (e.shiftKey && (k === "[" || k === "{")) tabs.length && showTab(tabs[(i - 1 + tabs.length) % tabs.length].id);
  else if (/^[1-9]$/.test(k) && view === "ws") tabs[Number(k) - 1] && showTab(tabs[Number(k) - 1].id);
  else handled = false;
  if (handled) e.preventDefault();
});

// ── data ────────────────────────────────────────────────────────────────

function renderAll() {
  renderTree();
  if (view === "ws") renderTabs();
  else renderBoard();
}

let reloading = false;
async function reload() {
  if (reloading) return;
  reloading = true;
  try {
    tree = await invoke<Tree>("tree");
    const ws = allWs();
    if (!ws.some((x) => x.w.path === activeWs)) {
      const p = tree.projects[tree.active] ?? tree.projects[0];
      activeWs = p?.folders[0]?.workspaces[0]?.path ?? ws[0]?.w.path ?? null;
    }
    renderAll();
  } catch (e) {
    toast(e);
  } finally {
    reloading = false;
  }
}

function pct(n: number) {
  return n >= 90 ? "err" : n >= 70 ? "warn" : "ok";
}
function until(at: number | null) {
  if (!at) return "";
  const s = Math.max(0, at - Date.now() / 1000);
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  return d ? `${d}d${h}h` : h ? `${h}h${String(m).padStart(2, "0")}m` : `${m}m`;
}
async function loadUsage() {
  const list = await invoke<Usage[]>("plan_usage").catch(() => []);
  const box = $("usage");
  box.replaceChildren();
  for (const u of list) {
    if (u.error || !u.windows.length) continue;
    const p = el("span", "p");
    p.append(el("span", u.provider, "✻"));
    for (const w of u.windows) {
      const passed = w.resetsAt != null && w.resetsAt * 1000 < Date.now();
      const used = passed ? 0 : Math.round(w.used);
      p.append(el("span", "", w.label), el("span", pct(used), `${used}%`), el("span", "muted", until(w.resetsAt)));
    }
    p.title = u.provider === "claude" ? "Uso del plan de Claude" : "Uso del plan de Codex";
    box.append(p);
  }
}

listen<{ id: string; data: string }>("output", (e) => {
  terms.get(e.payload.id)?.term.write(b64(e.payload.data));
});
listen<{ id: string; rows: number; cols: number; data: string }>("snapshot", (e) => {
  const t = termFor(e.payload.id);
  t.term.reset();
  if (view === "board" || e.payload.id !== activeTab) t.term.resize(e.payload.cols, e.payload.rows);
  t.term.write(b64(e.payload.data), () => {
    if (view === "board") {
      const screen = t.box.parentElement;
      if (screen) scaleInto(t, screen);
    }
  });
});
listen<{ id: string; code: number }>("exited", () => reload());
listen("sessions", () => reload());
listen<{ id: string; state: AgentState }>("agent", (e) => {
  agents.set(e.payload.id, e.payload.state);
  renderTree();
  if (view === "board") renderBoard();
  else renderTabs();
});
listen<string>("daemon-error", (e) => toast(e.payload));
listen("gone", () => {
  toast("Se perdió el daemon; reconectando…");
  setTimeout(() => invoke("reconnect").then(() => {
    for (const t of terms.values()) t.attached = false;
    reload();
  }).catch(toast), 800);
});

// Sessions can change from the TUI too: look again every few seconds.
setInterval(() => {
  if (document.hasFocus()) invoke("refresh").catch(() => {});
}, 4000);
setInterval(() => {
  if (document.hasFocus() && view === "ws") refreshGit();
}, 3000);
window.addEventListener("focus", () => {
  reload();
  refreshGit();
});
setInterval(loadUsage, 5 * 60 * 1000);

reload().then(() => {
  refreshGit();
  loadUsage();
});
