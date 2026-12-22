// Deck desktop: the web view. Every terminal is an xterm.js fed by the
// daemon through the Rust backend (`src-tauri`); projects, tabs and git
// come from the same state and code the TUI uses.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import "./automation.css";
import { setCtx } from "./ext";
import { coversTemplate, iconForKind, loadIntegrations, menuEntries, openAgentsEditor } from "./integrations";
import { initBots, renderBots } from "./bots";
import { initTasks, renderTasks } from "./tasks";

// ── types from the backend ──────────────────────────────────────────────

type AgentState = "idle" | "working" | "waiting" | "done";
interface TabInfo {
  id: string;
  name: string;
  kind: string;
  status: "running" | "exited" | "stopped";
  file?: string;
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
  const custom = iconForKind(kind);
  if (custom) return custom;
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
  filesFor = null;
  if (!$("explorer-pane").hidden) loadFiles();
  if (!$("search-pane").hidden) runSearch();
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
  const file = tabs.find((t) => t.id === activeTab)?.file;
  if (file && !$("explorer-pane").hidden && file !== selPath && filesFor === activeWs) revealInExplorer(file);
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
  // Detected templates, except the agents set up by hand (those replace them).
  const entries = [
    ...tree.templates
      .filter((t) => t.kind === "shell" || !coversTemplate(t.label))
      .map((t) => ({ icon: icon(t.kind), label: t.label, sub: "", go: () => newTab(t.label) })),
    ...menuEntries(),
  ];
  entries.forEach((t, i) => {
    const it = el("div", "item");
    it.append(t.icon, el("span", "", t.label));
    if (t.sub) it.append(el("span", "sub", t.sub));
    if (i < 9) it.append(el("span", "k", String(i + 1)));
    it.onclick = () => {
      m.hidden = true;
      t.go();
    };
    m.append(it);
  });
  m.append(el("div", "sep"));
  const cfg = el("div", "item");
  cfg.append(el("span", "ico muted", "⚙"), el("span", "", "Configurar agentes…"));
  cfg.onclick = () => {
    m.hidden = true;
    openAgentsEditor();
  };
  m.append(cfg);
  const r = anchor.getBoundingClientRect();
  m.style.left = `${Math.min(r.left, window.innerWidth - 200)}px`;
  m.style.top = `${r.bottom + 4}px`;
  m.hidden = false;
  const keys = (e: KeyboardEvent) => {
    const n = Number(e.key);
    if (n >= 1 && n <= Math.min(9, entries.length)) {
      m.hidden = true;
      entries[n - 1].go();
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
  if (!$("explorer-pane").hidden && filesFor === activeWs) renderExplorer();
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
      r.onclick = (e) => {
        if (e.target !== cb) openPath(c.path);
      };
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

// ── files: explorer, search, quick open (like VS Code) ──────────────────

let fileList: string[] = [];
let filesFor: string | null = null;
const marks = new Map<string, string>();

interface FNode { name: string; path: string; dir: boolean; kids: FNode[] }
let root: FNode = { name: "", path: "", dir: true, kids: [] };
let expanded = new Set<string>();
let selPath: string | null = null;
let visible: { node: FNode; depth: number }[] = [];

const ICONS: Record<string, [string, string]> = {
  rs: ["rs", "#dea584"], ts: ["TS", "#3178c6"], tsx: ["TS", "#3178c6"], js: ["JS", "#e8d44d"], jsx: ["JS", "#e8d44d"],
  mjs: ["JS", "#e8d44d"], cjs: ["JS", "#e8d44d"], json: ["{}", "#cbcb41"], md: ["M↓", "#519aba"], toml: ["⚙", "#9c9c9c"],
  yaml: ["⚙", "#a074c4"], yml: ["⚙", "#a074c4"], css: ["#", "#42a5f5"], scss: ["#", "#f55385"], html: ["<>", "#e37933"],
  py: ["py", "#4b8bbe"], go: ["go", "#00add8"], sh: ["$", "#89e051"], zsh: ["$", "#89e051"], lock: ["⊠", "#7d7d7d"],
  png: ["▣", "#a074c4"], jpg: ["▣", "#a074c4"], jpeg: ["▣", "#a074c4"], gif: ["▣", "#a074c4"], svg: ["▣", "#ffb13b"],
  webp: ["▣", "#a074c4"], mp4: ["▶", "#a074c4"], mov: ["▶", "#a074c4"], pdf: ["▤", "#e5534b"], sql: ["db", "#dad8d8"],
  java: ["J", "#cc3e44"], kt: ["K", "#a97bff"], swift: ["sw", "#f05138"], c: ["C", "#599eff"], h: ["h", "#a074c4"],
  cpp: ["C+", "#f34b7d"], rb: ["rb", "#cc342d"], php: ["php", "#a074c4"], vue: ["V", "#41b883"], svelte: ["S", "#ff3e00"],
  txt: ["≡", "#9c9c9c"], env: ["⚙", "#e8d44d"], gitignore: ["◆", "#e05d44"], dockerfile: ["🐳", "#2496ed"],
};
function fileIcon(name: string): HTMLElement {
  const lower = name.toLowerCase();
  const ext = lower.startsWith(".") && !lower.slice(1).includes(".") ? lower.slice(1) : lower.split(".").pop() ?? "";
  const [g, c] = ICONS[ext] ?? (lower === "dockerfile" ? ["◆", "#2496ed"] : lower === "makefile" ? ["M", "#e37933"] : ["≡", "#7d7d7d"]);
  const e = el("span", "fi", g);
  e.style.color = c;
  return e;
}

function buildTree() {
  root = { name: "", path: "", dir: true, kids: [] };
  const dirs = new Map<string, FNode>([["", root]]);
  const dirOf = (p: string): FNode => {
    let d = dirs.get(p);
    if (d) return d;
    const i = p.lastIndexOf("/");
    const parent = dirOf(i < 0 ? "" : p.slice(0, i));
    d = { name: p.slice(i + 1), path: p, dir: true, kids: [] };
    parent.kids.push(d);
    dirs.set(p, d);
    return d;
  };
  for (const f of fileList) {
    const i = f.lastIndexOf("/");
    dirOf(i < 0 ? "" : f.slice(0, i)).kids.push({ name: f.slice(i + 1), path: f, dir: false, kids: [] });
  }
  const sort = (n: FNode) => {
    n.kids.sort((a, b) => (a.dir === b.dir ? a.name.localeCompare(b.name, undefined, { sensitivity: "base", numeric: true }) : a.dir ? -1 : 1));
    n.kids.forEach(sort);
  };
  sort(root);
}

function markFiles() {
  marks.clear();
  for (const c of changes) marks.set(c.path, c.mark);
}
function dirMark(path: string) {
  const pre = path + "/";
  for (const k of marks.keys()) if (k.startsWith(pre)) return true;
  return false;
}

function saveExpanded() {
  if (activeWs) localStorage.setItem("open:" + activeWs, JSON.stringify([...expanded]));
}

async function loadFiles(force = false) {
  const ws = activeWs;
  if (!ws) return;
  if (!force && filesFor === ws && fileList.length) return renderExplorer();
  const list = await invoke<string[]>("list_files", { path: ws }).catch(() => []);
  if (ws !== activeWs) return;
  fileList = list;
  filesFor = ws;
  expanded = new Set(JSON.parse(localStorage.getItem("open:" + ws) || "[]"));
  buildTree();
  renderExplorer();
}

function renderExplorer() {
  const box = $("explorer");
  const wsName = currentWs();
  $("explorer-root").textContent = wsName ? (wsName.worktree ? wsName.branch : wsName.name) : "";
  markFiles();
  visible = [];
  const walk = (n: FNode, depth: number) => {
    for (const k of n.kids) {
      visible.push({ node: k, depth });
      if (k.dir && expanded.has(k.path)) walk(k, depth + 1);
    }
  };
  walk(root, 0);
  const frag = document.createDocumentFragment();
  for (const { node, depth } of visible) {
    const mark = node.dir ? (dirMark(node.path) ? "dirty" : "") : (marks.get(node.path) ?? "");
    const r = el("div", `node ${mark}` + (node.path === selPath ? " sel" : ""));
    r.style.paddingLeft = `${8 + depth * 12}px`;
    for (let d = 0; d < depth; d++) {
      const g = el("span", "guide");
      g.style.left = `${16 + d * 12}px`;
      r.append(g);
    }
    r.append(el("span", "tw", node.dir ? (expanded.has(node.path) ? "⌄" : "›") : ""));
    if (!node.dir) r.append(fileIcon(node.name));
    r.append(el("span", "nm", node.name));
    if (!node.dir && mark) r.append(el("span", "gm", mark));
    r.title = node.path;
    r.onclick = () => {
      selPath = node.path;
      if (node.dir) toggleDir(node.path);
      else {
        renderExplorer();
        openPath(node.path);
      }
    };
    r.oncontextmenu = (e) => {
      e.preventDefault();
      selPath = node.path;
      renderExplorer();
      fileMenu(e.clientX, e.clientY, node);
    };
    frag.append(r);
  }
  box.replaceChildren(frag);
}

function toggleDir(path: string, open?: boolean) {
  const now = open ?? !expanded.has(path);
  now ? expanded.add(path) : expanded.delete(path);
  saveExpanded();
  renderExplorer();
}

/// Open the folders down to `path` and select it (the active editor's file).
function revealInExplorer(path: string) {
  const parts = path.split("/");
  for (let i = 1; i < parts.length; i++) expanded.add(parts.slice(0, i).join("/"));
  selPath = path;
  saveExpanded();
  renderExplorer();
  $("explorer").querySelector(".node.sel")?.scrollIntoView({ block: "nearest" });
}

$("explorer").onkeydown = (e) => {
  const i = visible.findIndex((v) => v.node.path === selPath);
  const cur = visible[i]?.node;
  const go = (j: number) => {
    const v = visible[Math.max(0, Math.min(visible.length - 1, j))];
    if (v) selPath = v.node.path;
    renderExplorer();
    $("explorer").querySelector(".node.sel")?.scrollIntoView({ block: "nearest" });
  };
  if (e.key === "ArrowDown") go(i + 1);
  else if (e.key === "ArrowUp") go(i - 1);
  else if (e.key === "ArrowRight" && cur?.dir) expanded.has(cur.path) ? go(i + 1) : toggleDir(cur.path, true);
  else if (e.key === "ArrowLeft" && cur) {
    if (cur.dir && expanded.has(cur.path)) toggleDir(cur.path, false);
    else {
      const parent = cur.path.includes("/") ? cur.path.slice(0, cur.path.lastIndexOf("/")) : null;
      if (parent) go(visible.findIndex((v) => v.node.path === parent));
    }
  } else if (e.key === "Enter" && cur) cur.dir ? toggleDir(cur.path) : openPath(cur.path);
  else if (e.key === "Enter" && e.metaKey && cur) invoke("reveal", { path: `${activeWs}/${cur.path}` }).catch(toast);
  else return;
  e.preventDefault();
};

function fileMenu(x: number, y: number, node: FNode) {
  const m = $("ctx");
  m.replaceChildren();
  const full = `${activeWs}/${node.path}`;
  const item = (label: string, key: string, fn: () => void) => {
    const it = el("div", "item");
    it.append(el("span", "", label), el("span", "k", key));
    it.onclick = () => {
      m.hidden = true;
      fn();
    };
    m.append(it);
  };
  if (!node.dir) item("Abrir", "⏎", () => openPath(node.path));
  item("Abrir con su app", "", () => invoke("open_file", { path: full }).catch(toast));
  item("Mostrar en Finder", "⌘⏎", () => invoke("reveal", { path: full }).catch(toast));
  item("Copiar ruta", "", () => copy(full));
  item("Copiar ruta relativa", "", () => copy(node.path));
  if (node.dir) item("Buscar en la carpeta", "", () => searchIn(node.path));
  m.style.left = `${Math.min(x, window.innerWidth - 220)}px`;
  m.style.top = `${Math.min(y, window.innerHeight - 200)}px`;
  m.hidden = false;
}
document.addEventListener("mousedown", (e) => {
  if (!$("ctx").contains(e.target as Node)) $("ctx").hidden = true;
});
function copy(text: string) {
  navigator.clipboard.writeText(text).then(() => toast(`Copiado: ${text}`), toast);
}

$("refresh-files").onclick = () => loadFiles(true);
$("collapse-all").onclick = () => {
  expanded.clear();
  saveExpanded();
  renderExplorer();
};
$("reveal-btn").onclick = () => activeWs && invoke("reveal", { path: activeWs }).catch(toast);

/// Open a workspace file: in an editor tab (at `line`), or in its own app.
async function openPath(rel: string, line?: number) {
  const ws = activeWs;
  if (!ws) return;
  try {
    const id = await invoke<string | null>("open_path", { ws, rel, line: line ?? null });
    pushRecent(rel);
    if (id) {
      activeTab = id;
      await reload();
    }
  } catch (e) {
    toast(e);
  }
}

// ── search in files ──

let searchCase = false, searchRegex = false, searchScope = "";
let searchTimer = 0, searchSeq = 0;
const foldedHits = new Set<string>();

function searchIn(dir: string) {
  searchScope = dir;
  sideView("search");
  runSearch();
}

async function runSearch() {
  const q = ($("search-input") as HTMLInputElement).value;
  const ws = activeWs;
  const seq = ++searchSeq;
  if (!q || !ws) {
    $("search-results").replaceChildren();
    $("search-summary").textContent = searchScope ? `En ${searchScope}/` : "";
    return;
  }
  $("search-summary").textContent = "Buscando…";
  let hits: { path: string; line: number; text: string }[] = [];
  try {
    hits = await invoke("search", { path: ws, query: q, regex: searchRegex, case: searchCase });
  } catch (e) {
    if (seq === searchSeq) $("search-summary").textContent = String(e);
    return;
  }
  if (seq !== searchSeq) return;
  if (searchScope) hits = hits.filter((h) => h.path.startsWith(searchScope + "/"));
  let re: RegExp | null = null;
  try {
    re = new RegExp(searchRegex ? q : q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), searchCase ? "g" : "gi");
  } catch {}
  const byFile = new Map<string, typeof hits>();
  for (const h of hits) byFile.set(h.path, [...(byFile.get(h.path) ?? []), h]);
  const scope = searchScope ? ` en ${searchScope}/` : "";
  $("search-summary").textContent = hits.length
    ? `${hits.length}${hits.length >= 2000 ? "+" : ""} resultados en ${byFile.size} ficheros${scope}`
    : `Sin resultados${scope}`;
  const frag = document.createDocumentFragment();
  for (const [path, list] of byFile) {
    const i = path.lastIndexOf("/");
    const head = el("div", "sfile");
    const folded = foldedHits.has(path);
    head.append(el("span", "tw", folded ? "›" : "⌄"), fileIcon(path), el("span", "", path.slice(i + 1)), el("span", "dir", i > 0 ? path.slice(0, i) : ""), el("span", "badge", String(list.length)));
    head.onclick = () => {
      folded ? foldedHits.delete(path) : foldedHits.add(path);
      runSearch();
    };
    frag.append(head);
    if (folded) continue;
    for (const h of list) {
      const r = el("div", "sline");
      const text = h.text.replace(/\t/g, "  ");
      const lead = text.length - text.trimStart().length;
      highlight(r, text.trimStart(), re, lead);
      r.title = `${path}:${h.line}`;
      r.onclick = () => openPath(path, h.line);
      frag.append(r);
    }
  }
  $("search-results").replaceChildren(frag);
}

/// `text` with `re`'s matches in <mark>, cut to start near the first one.
function highlight(into: HTMLElement, text: string, re: RegExp | null, _lead = 0) {
  if (!re) {
    into.textContent = text;
    return;
  }
  re.lastIndex = 0;
  const first = re.exec(text);
  let start = first && first.index > 40 ? first.index - 20 : 0;
  let s = start ? "…" + text.slice(start) : text;
  const shift = start ? start - 1 : 0;
  re.lastIndex = 0;
  let last = 0;
  for (const m of s.matchAll(re)) {
    if (!m[0]) break;
    if (shift && m.index! === 0) continue;
    into.append(s.slice(last, m.index), el("mark", "", m[0]));
    last = m.index! + m[0].length;
  }
  into.append(s.slice(last));
}

$("search-input").oninput = () => {
  clearTimeout(searchTimer);
  searchTimer = window.setTimeout(runSearch, 250);
};
$("search-input").onkeydown = (e) => {
  if (e.key === "Enter") runSearch();
  if (e.key === "Escape" && searchScope) {
    searchScope = "";
    runSearch();
  }
  if (e.altKey && e.metaKey && e.code === "KeyC") $("search-case").click();
  if (e.altKey && e.metaKey && e.code === "KeyR") $("search-regex").click();
};
$("search-case").onclick = () => {
  searchCase = !searchCase;
  $("search-case").classList.toggle("on", searchCase);
  runSearch();
};
$("search-regex").onclick = () => {
  searchRegex = !searchRegex;
  $("search-regex").classList.toggle("on", searchRegex);
  runSearch();
};

// ── quick open (⌘P) ──

function recents(): string[] {
  return JSON.parse(localStorage.getItem("recent:" + activeWs) || "[]");
}
function pushRecent(rel: string) {
  const r = [rel, ...recents().filter((x) => x !== rel)].slice(0, 20);
  localStorage.setItem("recent:" + activeWs, JSON.stringify(r));
}

/// VS Code-like fuzzy match: the query's letters in order, preferring the
/// file name, word starts and runs of consecutive letters.
function fuzzy(q: string, path: string): { score: number; hits: number[] } | null {
  const lp = path.toLowerCase();
  const base = lp.lastIndexOf("/") + 1;
  const tryFrom = (from: number) => {
    const hits: number[] = [];
    let score = 0, j = from;
    for (const ch of q) {
      if (ch === " ") continue;
      const k = lp.indexOf(ch, j);
      if (k < 0) return null;
      const prev = lp[k - 1];
      if (hits.length && hits[hits.length - 1] === k - 1) score += 6;
      if (k === base || prev === "/" || prev === "." || prev === "_" || prev === "-" || (path[k] >= "A" && path[k] <= "Z")) score += 5;
      if (k >= base) score += 3;
      score += 1;
      hits.push(k);
      j = k + 1;
    }
    return { score: score - path.length * 0.02, hits };
  };
  const inName = tryFrom(base);
  return inName ? { score: inName.score + 10, hits: inName.hits } : tryFrom(0);
}

let quickSel = 0;
function quickItems() {
  const raw = ($("quick-input") as HTMLInputElement).value.trim();
  const m = raw.match(/^(.*?)(?::(\d+))?$/);
  const q = (m?.[1] ?? raw).toLowerCase();
  const line = m?.[2] ? Number(m[2]) : undefined;
  if (!q) {
    const rec = recents().filter((r) => fileList.includes(r));
    const rest = fileList.filter((f) => !rec.includes(f)).slice(0, 50);
    return { line, list: [...rec.map((p) => ({ path: p, hits: [] as number[], recent: true })), ...rest.map((p) => ({ path: p, hits: [] as number[], recent: false }))] };
  }
  const scored: { path: string; hits: number[]; score: number; recent: boolean }[] = [];
  for (const f of fileList) {
    const r = fuzzy(q, f);
    if (r) scored.push({ path: f, hits: r.hits, score: r.score, recent: false });
  }
  scored.sort((a, b) => b.score - a.score);
  return { line, list: scored.slice(0, 60) };
}

function marked(text: string, hits: Set<number>, offset: number): HTMLElement {
  const span = el("span");
  let run = "";
  let on = false;
  const flush = () => {
    if (run) span.append(on ? el("span", "hl", run) : document.createTextNode(run));
    run = "";
  };
  [...text].forEach((ch, i) => {
    const h = hits.has(i + offset);
    if (h !== on) {
      flush();
      on = h;
    }
    run += ch;
  });
  flush();
  return span;
}

function renderQuick() {
  const box = $("quick-list");
  box.replaceChildren();
  const { list } = quickItems();
  quickSel = Math.min(quickSel, Math.max(0, list.length - 1));
  let shownRecent = false, shownRest = false;
  list.forEach((it, i) => {
    if (it.recent && !shownRecent) {
      box.append(el("div", "sep", "abiertos recientemente"));
      shownRecent = true;
    } else if (!it.recent && shownRecent && !shownRest) {
      box.append(el("div", "sep", "ficheros"));
      shownRest = true;
    }
    const slash = it.path.lastIndexOf("/");
    const hits = new Set(it.hits);
    const r = el("div", "item" + (i === quickSel ? " sel" : ""));
    r.append(fileIcon(it.path), marked(it.path.slice(slash + 1), hits, slash + 1));
    if (slash > 0) r.append(Object.assign(marked(it.path.slice(0, slash), hits, 0), { className: "dirpart" }));
    r.onclick = () => {
      quickSel = i;
      quickGo();
    };
    box.append(r);
  });
  if (!list.length) box.append(el("div", "sep", "Sin coincidencias"));
  box.querySelector(".item.sel")?.scrollIntoView({ block: "nearest" });
}

function quickGo() {
  const { list, line } = quickItems();
  const it = list[quickSel];
  closeQuick();
  if (it) openPath(it.path, line);
}

async function openQuick() {
  if (!activeWs) return;
  $("quick-wrap").hidden = false;
  ($("quick-input") as HTMLInputElement).value = "";
  quickSel = 0;
  renderQuick();
  $("quick-input").focus();
  if (filesFor !== activeWs) {
    await loadFiles(true);
    renderQuick();
  }
}
function closeQuick() {
  $("quick-wrap").hidden = true;
  terms.get(activeTab ?? "")?.term.focus();
}
$("quick-input").oninput = () => {
  quickSel = 0;
  renderQuick();
};
$("quick-input").onkeydown = (e) => {
  const n = quickItems().list.length;
  if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) quickSel = Math.min(quickSel + 1, n - 1);
  else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) quickSel = Math.max(quickSel - 1, 0);
  else if (e.key === "Enter") return quickGo();
  else if (e.key === "Escape") return closeQuick();
  else return;
  e.preventDefault();
  renderQuick();
};
$("quick-wrap").onmousedown = (e) => {
  if (e.target === $("quick-wrap")) closeQuick();
};

type SideView = "explorer" | "search" | "changes" | "bots" | "tasks";
function sideView(v: SideView) {
  if ($("ws-view").classList.contains("no-side")) toggleSide();
  for (const k of ["explorer", "search", "changes", "bots", "tasks"] as SideView[]) {
    $("side-" + k).classList.toggle("on", k === v);
    $(k + "-pane").hidden = k !== v;
  }
  localStorage.setItem("sideView", v);
  if (v === "explorer") loadFiles();
  if (v === "bots") renderBots();
  if (v === "tasks") renderTasks();
  if (v === "search") {
    const input = $("search-input") as HTMLInputElement;
    input.focus();
    input.select();
  }
}
$("side-explorer").onclick = () => sideView("explorer");
$("side-search").onclick = () => sideView("search");
$("side-changes").onclick = () => sideView("changes");
$("side-bots").onclick = () => sideView("bots");
$("side-tasks").onclick = () => sideView("tasks");

// Agents set up by hand, bots and scheduled tasks (integrations.ts, bots.ts, tasks.ts).
setCtx({
  workspaces: () => allWs().map(({ f, w }) => ({ path: w.path, label: `${f.name} · ${w.branch}` })),
  activeWs: () => activeWs,
  termSize: () => {
    const t = activeTab ? terms.get(activeTab) : undefined;
    return t?.opened ? t.size() : { rows: 40, cols: 120 };
  },
  focusTab: async (ws, id) => {
    await reload();
    if (ws !== activeWs) selectWs(ws);
    showTab(id);
  },
  toast,
  confirm: confirmBox,
});
loadIntegrations().then(() => renderTabs());
initBots($("bots-pane"));
initTasks($("tasks-pane"));

// Drag the panel's left edge to resize it.
$("side-grip").onmousedown = (e) => {
  e.preventDefault();
  const grip = $("side-grip");
  grip.classList.add("drag");
  const move = (m: MouseEvent) => {
    const w = Math.max(220, Math.min(700, window.innerWidth - m.clientX));
    document.documentElement.style.setProperty("--side-w", `${w}px`);
    fitActive();
  };
  const up = () => {
    grip.classList.remove("drag");
    localStorage.setItem("sideW", getComputedStyle(document.documentElement).getPropertyValue("--side-w"));
    window.removeEventListener("mousemove", move);
    window.removeEventListener("mouseup", up);
  };
  window.addEventListener("mousemove", move);
  window.addEventListener("mouseup", up);
};
if (localStorage.getItem("sideW")) document.documentElement.style.setProperty("--side-w", localStorage.getItem("sideW")!);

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
  else if (k === "p" && !e.shiftKey) openQuick();
  else if (k === "k" || (k === "p" && e.shiftKey)) openPalette();
  else if (e.shiftKey && k === "f") sideView("search");
  else if (e.shiftKey && k === "e") sideView("explorer");
  else if (e.shiftKey && k === "g") sideView("changes");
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
  const sv = localStorage.getItem("sideView") as SideView | null;
  if (sv && sv !== "changes" && !$("ws-view").classList.contains("no-side")) {
    sideView(sv);
    terms.get(activeTab ?? "")?.term.focus();
  }
  refreshGit();
  loadUsage();
});
