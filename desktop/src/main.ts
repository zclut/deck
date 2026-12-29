// Deck desktop: the web view. Every terminal is an xterm.js fed by the
// daemon through the Rust backend (`src-tauri`); projects, tabs and git
// come from the same state and code the TUI uses.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { formatCombo, handleKey, keysFor, matches, registerAction } from "./keymap";
import { getSetting, loadSettings, onSettingChange, registerSettingsSection, renderSettings, setSetting } from "./settings";
import { ICON, registerSideView, renderActivityBar, sideViews } from "./activity";
import { loadUsage, renderStatus } from "./statusbar";
import { looker, setTold } from "./looks";
import { drawWithGpu, spaceLetters } from "./gpu";
import { decorate, emptyDirs, initFileOps, isEditing, setEmptyDirs, menuItems } from "./fileops";
import "./automation.css";
import { setCtx } from "./ext";
import { coversTemplate, iconForKind, integrations, loadIntegrations, menuEntries, openAgentsEditor } from "./integrations";
import { initBots, renderBots } from "./bots";
import { initTasks, renderTasks } from "./tasks";
import { initNewWorkspace, openNewWorkspace } from "./newws";
import { urlLinks } from "./links";
import { ICON_NAMES, PROJECT_COLORS, projectIcon } from "./projecticon";
import { installDropdowns } from "./dropdown";
import { syncLang, t, translateStatic } from "./i18n";
import { forgetPreview, PREVIEW_EXTS, previewDirty, previewKind, refreshPreview, renderPreview } from "./preview";
import { keepImage, pastedImages } from "./images";
import { chatShown, chatState, forgetChat, initChat, resetViews, setView, showChat, viewOf, type AgentView } from "./chat";
import "./chat.css";
import { backToConsoles, drawConsoles, initConsoles, renderConsoles, saveUses, used, type ConsoleRow } from "./consoles";
import { drawInbox, initInbox, renderInbox, type InboxAgent } from "./inbox";
import "./inbox.css";
import { initEditor, loadThemes, vimBackground } from "./editor";
import { fileSymbol, folderSymbol, symbolsOn } from "./symbols";
import { agentNews, initNotify } from "./notify";
import { closeActiveDiff, diffActive, diffTabs, initScm, leaveDiff, refreshScm } from "./scm";

// In development, page errors go to the terminal running `cargo tauri dev`.
if (import.meta.env.DEV) {
  const send = (msg: string) => invoke("dev_log", { msg }).catch(() => {});
  window.addEventListener("error", (e) => send(`${e.message} @ ${e.filename}:${e.lineno}`));
  window.addEventListener("unhandledrejection", (e) => send(`unhandled: ${e.reason?.stack ?? e.reason}`));
  send("page loaded");
  // Which element a click in a modal reaches (to find what eats them).
  const who = (n: EventTarget | null) => {
    const e = n as HTMLElement | null;
    return e?.tagName ? `${e.tagName.toLowerCase()}${e.id ? "#" + e.id : ""}${e.className && typeof e.className === "string" ? "." + e.className.split(" ").join(".") : ""}` : String(n);
  };
  for (const type of ["mousedown", "mouseup", "click"])
    window.addEventListener(type, (e) => {
      const m = e as MouseEvent;
      if (!document.querySelector(".bot-wrap, .nw-modal")) return;
      send(`${type} target=${who(m.target)} "${(m.target as HTMLElement)?.textContent?.slice(0, 20)}" modals=${document.querySelectorAll(".overlay:not([hidden])").length}`);
      if (type === "click") setTimeout(() => send(`  after click: modals=${document.querySelectorAll(".overlay:not([hidden])").length} wraps=${document.querySelectorAll(".bot-wrap").length}`), 150);
    }, true);
}

installDropdowns();
translateStatic();
syncLang();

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
  /// The agent whose conversation can be shown as a chat ("claude", "codex").
  chat?: string | null;
  /// That agent was typed in a console: it is only there while it runs.
  typed?: boolean;
}
interface WsInfo {
  name: string;
  branch: string;
  path: string;
  worktree: boolean;
  /// The branch it came from, and how many commits each has of its own.
  base?: string | null;
  gap?: [number, number] | null;
  missing: boolean;
  activeTab: number;
  tabs: TabInfo[];
}
interface FolderInfo { name: string; path: string; workspaces: WsInfo[] }
interface ProjectInfo { name: string; icon?: string | null; color?: string | null; group?: string | null; collapsed: boolean; folders: FolderInfo[] }
interface Tree { projects: ProjectInfo[]; active: number; templates: { label: string; kind: string }[] }
interface Change { section: string; path: string; orig: string | null; mark: string; added: number | null; removed: number | null }

// ── state ───────────────────────────────────────────────────────────────

let tree: Tree = { projects: [], active: 0, templates: [] };
let activeWs: string | null = localStorage.getItem("ws");
let activeTab: string | null = null;
/// The page shown in the main area instead of a terminal (Ajustes…), if any.
let activePage: string | null = null;
const openPages: string[] = [];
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

// Text size of every console: ⌘+, ⌘-, ⌘0 or ⌘ + scroll, kept in desktop.json.
const FONT = { normal: 13, min: 8, max: 32 };
let fontSize = FONT.normal;
let fontSave = 0;

function zoomConsoles(size: number, save = true) {
  size = Math.min(FONT.max, Math.max(FONT.min, Math.round(size)));
  if (size === fontSize) return;
  fontSize = size;
  for (const x of terms.values()) x.term.options.fontSize = size;
  // The ones not in view fit when they are shown.
  fitActive();
  if (!save) return;
  clearTimeout(fontSave);
  fontSave = window.setTimeout(() => setSetting("consoleFontSize", size === FONT.normal ? undefined : size).catch(toast), 400);
}

class Term {
  term: Terminal;
  fit = new FitAddon();
  box = el("div", "term-box");
  opened = false;
  attached = false;
  /// Stops drawing with the graphics card.
  private plain: (() => void) | null = null;

  constructor(public id: string) {
    this.box.style.height = "100%";
    this.term = new Terminal({
      fontFamily: getComputedStyle(document.documentElement).getPropertyValue("--mono"),
      fontSize,
      lineHeight: 1.15,
      theme: THEME,
      cursorBlink: true,
      allowProposedApi: true,
      macOptionIsMeta: false,
      scrollback: 5000,
      // OSC 8 links. xterm's own handler asks with confirm(), which the web
      // view doesn't have; it only passes http(s) ones.
      linkHandler: { activate: (_e, uri) => openUrl(uri) },
    });
    this.term.loadAddon(this.fit);
    this.term.registerLinkProvider(urlLinks(this.term, openUrl));
    this.term.onData((data) => {
      this.wake();
      send(this.id, data, false);
    });
    this.wake();
    // Before xterm, which would paste an empty text.
    this.box.addEventListener("paste", (e) => {
      const files = pastedImages(e);
      if (files.length) this.pasteImages(files);
    }, true);
    this.term.onBinary((data) => send(this.id, data, true));
    this.term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      // Option+Tab: the same ESC+Tab a terminal sends (zsh autosuggest-accept).
      if (e.altKey && e.key === "Tab") {
        send(this.id, "\x1b\t", false);
        e.preventDefault();
        return false;
      }
      // ⌘ shortcuts belong to the app, except copy/paste/select all; so do
      // keys the user bound to an app action.
      if (matches(e)) return false;
      if (e.metaKey && !["c", "v", "a"].includes(e.key.toLowerCase())) return false;
      return true;
    });
  }

  private rest = 0;
  /// The cursor blinks while the console is used, then stays lit: each blink
  /// wakes up the window.
  private wake() {
    clearTimeout(this.rest);
    if (!this.term.options.cursorBlink) this.term.options.cursorBlink = true;
    this.rest = window.setTimeout(() => (this.term.options.cursorBlink = false), 15_000);
  }

  /// Each image goes as a paste of its path, which agents turn into it.
  private async pasteImages(files: File[]) {
    try {
      for (const f of files) {
        this.term.paste((await keepImage(f)).path);
        await new Promise((r) => setTimeout(r, 300));
      }
    } catch (e) {
      toast(e);
    }
  }

  /// With a theme in vim, its background fills the console's edges too.
  paint(bg: string | null) {
    const want = bg ?? THEME.background;
    if (this.term.options.theme?.background !== want) this.term.options.theme = { ...THEME, background: want };
    this.box.style.setProperty("--edge", want);
  }

  mount(parent: HTMLElement) {
    if (this.box.parentElement !== parent) parent.appendChild(this.box);
    if (!this.opened) {
      this.term.open(this.box);
      this.opened = true;
      this.term.textarea?.addEventListener("focus", () => this.wake());
      this.watchScroll();
    }
    // Only the console in view: each one takes memory of the card.
    if (getSetting("consoleGpu") !== false) {
      this.plain ??= drawWithGpu(this.term, () => {
        this.plain = null;
        fitActive();
      });
    } else this.unmount(false);
  }

  /// Before measuring how many letters fit.
  space() {
    if (this.plain) spaceLetters(this.term);
  }

  /// Out of the page.
  unmount(remove = true) {
    this.plain?.();
    this.plain = null;
    if (remove) this.box.remove();
  }

  /// At the last line, and stays there as more comes, until the user
  /// scrolls up.
  follow = true;
  private userScroll = 0;

  /// Only the user's own scrolling changes `follow`: the browser also moves
  /// the element when it leaves the page or its contents shrink.
  private watchScroll() {
    const v = this.box.querySelector<HTMLElement>(".xterm-viewport")!;
    const user = () => {
      this.userScroll = Date.now();
      requestAnimationFrame(() => this.noteScroll());
    };
    this.box.addEventListener("wheel", user, { passive: true });
    this.box.addEventListener("keydown", user);
    this.box.addEventListener("pointermove", (e) => e.buttons && user());
    this.box.addEventListener("pointerdown", user);
    v.addEventListener("scroll", () => {
      if (Date.now() - this.userScroll < 400) requestAnimationFrame(() => this.noteScroll());
    });
    this.term.onWriteParsed(() => {
      const b = this.term.buffer.active;
      if (this.follow && b.viewportY < b.baseY) this.toEnd();
    });
  }

  private noteScroll() {
    const b = this.term.buffer.active;
    this.follow = b.viewportY >= b.baseY;
  }

  /// Scroll to the last line, now and once the page is laid out. Out of the
  /// page xterm can't measure, so its scroll area keeps the height it had:
  /// it is made to measure again, or the end would be the old one.
  toEnd() {
    this.follow = true;
    const go = () => {
      if (!this.follow) return;
      this.term.scrollToBottom();
      const v = this.box.querySelector(".xterm-viewport");
      if (!v || !this.box.offsetParent) return;
      const core = (this.term as unknown as { _core?: { viewport?: { syncScrollArea(now: boolean): void } } })._core;
      core?.viewport?.syncScrollArea(true);
      v.scrollTop = v.scrollHeight;
    };
    go();
    requestAnimationFrame(go);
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
  invoke("input", { id, data, binary }).catch(toast);
}

/// Open a web link of a console in the browser.
function openUrl(url: string) {
  if (/^https?:\/\//i.test(url)) invoke("open_file", { path: url }).catch(toast);
}

const b64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

// ── helpers ─────────────────────────────────────────────────────────────

function allWs(): { p: ProjectInfo; f: FolderInfo; w: WsInfo }[] {
  return tree.projects.flatMap((p) => p.folders.flatMap((f) => f.workspaces.map((w) => ({ p, f, w }))));
}
/// The workspace of `repo` on `branch`.
function wsOn(repo: string, branch: string): string | null {
  return allWs().find((x) => x.f.path === repo && !x.w.missing && x.w.branch === branch)?.w.path ?? null;
}
function currentWs(): WsInfo | undefined {
  return allWs().find((x) => x.w.path === activeWs)?.w;
}
/// Marks the row of what holds the active workspace: brighter and, when it
/// `hides` it (folded), as the selected row, telling which one it is.
function markHere(row: HTMLElement, projects: ProjectInfo[], hides: boolean, folder?: FolderInfo) {
  const at = allWs().find((x) => x.w.path === activeWs);
  const here = !!at && projects.includes(at.p) && (!folder || folder === at.f);
  row.classList.toggle("here", here);
  row.classList.toggle("sel", here && hides);
  row.querySelector(".where")?.remove();
  if (!here || !hides) return;
  const name = at.w.worktree ? at.w.branch : at.w.name;
  const e = el("span", "where", row.classList.contains("project-name") || folder ? name : at.p.name);
  e.title = `${t("You are here", "Estás aquí")}: ${at.p.name} › ${name}`;
  row.querySelector(".grow")!.after(e);
}

/// Unfolds what hides the active workspace and brings it into view.
function revealHere() {
  const at = allWs().find((x) => x.w.path === activeWs);
  if (!at) return;
  for (const k of [groupKey(at.p.group ?? ""), at.p.name, `${at.p.name}\n${at.f.path}`]) collapsed.delete(k);
  localStorage.setItem("collapsed", JSON.stringify([...collapsed]));
  renderTree();
  $("tree").querySelector(".row.ws.sel")?.scrollIntoView({ block: "center" });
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

/// What the agents among `tabs` are up to, for the row that holds them: one
/// needs the user, or some work (how many, in its title).
function busyMark(tabs: TabInfo[]): HTMLElement[] {
  const live = tabs.filter((x) => x.status === "running").map(agentOf);
  const n = (s: AgentState) => live.filter((x) => x === s).length;
  const out: HTMLElement[] = [];
  if (n("working")) {
    const e = el("span", "busy");
    e.title = n("working") > 1 ? t(`${n("working")} agents working`, `${n("working")} agentes trabajando`) : t("An agent is working", "Un agente está trabajando");
    out.push(e);
  }
  if (n("waiting")) {
    const e = el("span", "dot waiting");
    e.title = t("An agent needs you", "Un agente te necesita");
    out.push(e);
  }
  return out;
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

async function confirmBox(text: string, yes = t("Close", "Cerrar"), extra?: HTMLElement): Promise<boolean> {
  return (await askBox(text, { yes, extra })) === "yes";
}

/// A question with one or two answers. Esc and Cancel: null. With `alt`,
/// `yes` is the safe answer and `alt` the one that loses something.
function askBox(text: string, o: { yes: string; alt?: string; extra?: HTMLElement; cancel?: boolean }): Promise<"yes" | "alt" | null> {
  return new Promise((resolve) => {
    $("confirm-text").textContent = text;
    $("confirm").querySelector(".confirm-extra")?.remove();
    if (o.extra) {
      o.extra.classList.add("confirm-extra");
      $("confirm-text").after(o.extra);
    }
    $("confirm-yes").textContent = o.yes;
    $("confirm-yes").className = o.alt ? "primary" : "danger";
    $("confirm-alt").textContent = o.alt ?? "";
    $("confirm-alt").hidden = !o.alt;
    $("confirm-no").hidden = o.cancel === false;
    $("confirm-wrap").hidden = false;
    const done = (v: "yes" | "alt" | null) => {
      $("confirm-wrap").hidden = true;
      window.removeEventListener("keydown", key, true);
      resolve(v);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") done(null);
      if (e.key === "Enter") {
        e.preventDefault();
        done("yes");
      }
      e.stopPropagation();
    };
    window.addEventListener("keydown", key, true);
    $("confirm-yes").onclick = () => done("yes");
    $("confirm-alt").onclick = () => done("alt");
    $("confirm-no").onclick = () => done(null);
  });
}

/// Before closing `tabs`: if vim has unsaved changes in any, save them,
/// discard them or don't close (false).
async function settleEditors(tabs: { id: string; kind: string }[]): Promise<boolean> {
  const ids = tabs.filter((x) => x.kind === "editor").map((x) => x.id);
  if (!ids.length) return true;
  try {
    const dirty = await invoke<[string, string][]>("editor_unsaved", { ids });
    if (!dirty.length) return true;
    const names = dirty.map(([, n]) => n).join(", ");
    // Saving by itself: what was typed in the last second too.
    const a = getSetting("autosave") ? "yes" : await askBox(t(`Save the changes in ${names} before closing?`, `¿Guardar los cambios de ${names} antes de cerrar?`), {
      yes: t("Save", "Guardar"),
      alt: t("Don't save", "No guardar"),
    });
    if (!a) return false;
    for (const [id] of dirty) await invoke(a === "yes" ? "editor_save" : "editor_discard", { id });
    return true;
  } catch (e) {
    toast(e);
    return false;
  }
}

/// Start (or attach to) a tab. If its last vim died with unsaved changes,
/// ask first whether to recover them.
async function startTab(cmd: "open_tab" | "restart_tab", id: string, rows: number, cols: number) {
  if (findTab(id)?.t.kind === "editor") {
    const left = await invoke<{ file: string; newer: boolean } | null>("editor_left", { id });
    if (left) {
      const a = await askBox(
        t(`${left.file} was closed with unsaved changes. Recover them?`, `${left.file} se cerró con cambios sin guardar. ¿Recuperarlos?`) +
          (left.newer ? t(" The file has changed since then.", " El fichero ha cambiado desde entonces.") : ""),
        { yes: t("Recover", "Recuperar"), alt: t("Discard", "Descartar"), cancel: false },
      );
      await invoke("editor_recover", { id, keep: a !== "alt", rows, cols });
      if (a !== "alt") return void reload();
    }
  }
  await invoke(cmd, { id, rows, cols });
  // It runs now: the sidebar shows it at once, not at the next look.
  if (findTab(id)?.t.status !== "running") reload();
}

// ── sidebar ─────────────────────────────────────────────────────────────

function renderTree() {
  if (renaming || sorting) return;
  drawListTitle();
  const root = $("tree");
  root.replaceChildren();
  const drawProject = (p: ProjectInfo, pi: number) => {
    const box = el("div", "project");
    box.dataset.index = String(pi);
    const head = el("div", "row project-name");
    const folded = collapsed.has(p.name);
    head.append(chevron(!folded));
    head.setAttribute("aria-expanded", String(!folded));
    if (p.icon || p.color) head.append(projectIcon(p.icon, p.color));
    const label = el("span", "grow", p.name);
    if (p.color) label.style.color = p.color;
    head.append(label);
    markHere(head, [p], folded);
    // A project's only folder has no row: its workspaces hang from the
    // project, whose menu takes the folder's entries.
    const only = p.folders.length === 1;
    if (only) {
      box.classList.add("one-folder");
      head.title = p.folders[0].path;
    }
    const addF = el("button", "row-btn", "+");
    addF.title = t(`Add folder to “${p.name}”`, `Añadir carpeta a «${p.name}»`);
    addF.onclick = (e) => {
      e.stopPropagation();
      addFolder(pi);
    };
    head.append(addF, moreBtn((x, y) => projectMenu(x, y, pi, head)));
    head.oncontextmenu = (e) => {
      e.preventDefault();
      projectMenu(e.clientX, e.clientY, pi, head);
    };
    head.append(...busyMark(p.folders.flatMap((f) => f.workspaces.flatMap((w) => w.tabs))));
    head.onclick = () => {
      fold(p.name, !folded);
    };
    dragSort(head, box, root, () => arrange(dropped(root)));
    box.append(head);
    if (!folded) {
      for (const f of p.folders) {
        const fr = el("div", "row folder");
        const key = `${p.name}\n${f.path}`;
        const shut = !only && collapsed.has(key);
        fr.append(chevron(!shut), el("span", "grow", f.name));
        fr.setAttribute("aria-expanded", String(!shut));
        if (shut) markHere(fr, [p], true, f);
        fr.onclick = () => fold(key, !shut);
        const nw = el("button", "row-btn", "+");
        nw.title = t("New workspace (branch) in this folder", "Nuevo workspace (rama) en esta carpeta");
        nw.onclick = (e) => {
          e.stopPropagation();
          openNewWorkspace(f.path);
        };
        const fi = p.folders.indexOf(f);
        if (shut) fr.append(...busyMark(f.workspaces.flatMap((w) => w.tabs)));
        fr.append(nw, moreBtn((x, y) => folderMenu(x, y, pi, fi, fr)));
        fr.oncontextmenu = (e) => {
          e.preventDefault();
          folderMenu(e.clientX, e.clientY, pi, fi, fr);
        };
        fr.title = f.path;
        if (!only) box.append(fr);
        if (shut) continue;
        // Each under the one it came from, while that one is open.
        const drawWs = (w: WsInfo, i: number, list: WsInfo[]): HTMLElement => {
          // The files open are in the tab bar, not here.
          const running = w.tabs.filter((t) => t.status === "running" && t.kind !== "editor");
          const open = running.length > 0 && listOpen(w.path);
          const branch = el("div", "branch" + (i ? "" : " first") + (i === list.length - 1 ? " last" : ""));
          const r = el("div", "row ws" + (w.path === activeWs ? " sel" : "") + (w.missing ? " missing" : ""));
          r.title = w.path;
          r.append(branchNode(w, running, open), el("span", "grow", w.worktree ? w.branch : w.name));
          if (w.base && w.gap) r.append(...gapMark(w.base, w.gap));
          r.append(...portChips(w.path));
          if (running.length && !open) r.append(consoleChips(w, running));
          // Again on the open one: its consoles are listed or not.
          r.onclick = () => {
            if (w.path !== activeWs) return selectWs(w.path);
            if (!running.length) return;
            listConsoles(w.path, !open);
            renderTree();
          };
          const plus = el("button", "row-btn", "+");
          plus.title = t("New agent or console here", "Nuevo agente o consola aquí");
          plus.onclick = (e) => {
            e.stopPropagation();
            // The row is drawn again when its workspace is selected.
            const at = plus.getBoundingClientRect();
            selectWs(w.path);
            templateMenu({ getBoundingClientRect: () => at });
          };
          if (!w.missing) r.append(plus);
          r.append(moreBtn((x, y) => wsMenu(x, y, f.path, w)));
          r.oncontextmenu = (e) => {
            e.preventDefault();
            wsMenu(e.clientX, e.clientY, f.path, w);
          };
          branch.append(r);
          if (open) branch.append(...consoleRows(w, running));
          const kids = childrenOf(f, w);
          if (kids.length) {
            const under = el("div", "kids");
            under.append(...kids.map(drawWs));
            branch.append(under);
          }
          return branch;
        };
        box.append(...childrenOf(f, null).map(drawWs));
      }
    }
    root.append(box);
  };
  for (const [name, list] of grouped()) {
    if (name) root.append(groupRow(name, list, root));
    if (!collapsed.has(groupKey(name))) list.forEach((pi) => drawProject(tree.projects[pi], pi));
  }
  if (!tree.projects.length) {
    const empty = el("button", "lnav-new", t("+ New project", "+ Nuevo proyecto"));
    empty.onclick = () => addProject();
    root.append(empty);
  }
}

/// The workspaces of a folder that came from `parent`'s branch; null: those
/// whose origin isn't open (or that go round in a circle).
function childrenOf(f: FolderInfo, parent: WsInfo | null): WsInfo[] {
  const up = (w: WsInfo) => (w.base ? f.workspaces.find((x) => x !== w && x.branch === w.base) : undefined);
  const root = (w: WsInfo) => {
    const seen = new Set<WsInfo>();
    for (let x: WsInfo | undefined = up(w); x; x = up(x)) {
      if (x === w) return true;
      if (seen.has(x)) break;
      seen.add(x);
    }
    return !up(w);
  };
  return f.workspaces.filter((w) => (parent ? up(w) === parent && !root(w) : root(w)));
}

/// How far a branch is from the one it came from.
function gapMark(base: string, [ahead, behind]: [number, number]): HTMLElement[] {
  if (!ahead && !behind) return [];
  const e = el("span", "gap", [ahead ? `↑${ahead}` : "", behind ? `↓${behind}` : ""].filter(Boolean).join(" "));
  e.title = t(`From ${base}: ${ahead} commit(s) of its own, ${behind} of ${base} it doesn't have`, `Sale de ${base}: tiene ${ahead} commit(s) propios y le faltan ${behind} de ${base}`);
  return [e];
}

/// An arrow that points down when what it heads is open.
function chevron(open: boolean): HTMLElement {
  const c = el("span", "chev" + (open ? " open" : ""));
  c.innerHTML = `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M6 3.5 10.5 8 6 12.5"/></svg>`;
  return c;
}

// ── groups of projects ("Work", "Personal"…) ────────────────────────────

/// Its fold: no project's name starts like this.
const groupKey = (name: string) => `\n${name}`;

/// Projects (by index) as they are listed: the ones without a group first.
function grouped(): Map<string, number[]> {
  const all = new Map<string, number[]>([["", []]]);
  tree.projects.forEach((p, i) => {
    const g = p.group ?? "";
    if (!all.has(g)) all.set(g, []);
    all.get(g)!.push(i);
  });
  return all;
}

/// Save the order and the groups of every project.
async function arrange(groups: Map<string, number[]>) {
  const places = [...groups].flatMap(([group, list]) => list.map((index) => ({ index, name: tree.projects[index].name, group: group || null })));
  try {
    await invoke("projects_arrange", { places });
  } catch (e) {
    toast(e);
  }
  await reload();
  renderTree();
}

/// The groups as the sidebar shows them after dragging something in it. A
/// project belongs to the header above it.
function dropped(root: HTMLElement): Map<string, number[]> {
  const before = grouped();
  const rows = [...root.children] as HTMLElement[];
  const now = new Map<string, number[]>([["", []]]);
  let at = "";
  for (const r of rows) {
    if (r.dataset.group) now.set((at = r.dataset.group), []);
    else if (r.dataset.index) now.get(at)!.push(Number(r.dataset.index));
  }
  // Those in folded groups are not on screen.
  const placed = new Set([...now.values()].flat());
  for (const [g, list] of before) now.get(g)?.push(...list.filter((i) => !placed.has(i)));
  return now;
}

/// The headers alone were moved: each one with its own projects.
function groupsDropped(root: HTMLElement): Map<string, number[]> {
  const before = grouped();
  const names = ([...root.children] as HTMLElement[]).flatMap((r) => r.dataset.group ?? []);
  return new Map(["", ...names].map((g) => [g, before.get(g) ?? []]));
}

function groupRow(name: string, list: number[], root: HTMLElement): HTMLElement {
  const shut = collapsed.has(groupKey(name));
  const r = el("div", "row group-name");
  r.dataset.group = name;
  r.setAttribute("aria-expanded", String(!shut));
  r.append(chevron(!shut), el("span", "grow", name));
  if (shut) markHere(r, list.map((i) => tree.projects[i]), true);
  const tabs = list.flatMap((i) => tree.projects[i].folders.flatMap((f) => f.workspaces.flatMap((w) => w.tabs)));
  if (shut) r.append(...busyMark(tabs));
  if (shut) r.append(el("span", "muted", String(list.length)));
  const all = el("button", "lsec-btn");
  all.innerHTML = FOLD_ICON;
  all.title = t(`Fold or unfold the projects of “${name}”`, `Plegar o desplegar los proyectos de «${name}»`);
  all.onclick = (e) => {
    e.stopPropagation();
    foldAll(name);
  };
  const add = el("button", "lsec-btn", "+");
  add.title = t(`New project in “${name}”`, `Nuevo proyecto en «${name}»`);
  add.onclick = (e) => {
    e.stopPropagation();
    addProject(name);
  };
  const menu = (x: number, y: number) => popMenu(x, y, [
    [t("Rename", "Renombrar"), () => renameGroup(name)],
    [t("New project here…", "Nuevo proyecto aquí…"), () => addProject(name)],
    null,
    [t("Ungroup (keeps its projects)", "Deshacer grupo (conserva sus proyectos)"), () => {
      const g = grouped();
      g.set("", [...g.get("")!, ...(g.get(name) ?? [])]);
      g.delete(name);
      arrange(g);
    }],
  ]);
  r.append(moreBtn(menu), all, add);
  r.title = name;
  r.oncontextmenu = (e) => {
    e.preventDefault();
    menu(e.clientX, e.clientY);
  };
  r.onclick = () => fold(groupKey(name), !shut);
  dragSort(r, r, root, () => arrange(groupsDropped(root)));
  return r;
}

function renameGroup(name: string) {
  const row = [...$("tree").children].find((x) => (x as HTMLElement).dataset.group === name) as HTMLElement | undefined;
  if (!row) return;
  renameInline(row, name, async (to) => {
    const g = new Map<string, number[]>();
    for (const [k, list] of grouped()) g.set(k === name ? to : k, [...(g.get(k === name ? to : k) ?? []), ...list]);
    if (collapsed.delete(groupKey(name))) collapsed.add(groupKey(to));
    localStorage.setItem("collapsed", JSON.stringify([...collapsed]));
    await arrange(g);
  });
}

/// Move project `pi` to the end of a group ("": none).
async function putInGroup(pi: number, name: string) {
  const g = grouped();
  for (const [k, list] of g) g.set(k, list.filter((i) => i !== pi));
  g.set(name, [...(g.get(name) ?? []), pi]);
  collapsed.delete(groupKey(name));
  await arrange(g);
}

function groupMenu(x: number, y: number, pi: number) {
  const now = tree.projects[pi]?.group ?? "";
  const names = [...grouped().keys()].filter(Boolean);
  popMenu(x, y, [
    ...names.map((n): [string, () => void] => [n === now ? `✓ ${n}` : n, () => n !== now && putInGroup(pi, n)]),
    ...(names.length ? [null] : []),
    [t("New group…", "Nuevo grupo…"), async () => {
      const base = t("New group", "Nuevo grupo");
      let name = base;
      for (let i = 2; names.includes(name); i++) name = `${base} ${i}`;
      await putInGroup(pi, name);
      renameGroup(name);
    }],
    ...(now ? [[t("Without group", "Sin grupo"), () => putInGroup(pi, "")] as [string, () => void]] : []),
  ]);
}

/// Close or open a project (its name) or a folder ("project\npath").
function fold(key: string, shut: boolean) {
  shut ? collapsed.add(key) : collapsed.delete(key);
  localStorage.setItem("collapsed", JSON.stringify([...collapsed]));
  renderTree();
}

/// Close every project of a group ("": the ones without), or open them all
/// when they already are.
function foldAll(group: string) {
  const names = (grouped().get(group) ?? []).map((i) => tree.projects[i].name);
  // Out of sight, there is nothing to close: show them.
  const hidden = collapsed.delete(groupKey(group));
  const shut = !hidden && !names.every((n) => collapsed.has(n));
  for (const k of [...collapsed]) if (names.some((n) => k === n || k.startsWith(`${n}\n`))) collapsed.delete(k);
  if (shut) names.forEach((n) => collapsed.add(n));
  localStorage.setItem("collapsed", JSON.stringify([...collapsed]));
  renderTree();
}
const FOLD_ICON = `<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="m4.5 6 3.5-3.5L11.5 6M4.5 10l3.5 3.5 3.5-3.5"/></svg>`;

const listTitle = () => getSetting<string>("projectsTitle") || t("Projects", "Proyectos");

/// The heading of the projects without a group, with the name it was given.
function drawListTitle() {
  const head = $("tree-head"), shut = collapsed.has(groupKey(""));
  const list = (grouped().get("") ?? []).map((i) => tree.projects[i]);
  head.setAttribute("aria-expanded", String(!shut));
  head.querySelectorAll(".chev, .dot, .busy, .muted").forEach((e) => e.remove());
  head.prepend(chevron(!shut));
  if (shut) {
    const about = [el("span", "muted", String(list.length))];
    about.unshift(...busyMark(list.flatMap((p) => p.folders.flatMap((f) => f.workspaces.flatMap((w) => w.tabs)))));
    head.querySelector(".more")!.before(...about);
  }
  const label = $("tree-head").querySelector<HTMLElement>(".grow, .row-edit")!;
  const name = listTitle();
  markHere(head, shut ? list : [], shut);
  if (label.textContent === name && label.classList.contains("grow")) return;
  const now = el("span", "grow", name);
  now.title = name;
  now.ondblclick = renameList;
  label.replaceWith(now);
}
function renameList() {
  renameInline($("tree-head"), $("tree-head").querySelector(".grow")!.textContent!, (name) => setSetting("projectsTitle", name));
}
function listMenu(x: number, y: number) {
  popMenu(x, y, [
    [t("Rename", "Renombrar"), renameList],
    ...(getSetting("projectsTitle") ? [[t("Default name", "Nombre por defecto"), () => setSetting("projectsTitle", undefined).then(renderTree, toast)] as [string, () => void]] : []),
    null,
    [t("New project…", "Nuevo proyecto…"), () => addProject()],
  ]);
}

/// Workspaces whose list of consoles was opened or closed by hand; the rest
/// show it only while they are the active one.
const listed = new Map<string, boolean>(JSON.parse(localStorage.getItem("consolesListed") || "[]"));

function listConsoles(ws: string, open: boolean | null) {
  open === null ? listed.delete(ws) : listed.set(ws, open);
  localStorage.setItem("consolesListed", JSON.stringify([...listed]));
}

const listOpen = (ws: string) => listed.get(ws) ?? ws === activeWs;

function goToConsole(w: WsInfo, id: string) {
  selectWs(w.path);
  showTab(id);
  renderTree();
}

/// A branch is a node of its folder's line, like in a git graph, and its
/// consoles hang from it. The node tells what its agents are doing; a click
/// lists the consoles or not.
function branchNode(w: WsInfo, running: TabInfo[], open: boolean): HTMLElement {
  const states = running.map(agentOf);
  const state = (["waiting", "working", "done"] as const).find((s) => states.includes(s)) ?? (running.length ? "open" : "none");
  const n = el("button", `br-node ${state}`);
  n.append(el("i"));
  const what = { waiting: t("Needs you", "Te necesita"), working: t("Working", "Trabajando"), done: t("Finished", "Ha terminado"), open: t("Nothing pending", "Nada pendiente"), none: t("No consoles open", "Sin consolas abiertas") }[state];
  n.title = running.length ? `${what} · ${open ? t("hide its consoles", "ocultar sus consolas") : t("show its consoles", "ver sus consolas")}` : what;
  n.setAttribute("aria-label", n.title);
  if (running.length) {
    n.setAttribute("aria-expanded", String(open));
    n.onclick = (e) => {
      e.stopPropagation();
      listConsoles(w.path, !open);
      renderTree();
    };
  }
  return n;
}

/// Closed, a branch's consoles are icons in its own row: a click goes to one.
function consoleChips(w: WsInfo, running: TabInfo[]): HTMLElement {
  const box = el("span", "chips");
  // First the one that asks something, then the other agents.
  const rank = (x: TabInfo) => (agentOf(x) === "waiting" ? 2 : x.chat || agentOf(x) ? 1 : 0);
  const sorted = [...running].sort((a, b) => rank(b) - rank(a));
  const most = sorted.length > 3 ? 2 : 3;
  for (const x of sorted.slice(0, most)) {
    const b = el("button", "chip-c");
    b.title = tabTitle(x);
    b.setAttribute("aria-label", b.title);
    b.append(icon(x.kind));
    const s = agentOf(x);
    if (s && s !== "idle") b.append(dotFor(x));
    b.onclick = (e) => {
      e.stopPropagation();
      goToConsole(w, x.id);
    };
    box.append(b);
  }
  if (sorted.length > most) {
    const more = el("button", "chip-c more-c", `+${sorted.length - most}`);
    more.title = sorted.slice(most).map(tabTitle).join("\n");
    more.onclick = (e) => {
      e.stopPropagation();
      listConsoles(w.path, true);
      renderTree();
    };
    box.append(more);
  }
  return box;
}

function consoleRows(w: WsInfo, running: TabInfo[]): HTMLElement[] {
  return running.map((x) => {
    const r = el("button", "con" + (x.id === activeTab && w.path === activeWs && !activePage ? " on" : ""));
    r.title = tabTitle(x);
    r.append(icon(x.kind), el("span", "grow", tabTitle(x)));
    const s = agentOf(x);
    if (s && s !== "idle") r.append(dotFor(x));
    r.onclick = () => goToConsole(w, x.id);
    return r;
  });
}

// ── what the agents' conversations are called ───────────────────────────

let titles: Record<string, string> = {};

/// Only named after its agent ("claude", "claude·2").
const agentName = (x: TabInfo) => !!x.chat && new RegExp(`^${x.chat}([ ·]\\d+)?$`, "i").test(x.name);

/// A tab's name: its conversation's, unless it has one of its own (a bot).
function tabTitle(x: TabInfo): string {
  return ((x.typed || agentName(x)) && titles[x.id]) || x.name;
}

async function loadTitles() {
  const now = await invoke<Record<string, string>>("chat_titles").catch(() => titles);
  if (JSON.stringify(now) === JSON.stringify(titles)) return;
  titles = now ?? {};
  renderTree();
  renderTabs();
}

// ── ports in use ────────────────────────────────────────────────────────

interface Port { ws: string; port: number; program: string }
let ports: Port[] = [];

async function loadPorts() {
  const now = await invoke<Port[]>("ports_list").catch(() => ports);
  if (JSON.stringify(now) === JSON.stringify(ports)) return;
  ports = now ?? [];
  renderTree();
}

/// ":3000" beside the branch that has it open; more of them, in a menu.
function portChips(ws: string): HTMLElement[] {
  const mine = ports.filter((p) => p.ws === ws);
  if (!mine.length) return [];
  const go = (p: Port) => openUrl(`http://localhost:${p.port}`);
  const b = el("button", "port", `:${mine[0].port}` + (mine.length > 1 ? ` +${mine.length - 1}` : ""));
  b.title = mine.map((p) => `localhost:${p.port} · ${p.program}`).join("\n");
  b.onclick = (e) => {
    e.stopPropagation();
    if (mine.length === 1) return go(mine[0]);
    popMenu(e.clientX, e.clientY, mine.map((p) => [`:${p.port}  ${p.program}`, () => go(p)]));
  };
  return [b];
}

/// The "⋯" of a sidebar row; `open` gets where to show its menu.
function moreBtn(open: (x: number, y: number) => void): HTMLElement {
  const b = el("button", "row-btn more", "⋯");
  b.title = t("More options", "Más opciones");
  b.onclick = (e) => {
    e.stopPropagation();
    const r = b.getBoundingClientRect();
    open(r.left, r.bottom + 2);
  };
  return b;
}

/// A menu at (x, y) in the shared context-menu popup.
function popMenu(x: number, y: number, entries: ([string, () => void, string?] | null)[]) {
  const m = $("ctx");
  m.replaceChildren();
  for (const e of entries) {
    if (!e) {
      m.append(el("div", "fo-sep"));
      continue;
    }
    const [label, fn, cls] = e;
    const it = el("div", "item" + (cls ? " " + cls : ""));
    it.append(el("span", "", label));
    it.onclick = () => {
      m.hidden = true;
      fn();
    };
    m.append(it);
  }
  m.hidden = false;
  m.style.left = `${Math.min(x, window.innerWidth - m.offsetWidth - 4)}px`;
  m.style.top = `${Math.min(y, window.innerHeight - m.offsetHeight - 4)}px`;
}

/// Edit a row's name in place: ⏎ saves, Esc or leaving cancels.
/// A name is being typed in the sidebar: it must not be redrawn.
let renaming = false;
/// Something is being dragged to another place: the same.
let sorting = false;

function renameInline(row: HTMLElement, current: string, save: (name: string) => Promise<void>) {
  const label = row.querySelector<HTMLElement>(".grow");
  if (!label) return;
  const input = el("input", "row-edit") as HTMLInputElement;
  input.value = current;
  input.spellcheck = false;
  label.replaceWith(input);
  input.focus();
  input.select();
  renaming = true;
  let done = false;
  const finish = async (ok: boolean) => {
    if (done) return;
    done = true;
    renaming = false;
    const name = input.value.trim();
    if (ok && name && name !== current) {
      try {
        await save(name);
      } catch (e) {
        toast(e);
      }
    }
    await reload();
  };
  input.onclick = (e) => e.stopPropagation();
  input.onkeydown = (e) => {
    e.stopPropagation();
    if (e.key === "Enter") finish(true);
    else if (e.key === "Escape") finish(false);
  };
  // Still the active element: only the window lost the focus. Keep typing later.
  input.onblur = () => document.activeElement !== input && finish(true);
}

function wsMenu(x: number, y: number, repo: string, w: WsInfo) {
  popMenu(x, y, [
    ...(w.missing ? [] : [[t("New branch from here…", "Nueva rama desde aquí…"), () => openNewWorkspace(repo, { base: w.branch })], null] as ([string, () => void] | null)[]),
    [t("Show in Finder", "Mostrar en Finder"), () => invoke("reveal", { path: w.path }).catch(toast)],
    [t("Copy path", "Copiar ruta"), () => copy(w.path)],
    ...(w.worktree ? [null, [t("Delete workspace…", "Eliminar workspace…"), () => deleteWs(repo, w), "danger"] as [string, () => void, string]] : []),
  ]);
}

/// Delete a worktree workspace, like the TUI's X: never with uncommitted
/// changes; its branch only if asked and merged.
async function deleteWs(repo: string, w: WsInfo) {
  if (w.tabs.some((x) => x.status === "running" && agentOf(x) === "working")) {
    return toast(t(`An agent is working in ${w.branch}: not deleting it`, `Hay un agente trabajando en ${w.branch}: no lo borro`));
  }
  let info: { missing: boolean; changes: number; first: string | null };
  try {
    info = await invoke("workspace_check", { path: w.path });
  } catch (e) {
    return toast(e);
  }
  if (info.changes) {
    return toast(
      t(
        `${w.branch} has ${info.changes} uncommitted change(s) (${info.first}…): not deleting it`,
        `${w.branch} tiene ${info.changes} cambio(s) sin commit (${info.first}…): no lo borro`,
      ),
    );
  }
  let extra: HTMLElement | undefined;
  let alsoBranch: HTMLInputElement | undefined;
  if (!info.missing && w.branch) {
    extra = el("label", "confirm-check");
    alsoBranch = el("input") as HTMLInputElement;
    alsoBranch.type = "checkbox";
    extra.append(alsoBranch, el("span", "", t(`Also delete branch ${w.branch} (only if merged)`, `Borrar también la rama ${w.branch} (solo si está integrada)`)));
  }
  const alive = w.tabs.filter((x) => x.status === "running").length;
  const text = info.missing
    ? t(`The folder of ${w.branch} is gone. Remove it from the list?`, `La carpeta de ${w.branch} ya no existe. ¿Quitarlo de la lista?`)
    : t(
        `Delete the workspace ${w.branch}? Its folder ${w.path} is removed (it has no uncommitted changes).`,
        `¿Eliminar el workspace ${w.branch}? Se borra su carpeta ${w.path} (no tiene cambios sin commit).`,
      ) + (alive ? t(` ${alive} open console(s) will close.`, ` Se cerrarán ${alive} consola(s) abierta(s).`) : "");
  if (!(await confirmBox(text, t("Delete", "Eliminar"), extra))) return;
  if (!(await settleEditors(w.tabs))) return;
  try {
    const msg = await invoke<string>("workspace_delete", { repo, path: w.path, branch: alsoBranch?.checked ? w.branch : null });
    if (activeWs === w.path) activeWs = null;
    await reload();
    toast(msg);
  } catch (e) {
    toast(e);
  }
}

function projectMenu(x: number, y: number, pi: number, row: HTMLElement) {
  const p = tree.projects[pi];
  if (!p) return;
  popMenu(x, y, [
    [t("Rename", "Renombrar"), () => renameInline(row, p.name, async (name) => {
      await invoke("project_rename", { index: pi, name });
      for (const k of [...collapsed]) {
        if (k !== p.name && !k.startsWith(`${p.name}\n`)) continue;
        collapsed.delete(k);
        collapsed.add(name + k.slice(p.name.length));
      }
      localStorage.setItem("collapsed", JSON.stringify([...collapsed]));
    })],
    [t("Icon and color…", "Icono y color…"), () => styleMenu(x, y, pi)],
    [t("Group…", "Grupo…"), () => groupMenu(x, y, pi)],
    null,
    [t("Add folder…", "Añadir carpeta…"), () => addFolder(pi)],
    [t("New workspace…", "Nuevo workspace…"), () => openNewWorkspace((p.folders.find((f) => f.workspaces.some((w) => w.path === activeWs)) ?? p.folders[0])?.path, { among: p.folders.map((f) => f.path) })],
    ...(p.folders.length === 1
      ? ([
          null,
          [t("Reveal in Finder", "Mostrar en Finder"), () => invoke("reveal", { path: p.folders[0].path }).catch(toast)],
          [t("Copy path", "Copiar ruta"), () => copy(p.folders[0].path)],
        ] as ([string, () => void] | null)[])
      : []),
    null,
    [t("Remove project from Deck…", "Quitar proyecto de Deck…"), async () => {
      const alive = p.folders.flatMap((f) => f.workspaces).flatMap((w) => w.tabs).filter((t) => t.status === "running").length;
      const extra = alive ? t(` ${alive} open console(s) will be closed.`, ` Se cerrarán ${alive} consola(s) abierta(s).`) : "";
      if (!(await confirmBox(t(`Remove “${p.name}” from Deck? Its folders stay on disk.${extra}`, `¿Quitar «${p.name}» de Deck? Sus carpetas siguen en el disco.${extra}`), t("Remove", "Quitar")))) return;
      if (!(await settleEditors(p.folders.flatMap((f) => f.workspaces).flatMap((w) => w.tabs)))) return;
      try {
        await invoke("project_remove", { index: pi });
        await reload();
        toast(t(`“${p.name}” removed from Deck`, `«${p.name}» quitado de Deck`));
      } catch (e) {
        toast(e);
      }
    }, "danger"],
  ]);
}

/// Pick project `pi`'s icon (drawn, or any emoji) and color.
function styleMenu(x: number, y: number, pi: number) {
  const m = $("ctx");
  let icon = tree.projects[pi]?.icon ?? null;
  let color = tree.projects[pi]?.color ?? null;
  const save = async (next: { icon?: string | null; color?: string | null }) => {
    if (next.icon !== undefined) icon = next.icon;
    if (next.color !== undefined) color = next.color;
    draw();
    try {
      await invoke("project_style", { index: pi, icon, color });
    } catch (e) {
      toast(e);
    }
    await reload();
  };
  const draw = () => {
    const colors = el("div", "ps-colors");
    const none = el("button", "ps-color none" + (color ? "" : " on"));
    none.title = t("No color", "Sin color");
    none.onclick = () => save({ color: null });
    colors.append(none);
    for (const [hex, en, es] of PROJECT_COLORS) {
      const b = el("button", "ps-color" + (color === hex ? " on" : ""));
      b.style.setProperty("--c", hex);
      b.title = t(en, es);
      b.onclick = () => save({ color: hex });
      colors.append(b);
    }
    const icons = el("div", "ps-icons");
    for (const name of ICON_NAMES) {
      const b = el("button", "ps-icon" + (icon === name ? " on" : ""));
      b.append(projectIcon(name, color));
      b.onclick = () => save({ icon: name });
      icons.append(b);
    }
    const emoji = el("input", "ps-emoji") as HTMLInputElement;
    emoji.placeholder = t("Or an emoji…", "O un emoji…");
    emoji.title = t("⌃⌘Space opens the emoji picker", "⌃⌘Espacio abre el selector de emojis");
    emoji.value = icon && !ICON_NAMES.includes(icon) ? icon : "";
    emoji.onkeydown = (e) => {
      e.stopPropagation();
      if (e.key === "Enter") emoji.blur();
      if (e.key === "Escape") m.hidden = true;
    };
    emoji.onchange = () => save({ icon: emoji.value.trim() || null });
    const foot = el("div", "ps-foot");
    const clear = el("button", "", t("Remove icon", "Quitar icono"));
    clear.onclick = () => save({ icon: null });
    foot.append(emoji, clear);
    const box = el("div", "ps");
    box.append(el("div", "ps-t", "Color"), colors, el("div", "ps-t", t("Icon", "Icono")), icons, foot);
    m.replaceChildren(box);
  };
  draw();
  m.hidden = false;
  m.style.left = `${Math.min(x, window.innerWidth - m.offsetWidth - 4)}px`;
  m.style.top = `${Math.min(y, window.innerHeight - m.offsetHeight - 4)}px`;
}

function folderMenu(x: number, y: number, pi: number, fi: number, row: HTMLElement) {
  const f = tree.projects[pi]?.folders[fi];
  if (!f) return;
  popMenu(x, y, [
    [t("New workspace…", "Nuevo workspace…"), () => openNewWorkspace(f.path)],
    null,
    [t("Rename", "Renombrar"), () => renameInline(row, f.name, (name) => invoke("folder_rename", { project: pi, folder: fi, name }))],
    null,
    [t("Reveal in Finder", "Mostrar en Finder"), () => invoke("reveal", { path: f.path }).catch(toast)],
    [t("Copy path", "Copiar ruta"), () => copy(f.path)],
    null,
    [t("Remove folder from project…", "Quitar carpeta del proyecto…"), async () => {
      const alive = f.workspaces.flatMap((w) => w.tabs).filter((t) => t.status === "running").length;
      const extra = alive ? t(` ${alive} open console(s) will be closed.`, ` Se cerrarán ${alive} consola(s) abierta(s).`) : "";
      if (!(await confirmBox(t(`Remove “${f.name}” from the project? The folder and its worktrees stay on disk.${extra}`, `¿Quitar «${f.name}» del proyecto? La carpeta y sus worktrees siguen en el disco.${extra}`), t("Remove", "Quitar")))) return;
      if (!(await settleEditors(f.workspaces.flatMap((w) => w.tabs)))) return;
      try {
        await invoke("folder_remove", { project: pi, folder: fi });
        await reload();
      } catch (e) {
        toast(e);
      }
    }, "danger"],
  ]);
}

/// The tab to show on its own: the last one used, or another that is open.
/// Never one not started: showing it would start it.
function openTab(w?: WsInfo): string | null {
  const open = w?.tabs.filter((x) => x.status !== "stopped") ?? [];
  return (open.find((x) => x === w!.tabs[w!.activeTab]) ?? open[0])?.id ?? null;
}

function selectWs(path: string) {
  if (path === activeWs && !activePage) return;
  activeWs = path;
  localStorage.setItem("ws", path);
  const w = currentWs();
  activeTab = openTab(w);
  activePage = null;
  renderAll();
  refreshGit();
  filesFor = null;
  if (!$("explorer-pane").hidden) loadFiles();
  if (!$("search-pane").hidden) runSearch();
}

// ── tabs + terminal ─────────────────────────────────────────────────────

function renderTabs() {
  if (activeWs !== commandsWs) loadCommands();
  const bar = $("tabs");
  bar.replaceChildren();
  const w = currentWs();
  const tabs = w?.tabs ?? [];
  if (activeTab && !tabs.some((t) => t.id === activeTab)) activeTab = null;
  if (!activeTab) activeTab = openTab(w);
  tabs.forEach((t, i) => {
    const b = el("div", "tab" + (t.id === activeTab && !diffActive() ? " on" : ""));
    const title = tabTitle(t);
    b.title = title === t.name ? `${t.name}  ⌘${i + 1}` : `${title}\n${t.name}  ⌘${i + 1}`;
    const x = el("span", "x", "✕");
    x.onclick = (e) => {
      e.stopPropagation();
      closeTab(t.id);
    };
    b.append(t.kind === "editor" && symbolsOn() ? fileSymbol(t.name) : icon(t.kind), el("span", "nm", title), dotFor(t), x);
    b.onclick = () => showTab(t.id);
    middleClose(b, () => closeTab(t.id));
    dragTab(b, t.id);
    bar.append(b);
  });
  for (const id of openPages) {
    const p = PAGES[id];
    const b = el("div", "tab page" + (id === activePage ? " on" : ""));
    b.title = p.title;
    const x = el("span", "x", "✕");
    x.onclick = (e) => {
      e.stopPropagation();
      closePage(id);
    };
    const ic = el("span", "ico muted");
    ic.innerHTML = p.icon;
    b.append(ic, el("span", "", p.title), x);
    b.onclick = () => openPage(id);
    middleClose(b, () => closePage(id));
    bar.append(b);
  }
  if (activePage) bar.querySelectorAll(".tab:not(.page)").forEach((b) => b.classList.remove("on"));
  diffTabs(bar);
  $("term-empty").hidden = !!activeTab || !!activePage || diffActive();
  const file = tabs.find((t) => t.id === activeTab)?.file;
  if (file && !$("explorer-pane").hidden && file !== selPath && filesFor === activeWs) revealInExplorer(file);
  showTerm();
  agentsChanged();
}

/// Reorder terminal tabs by dragging them (with the mouse: HTML5 drag and
/// drop does not reach the page while Tauri takes file drops).
function dragTab(tab: HTMLElement, id: string) {
  tab.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest(".x")) return;
    const x0 = e.clientX;
    let dragging = false;
    const list = [...$("tabs").querySelectorAll<HTMLElement>(".tab:not(.page):not(.dtab)")];
    const from = list.indexOf(tab);
    if (from < 0) return;
    const rects = list.map((t) => t.getBoundingClientRect());
    const gap = from + 1 < rects.length ? rects[from + 1].left - rects[from].right : 2;
    const step = rects[from].width + gap;
    let dest = from;
    const move = (ev: MouseEvent) => {
      if (!dragging && Math.abs(ev.clientX - x0) < 5) return;
      if (!dragging) {
        dragging = true;
        tab.classList.add("dragging");
        document.body.classList.add("tab-dragging");
        list.forEach((t) => t !== tab && t.classList.add("shifting"));
      }
      // The tab follows the mouse inside the bar; the others make room.
      const min = rects[0].left - rects[from].left;
      const max = rects[rects.length - 1].right - rects[from].right;
      const dx = Math.max(min, Math.min(max, ev.clientX - x0));
      tab.style.transform = `translateX(${dx}px)`;
      // A neighbour swaps once the dragged tab's leading edge passes its
      // middle (the middle alone never passes the last tab's at the end).
      const left = rects[from].left + dx;
      const right = rects[from].right + dx;
      dest = 0;
      rects.forEach((r, i) => {
        const c = r.left + r.width / 2;
        if ((i < from && c < left) || (i > from && c < right)) dest++;
      });
      list.forEach((t, i) => {
        if (t === tab) return;
        const shift = from < i && i <= dest ? -step : dest <= i && i < from ? step : 0;
        t.style.transform = shift ? `translateX(${shift}px)` : "";
      });
    };
    const up = async () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      if (!dragging) return;
      document.body.classList.remove("tab-dragging");
      // The click that ends a drag must not also pick the tab.
      const eat = (c: MouseEvent) => c.stopPropagation();
      window.addEventListener("click", eat, { capture: true, once: true });
      setTimeout(() => window.removeEventListener("click", eat, { capture: true }), 0);
      const tabs = currentWs()?.tabs;
      if (tabs && dest !== from) tabs.splice(dest, 0, ...tabs.splice(from, 1));
      renderTabs();
      if (!tabs || dest === from) return;
      try {
        await invoke("move_tab", { id, to: dest });
      } catch (err) {
        toast(err);
      }
      reload();
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  });
}

/// Close on a middle click, like a browser's (and VS Code's) tabs.
function middleClose(tab: HTMLElement, close: () => void) {
  tab.onmousedown = (e) => {
    if (e.button === 1) e.preventDefault();
  };
  tab.onauxclick = (e) => {
    if (e.button !== 1) return;
    e.preventDefault();
    e.stopPropagation();
    close();
  };
}

function showTab(id: string) {
  leaveDiff();
  activeTab = id;
  activePage = null;
  invoke("select_tab", { id }).catch(() => {});
  renderTabs();
}

/// Put the active tab's terminal in the host and make sure it runs.
/// Consoles read by the page of agents, to know what they ask.
const read = new Set<string>();
let looking = "";
/// Tell which consoles are looked at: the others get their output later,
/// all together.
function tellLooking() {
  if (activePage !== "agents") read.clear();
  const ids = [...new Set([...(activeTab && !activePage ? [activeTab] : []), ...read])];
  const text = JSON.stringify(ids);
  if (text === looking) return;
  looking = text;
  invoke("looking_at", { ids }).catch(() => {});
}

function showTerm() {
  const host = $("term-host");
  for (const c of [...host.children] as HTMLElement[]) {
    if (activeTab && c.dataset.id === activeTab) continue;
    const old = terms.get(c.dataset.id ?? "");
    old ? old.unmount() : c.remove();
  }
  tellLooking();
  const bar = $("term-exited");
  bar.classList.remove("show");
  const wasHidden = host.hidden;
  const chat = !activePage && !diffActive() && activeTab && findTab(activeTab)?.t.chat ? activeTab : null;
  $("view-seg").hidden = !chat;
  if (chat) for (const v of ["chat", "term"]) $(`view-${v}`).classList.toggle("on", (viewOf(chat) === "chat") === (v === "chat"));
  $("term-host").hidden = !!activePage;
  $("page-host").hidden = !activePage;
  if (activePage) {
    const ph = $("page-host");
    if (ph.dataset.page !== activePage) {
      ph.dataset.page = activePage;
      PAGES[activePage].render(ph);
    } else if (activePage === "agents") drawInbox(); // not kept up to date while hidden
    else if (activePage === "consoles") backToConsoles();
    return showChat(null);
  }
  const info = activeTab ? findTab(activeTab) : undefined;
  if (!activeTab || !info) return showChat(null);
  if (document.hasFocus()) used(activeTab);
  const tm = termFor(activeTab);
  tm.box.dataset.id = activeTab;
  tm.paint(info.t.kind === "editor" ? vimBackground() : null);
  tm.box.style.transform = "";
  tm.box.style.width = "";
  // Out of the page (another tab, a page over it) the browser forgets how
  // far it was scrolled: come back at the end of the conversation.
  const back = wasHidden || tm.box.parentElement !== host;
  tm.mount(host);
  tm.term.options.disableStdin = false;
  lastSize = "";
  if (!tm.attached) {
    tm.attached = true;
    try {
      tm.fit.fit();
    } catch {}
    const { rows, cols } = tm.size();
    startTab("open_tab", activeTab, rows, cols)
      .then(() => {
        lastSize = "";
        fitActive();
      })
      .catch(toast);
  } else fitActive();
  if (back) tm.toEnd();
  if (info.t.status === "exited") {
    bar.replaceChildren(
      el("span", "", t(`Process exited (code ${info.t.code ?? 0}).`, `Proceso terminado (código ${info.t.code ?? 0}).`)),
      Object.assign(el("button", "primary", t("Restart", "Reiniciar")), { onclick: () => restart(info.t.id) }),
    );
    bar.classList.add("show");
  }
  // An agent that ended has its message and "Restart" in the console.
  showChat(chat && viewOf(chat) === "chat" && info.t.status !== "exited" ? chat : null);
  if (diffActive() || typingElsewhere()) return;
  const c = chatShown();
  c ? c.focus() : tm.term.focus();
}

/// True while a field outside the terminals has the keyboard (⌘P, ⌘K,
/// forms, renames): redraws must not steal it.
function typingElsewhere() {
  const a = document.activeElement as HTMLElement | null;
  if (!a || a.closest(".xterm")) return false;
  return a.matches("input, textarea, select, [contenteditable]") || !!a.closest(".overlay:not([hidden]), .popup:not([hidden])");
}

function restart(id: string) {
  const t = termFor(id);
  t.term.reset();
  const { rows, cols } = t.size();
  startTab("restart_tab", id, rows, cols)
    .then(() => reload())
    .catch(toast);
}

let lastSize = "";
function fitActive() {
  if (!activeTab || activePage) return;
  const t = terms.get(activeTab);
  if (!t || !t.opened) return;
  try {
    t.space();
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
// On a screen with other pixels, letters take another width.
const newScreen = () => {
  fitActive();
  matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change", newScreen, { once: true });
};
matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change", newScreen, { once: true });

// Sideways over a file in vim: xterm only passes up and down on, so this
// sends vim its "wheel left" and "wheel right" (six columns each).
let sideScroll = 0;
$("term-host").addEventListener("wheel", (e) => {
  const dx = e.shiftKey && !e.deltaX ? e.deltaY : e.deltaX;
  const tm = activeTab ? terms.get(activeTab) : undefined;
  if (!tm || e.metaKey || Math.abs(dx) <= Math.abs(e.shiftKey ? 0 : e.deltaY)) return;
  if (findTab(tm.id)?.t.kind !== "editor" || tm.term.modes.mouseTrackingMode === "none") return;
  e.preventDefault();
  e.stopPropagation();
  const r = tm.box.querySelector(".xterm-screen")!.getBoundingClientRect();
  const w = r.width / tm.term.cols;
  const at = (v: number, size: number, max: number) => Math.min(max, Math.max(1, Math.floor(v / size) + 1));
  const x = at(e.clientX - r.left, w, tm.term.cols), y = at(e.clientY - r.top, r.height / tm.term.rows, tm.term.rows);
  if (Math.sign(dx) !== Math.sign(sideScroll)) sideScroll = 0;
  sideScroll += e.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? dx : Math.sign(dx) * w * 6;
  const n = Math.trunc(sideScroll / (w * 6));
  if (!n) return;
  sideScroll -= n * w * 6;
  const b = n < 0 ? 66 : 67;
  // The way vim asked for: xterm knows it, but doesn't tell.
  const sgr = (tm.term as unknown as { _core: { coreMouseService: { activeEncoding: string } } })._core.coreMouseService.activeEncoding.startsWith("SGR");
  if (!sgr && Math.max(x, y) > 223) return;
  const one = sgr ? `\x1b[<${b};${x};${y}M` : `\x1b[M${String.fromCharCode(b + 32, x + 32, y + 32)}`;
  send(tm.id, one.repeat(Math.abs(n)), !sgr);
}, { capture: true, passive: false });

// ⌘ + scroll over a console: up is bigger. A step every so many pixels, so
// a trackpad doesn't jump; in the capture phase, before xterm scrolls.
let zoomScroll = 0;
$("term-host").addEventListener("wheel", (e) => {
  if (!e.metaKey) {
    zoomScroll = 0;
    return;
  }
  e.preventDefault();
  e.stopPropagation();
  const STEP = 30;
  zoomScroll += e.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? e.deltaY : Math.sign(e.deltaY) * STEP;
  const steps = Math.trunc(zoomScroll / STEP);
  if (!steps) return;
  zoomScroll -= steps * STEP;
  zoomConsoles(fontSize - steps);
}, { capture: true, passive: false });

async function newTab(label: string) {
  if (!activeWs) return;
  try {
    const id = await invoke<string>("new_tab", { path: activeWs, label });
    activeTab = id;
    await reload();
    showTab(id);
  } catch (e) {
    toast(e);
  }
}

// ── saved commands (config.toml's [[command]], shared with the TUI) ─────

interface SavedCmd { name: string; run: string; origin: Scope | "repo" }
type Scope = "global" | "project" | "folder";

async function runCommand({ name, origin }: Pick<SavedCmd, "name" | "origin">) {
  if (!activeWs) return;
  try {
    const id = await invoke<string>("command_tab", { path: activeWs, name, origin });
    activeTab = id;
    await reload();
    showTab(id);
  } catch (e) {
    toast(e);
  }
}

function placeMenu(m: HTMLElement, anchor: HTMLElement) {
  m.hidden = false;
  const r = anchor.getBoundingClientRect();
  m.style.top = `${r.bottom + 4}px`;
  m.style.left = `${Math.max(8, r.right - m.offsetWidth)}px`;
}

/// The active workspace's commands, in the user's order (the setting
/// "commandOrder"; new ones go last).
let commands: SavedCmd[] = [];
let commandsWarning: string | null = null;
let commandsWs: string | null = null;

async function loadCommands() {
  const ws = activeWs;
  commandsWs = ws;
  let list: SavedCmd[] = [];
  let warning: string | null = null;
  if (ws) {
    try {
      ({ commands: list, warning } = await invoke<{ commands: SavedCmd[]; warning: string | null }>("commands_list", { path: ws }));
    } catch (e) {
      toast(e);
    }
  }
  if (ws !== activeWs) return; // another one was opened meanwhile
  const order = getSetting<string[]>("commandOrder") ?? [];
  const at = (c: SavedCmd) => (order.indexOf(c.name) + order.length + 1) % (order.length + 1);
  // Not ordered by hand yet: the closest to this branch first.
  const near = (c: SavedCmd) => ["folder", "project", "repo", "global"].indexOf(c.origin);
  commands = list.map((c, i) => ({ c, i })).sort((x, y) => at(x.c) - at(y.c) || near(x.c) - near(y.c) || x.i - y.i).map((x) => x.c);
  commandsWarning = warning;
  drawFirstCommand();
}

/// The first one is a click away; the arrow has the rest.
function drawFirstCommand() {
  const c = commands[0];
  $("cmd-first").hidden = !c;
  // Its arrow has "New command…".
  $("cmd-btn").hidden = !!c;
  if (!c) return;
  const b = $("cmd-run");
  b.replaceChildren(el("span", "play", "▶"), el("span", "nm", c.name));
  b.title = c.run;
  b.onclick = () => runCommand(c);
}

async function saveCommandOrder(list: SavedCmd[]) {
  commands = list;
  drawFirstCommand();
  const names = [...new Set(list.map((c) => c.name))];
  // Those of other projects keep their place, after these.
  const rest = (getSetting<string[]>("commandOrder") ?? []).filter((n) => !names.includes(n));
  await setSetting("commandOrder", [...names, ...rest]).catch(toast);
}

/// Where a command can be used, as the active workspace sees it. A project's
/// only folder is the project itself.
function scopes(): [Scope, string][] {
  const x = allWs().find((x) => x.w.path === activeWs);
  if (!x) return [["global", t("All projects", "Todos los proyectos")]];
  return [
    ...(x.p.folders.length > 1 ? [["folder", t(`Folder ${x.f.name}`, `Carpeta ${x.f.name}`)] as [Scope, string]] : []),
    ["project", t(`Project ${x.p.name}`, `Proyecto ${x.p.name}`)],
    ["global", t("All projects", "Todos los proyectos")],
  ];
}

/// The "⋯" of a saved command: where it applies, or remove it.
function commandMenu(x: number, y: number, c: SavedCmd) {
  const change = async (to: Scope | null) => {
    try {
      await invoke("command_change", { path: activeWs, name: c.name, origin: c.origin, to });
    } catch (e) {
      return toast(e);
    }
    await loadCommands();
    if (to) commandsMenu($(commands.length ? "cmd-first" : "cmd-btn"));
  };
  popMenu(x, y, [
    ...scopes().map(([s, name]): [string, () => void] => [s === c.origin ? `✓ ${name}` : name, () => s !== c.origin && change(s)]),
    null,
    [t("Delete…", "Borrar…"), async () => {
      if (await confirmBox(t(`Delete the command “${c.name}” (${c.run})?`, `¿Borrar el comando «${c.name}» (${c.run})?`), t("Delete", "Borrar"))) change(null);
    }, "danger"],
  ]);
}

async function commandsMenu(anchor: HTMLElement) {
  if (!activeWs) return toast(t("Pick a workspace first", "Elige un workspace primero"));
  const m = $("menu");
  await loadCommands();
  m.replaceChildren();
  const where = new Map<string, string>([...scopes(), ["repo", ".deck.toml"]]);
  const rows = new Map<Element, SavedCmd>();
  const list = el("div", "cmd-list");
  for (const c of commands) {
    const it = el("div", "item");
    it.title = c.run;
    rows.set(it, c);
    it.append(el("span", "ico muted", "›"), el("span", "", c.name));
    it.append(el("span", "run", c.run), el("span", "sub", where.get(c.origin) ?? t("Folder", "Carpeta")));
    if (c.origin !== "repo") it.append(moreBtn((x, y) => commandMenu(x, y, c)));
    it.onclick = () => {
      m.hidden = true;
      runCommand(c);
    };
    dragSort(it, it, list, () => saveCommandOrder([...list.children].map((x) => rows.get(x)!)));
    list.append(it);
  }
  m.append(list);
  if (!commands.length) m.append(el("div", "menu-empty", t("No saved commands yet", "Aún no hay comandos guardados")));
  if (commands.length > 1) m.append(el("div", "menu-empty", t("Drag to reorder: the first one shows in the bar", "Arrastra para ordenar: el primero sale en la barra")));
  if (commandsWarning) m.append(el("div", "sep", commandsWarning));
  m.append(el("div", "sep"));
  const add = el("div", "item");
  add.append(el("span", "ico muted", "+"), el("span", "", t("New command…", "Nuevo comando…")));
  add.onclick = (e) => {
    e.stopPropagation();
    commandForm(anchor);
  };
  m.append(add);
  placeMenu(m, anchor);
}

/// Drag `it` by `handle` to another place in `list`; `drop` runs if it moved.
function dragSort(handle: HTMLElement, it: HTMLElement, list: HTMLElement, drop: () => void) {
  handle.onpointerdown = (down) => {
    if (down.button !== 0 || (down.target as HTMLElement).closest("button, input")) return;
    const start = [...list.children];
    let moved = false;
    const move = (e: PointerEvent) => {
      if (!moved && Math.abs(e.clientY - down.clientY) < 5) return;
      if (!moved) {
        moved = sorting = true;
        it.classList.add("dragging");
        document.body.classList.add("tab-dragging");
      }
      const view = list.getBoundingClientRect();
      if (e.clientY < view.top + 24) list.scrollTop -= 8;
      else if (e.clientY > view.bottom - 24) list.scrollTop += 8;
      const next = ([...list.children] as HTMLElement[]).find((x) => {
        const r = x.getBoundingClientRect();
        return x !== it && e.clientY < r.top + r.height / 2;
      });
      if ((next ?? null) !== it.nextElementSibling) list.insertBefore(it, next ?? null);
    };
    const up = () => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      removeEventListener("pointercancel", up);
      if (!moved) return;
      sorting = false;
      it.classList.remove("dragging");
      document.body.classList.remove("tab-dragging");
      // The click that ends the drag must not open or run anything.
      const stop = (e: Event) => {
        e.stopPropagation();
        e.preventDefault();
      };
      addEventListener("click", stop, { capture: true, once: true });
      setTimeout(() => removeEventListener("click", stop, true), 50);
      if ([...list.children].some((x, i) => x !== start[i])) drop();
      else setTimeout(renderTree, 60); // what changed meanwhile, after that click
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
    addEventListener("pointercancel", up);
  };
}

function commandForm(anchor: HTMLElement) {
  const m = $("menu");
  m.replaceChildren();
  const f = el("div", "cmd-form");

  const head = el("div", "cf-head");
  const badge = el("div", "cf-badge");
  badge.innerHTML = `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 5l7 7-7 7"/><path d="M13 19h6"/></svg>`;
  const txt = el("div");
  txt.append(el("div", "cf-title", t("New command", "Nuevo comando")), el("div", "cf-sub", t("Opens in a new tab of the workspace", "Se abre en una tab nueva del workspace")));
  head.append(badge, txt);

  const name = el("input") as HTMLInputElement;
  name.placeholder = "tests";
  const run = el("input") as HTMLInputElement;
  run.placeholder = "cargo test --workspace";
  run.spellcheck = name.spellcheck = false;
  const nameRow = el("label", "", t("Name", "Nombre"));
  nameRow.append(name);
  const shell = el("div", "cf-shell");
  shell.append(el("span", "", "$"), run);
  const runRow = el("label", "", t("Command", "Comando"));
  runRow.append(shell, el("span", "cf-hint", t("Runs in your shell: pipes, aliases and && work.", "Se ejecuta con tu shell: pipes, alias y && funcionan.")));

  // The project's, unless told otherwise.
  let scope: Scope = activeWs ? "project" : "global";
  const seg = el("div", "segc");
  const pick = scopes().map(([s, label]) => {
    const b = el("button", "", label);
    b.title = label;
    b.onclick = () => {
      scope = s;
      drawScope();
    };
    seg.append(b);
    return [s, b] as const;
  });
  const drawScope = () => pick.forEach(([s, b]) => b.classList.toggle("on", s === scope));
  drawScope();
  const scopeRow = el("div", "cf-scope");
  scopeRow.append(el("span", "", t("Available in", "Disponible en")), seg);

  const save = el("button", "primary") as HTMLButtonElement;
  save.append(t("Save and run", "Guardar y ejecutar"), el("kbd", "", "⏎"));
  const cancel = el("button", "");
  cancel.append(t("Cancel", "Cancelar"));
  cancel.title = "esc";
  const only = el("button", "") as HTMLButtonElement;
  only.append(t("Save", "Guardar"), el("kbd", "", "⌘⏎"));
  const sync = () => (save.disabled = only.disabled = !name.value.trim() || !run.value.trim());
  sync();
  const go = async (launch: boolean) => {
    if (save.disabled) return (name.value.trim() ? run : name).focus();
    try {
      await invoke("command_add", { path: activeWs, name: name.value, run: run.value, scope });
      m.hidden = true;
      await loadCommands();
      if (launch) runCommand({ name: name.value.trim(), origin: scope });
    } catch (e) {
      toast(e);
    }
  };
  save.onclick = () => go(true);
  only.onclick = () => go(false);
  cancel.onclick = () => (m.hidden = true);
  for (const i of [name, run]) {
    i.oninput = sync;
    i.onkeydown = (e) => {
      if (e.key === "Enter") i === name && !run.value.trim() ? run.focus() : go(!e.metaKey && !e.ctrlKey);
      else if (e.key === "Escape") m.hidden = true;
      e.stopPropagation();
    };
  }
  const foot = el("div", "cf-foot");
  foot.append(el("span", "grow", t("Saved in config.toml", "Guardado en config.toml")), cancel, only, save);

  f.append(head, nameRow, runRow, scopeRow, foot);
  m.append(f);
  placeMenu(m, anchor);
  name.focus();
}

$("cmd-btn").onclick = (e) => {
  e.stopPropagation();
  if (!activeWs) return toast(t("Pick a workspace first", "Elige un workspace primero"));
  commandForm($("cmd-btn"));
};
$("cmd-all").onclick = (e) => {
  e.stopPropagation();
  commandsMenu($("cmd-first"));
};
// config.toml may have been edited meanwhile, here or in the terminal app.
window.addEventListener("focus", () => activeWs && loadCommands());

async function closeTab(id: string) {
  await closeTabs([id]);
}
async function closeTabs(ids: string[]) {
  const infos = ids.map(findTab).filter((x) => !!x);
  if (!infos.length || !(await settleEditors(infos.map((x) => x.t)))) return;
  try {
    for (const { t: { id } } of infos) {
      await invoke("close_tab", { id });
      const t = terms.get(id);
      t?.unmount();
      t?.term.dispose();
      terms.delete(id);
      forgetChat(id);
      if (activeTab === id) activeTab = null;
    }
  } catch (e) {
    toast(e);
  }
  await reload();
}

function templateMenu(anchor: Pick<HTMLElement, "getBoundingClientRect">) {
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
  const file = el("div", "item");
  const fileIco = el("span", "ico muted");
  fileIco.innerHTML = ICON.files;
  file.append(fileIco, el("span", "", t("Open file…", "Abrir fichero…")), el("span", "k", keysFor("file.open").map(formatCombo)[0] ?? ""));
  file.onclick = () => {
    m.hidden = true;
    openFileDialog();
  };
  m.append(file);
  const cfg = el("div", "item");
  cfg.append(el("span", "ico muted", "⚙"), el("span", "", t("Set up agents…", "Configurar agentes…")));
  cfg.onclick = () => {
    m.hidden = true;
    openAgentsEditor();
  };
  m.append(cfg);
  const r = anchor.getBoundingClientRect();
  m.style.left = `${Math.min(r.left, window.innerWidth - 200)}px`;
  m.hidden = false;
  m.style.top = `${Math.max(8, Math.min(r.bottom + 4, window.innerHeight - m.offsetHeight - 8))}px`;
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
$("empty-open").onclick = (e) => {
  e.stopPropagation();
  templateMenu($("empty-open"));
};
$("new-tab").onclick = (e) => {
  e.stopPropagation();
  templateMenu($("new-tab"));
};

// ── side panel: changes + files ─────────────────────────────────────────

let changes: Change[] = [];
let gitInfo = { ws: "", branch: "", ahead: 0, behind: 0 };

// The Source Control view and the diff editor live in scm.ts.
initScm({
  ws: () => activeWs,
  toast,
  confirm: confirmBox,
  openIn: (branch) => {
    const repo = allWs().find((x) => x.w.path === activeWs)?.f.path;
    return repo ? wsOn(repo, branch) : null;
  },
  goTo: selectWs,
  ownWorkspace: (name, base) => openNewWorkspace(allWs().find((x) => x.w.path === activeWs)?.f.path, { name, base }),
  working: () => currentWs()?.tabs.filter((x) => x.status === "running" && agentOf(x) === "working").length ?? 0,
  openPath: (rel) => openPath(rel),
  fileIcon,
  onChanges: (list) => {
    changes = list;
    $("changes-count").textContent = changes.length ? String(changes.length) : "";
    if (!$("explorer-pane").hidden && filesFor === activeWs) renderExplorer();
  },
  renderTabs: () => {
    if (diffActive()) activePage = null;
    renderTabs();
  },
  onBranch: (b) => {
    gitInfo = b && activeWs ? { ws: activeWs, ...b } : { ws: activeWs ?? "", branch: "", ahead: 0, behind: 0 };
    updateStatus();
  },
});

async function refreshGit() {
  if (!activeWs) return;
  await refreshScm();
}

/// Commits or branches moved since the last look.
let commitsMoved = true;
let commitsAt = 0;
const gitSoon = looker(async () => {
  if (!activeWs) return;
  const commits = commitsMoved || Date.now() - commitsAt > 25_000;
  commitsMoved = false;
  if (commits) commitsAt = Date.now();
  await refreshScm(true, commits);
}, 3000, 30_000);
/// Also without the focus: Deck may be beside the editor being used.
const filesSoon = looker(async () => {
  await watchFiles();
  if (activePage?.startsWith("pv:")) await refreshPreview(activePage.slice(3));
}, 1500, 30_000);
const treeSoon = looker(() => reload(true), 4000, 60_000);
listen<{ files: boolean; git: boolean; tree: boolean }>("disk", ({ payload: d }) => {
  if (d.git) commitsMoved = true;
  if (d.files || d.git) {
    filesSoon();
    gitSoon();
  }
  if (d.tree) treeSoon();
});

// ── files: explorer, search, quick open (like VS Code) ──────────────────

let fileList: string[] = [];
let filesFor: string | null = null;
const marks = new Map<string, string>();

interface FNode { name: string; path: string; dir: boolean; kids: FNode[] }
/// What git ignores (folders end in "/"), other folders not read (`closed`)
/// and the entries of the unfolded ones among both (`kids`).
interface LeftOut { ignored: string[]; closed: string[]; kids: Record<string, string[]> }
let leftOut: LeftOut = { ignored: [], closed: [], kids: {} };
let root: FNode = { name: "", path: "", dir: true, kids: [] };
let expanded = new Set<string>();
let selPath: string | null = null;
let visible: { node: FNode; depth: number; ignored: boolean }[] = [];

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
  if (symbolsOn()) return fileSymbol(name);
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
  const seen = new Set<string>();
  const add = (f: string) => {
    if (f.endsWith("/")) return void dirOf(f.slice(0, -1));
    if (seen.has(f)) return;
    seen.add(f);
    const i = f.lastIndexOf("/");
    dirOf(i < 0 ? "" : f.slice(0, i)).kids.push({ name: f.slice(i + 1), path: f, dir: false, kids: [] });
  };
  for (const d of emptyDirs()) dirOf(d);
  fileList.forEach(add);
  leftOut.ignored.forEach(add);
  for (const d of leftOut.closed) dirOf(d);
  for (const [dir, names] of Object.entries(leftOut.kids)) for (const n of names) add(`${dir}/${n}`);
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

/// The mark of what the tree shows, to be given only something new.
let filesMark: string | null = null;
interface Look { files: string[]; left: LeftOut; empty: string[] }
const lookFiles = (ws: string, open: string[], known: string | null) => invoke<[string, Look] | null>("fs_look", { ws, open, known });
function takeFiles([mark, look]: [string, Look]) {
  filesMark = mark;
  fileList = look.files;
  leftOut = look.left;
  setEmptyDirs(look.empty);
}

async function loadFiles(force = false) {
  const ws = activeWs;
  if (!ws) return;
  if (!force && filesFor === ws && fileList.length) {
    // It was not kept up to date while hidden.
    filesSoon();
    return renderExplorer();
  }
  const open = JSON.parse(localStorage.getItem("open:" + ws) || "[]") as string[];
  const got = await lookFiles(ws, open, null).catch(() => null);
  if (ws !== activeWs) return;
  takeFiles(got ?? ["", { files: [], left: { ignored: [], closed: [], kids: {} }, empty: [] }]);
  filesFor = ws;
  expanded = new Set(open);
  buildTree();
  renderExplorer();
}

/// Files that agents, commands or other apps add, move or delete show up
/// by themselves: read the list again and draw only if it changed.
let watching = false;
async function watchFiles() {
  const ws = activeWs;
  const shown = !sideHidden() && !$("explorer-pane").hidden;
  const busy = isEditing() || document.body.classList.contains("fo-dragging");
  if (shown && busy) setTimeout(filesSoon, 1500);
  if (!ws || !shown || busy || watching || filesFor !== ws) return;
  watching = true;
  try {
    const got = await lookFiles(ws, [...expanded], filesMark);
    if (!got || ws !== activeWs || filesFor !== ws) return;
    takeFiles(got);
    buildTree();
    renderExplorer();
  } catch {
    /* the next look will tell */
  } finally {
    watching = false;
  }
}

function renderExplorer() {
  if (isEditing()) return; // a name is being typed in the tree
  const box = $("explorer");
  const wsName = currentWs();
  $("explorer-root").textContent = wsName ? (wsName.worktree ? wsName.branch : wsName.name) : "";
  markFiles();
  visible = [];
  const ignored = new Set(leftOut.ignored);
  const walk = (n: FNode, depth: number, inIgnored: boolean) => {
    for (const k of n.kids) {
      const ig = inIgnored || ignored.has(k.dir ? k.path + "/" : k.path);
      visible.push({ node: k, depth, ignored: ig });
      if (k.dir && expanded.has(k.path)) walk(k, depth + 1, ig);
    }
  };
  walk(root, 0, false);
  const frag = document.createDocumentFragment();
  for (const { node, depth, ignored } of visible) {
    const mark = node.dir ? (dirMark(node.path) ? "dirty" : "") : (marks.get(node.path) ?? "");
    const r = el("div", `node ${mark}` + (ignored ? " ignored" : "") + (node.path === selPath ? " sel" : ""));
    r.style.paddingLeft = `${8 + depth * 12}px`;
    for (let d = 0; d < depth; d++) {
      const g = el("span", "guide");
      g.style.left = `${16 + d * 12}px`;
      r.append(g);
    }
    r.append(el("span", "tw", node.dir ? (expanded.has(node.path) ? "⌄" : "›") : ""));
    if (!node.dir) r.append(fileIcon(node.name));
    else if (symbolsOn()) r.append(folderSymbol(node.name));
    r.append(el("span", "nm", node.name));
    if (!node.dir && mark) r.append(el("span", "gm", mark));
    r.title = ignored ? t(`${node.path} (ignored by git)`, `${node.path} (ignorado por git)`) : node.path;
    r.dataset.path = node.path;
    if (node.dir) r.dataset.dir = "1";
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
  decorate();
}

function toggleDir(path: string, open?: boolean) {
  const now = open ?? !expanded.has(path);
  now ? expanded.add(path) : expanded.delete(path);
  saveExpanded();
  renderExplorer();
  // A folder left out of the list is read now that it is open.
  if (now) watchFiles();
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
  const item = (label: string, key: string, fn: () => void, cls = "") => {
    const it = el("div", `item ${cls}`);
    it.append(el("span", "", label), el("span", "k", key));
    it.onclick = () => {
      m.hidden = true;
      fn();
    };
    m.append(it);
  };
  if (!node.dir) item(t("Open", "Abrir"), "⏎", () => openPath(node.path));
  item(t("Open with its app", "Abrir con su app"), "", () => invoke("open_file", { path: full }).catch(toast));
  item(t("Reveal in Finder", "Mostrar en Finder"), "⌘⏎", () => invoke("reveal", { path: full }).catch(toast));
  m.append(el("div", "fo-sep"));
  item(t("Copy path", "Copiar ruta"), "", () => copy(full));
  item(t("Copy relative path", "Copiar ruta relativa"), "", () => copy(node.path));
  m.append(el("div", "fo-sep"));
  if (node.dir) item(t("Search in folder", "Buscar en la carpeta"), "", () => searchIn(node.path));
  menuItems(item, node);
  m.hidden = false;
  m.style.left = `${Math.min(x, window.innerWidth - m.offsetWidth - 4)}px`;
  m.style.top = `${Math.min(y, window.innerHeight - m.offsetHeight - 4)}px`;
}
document.addEventListener("mousedown", (e) => {
  if (!$("ctx").contains(e.target as Node)) $("ctx").hidden = true;
});
function copy(text: string) {
  navigator.clipboard.writeText(text).then(() => toast(t(`Copied: ${text}`, `Copiado: ${text}`)), toast);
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
  // Images, GIFs, videos, audio, PDFs and Markdown: a preview tab inside Deck.
  if (previewKind(rel) && line == null) {
    pushRecent(rel);
    return openPreview(ws, rel);
  }
  return openInEditor(ws, rel, line);
}

/// Open `rel` of workspace `ws` in its editor tab (or its own app).
async function openInEditor(ws: string, rel: string, line?: number) {
  try {
    const id = await invoke<string | null>("open_path", { ws, rel, line: line ?? null });
    pushRecent(rel);
    if (id) {
      activeTab = id;
      await reload();
      showTab(id);
    }
  } catch (e) {
    toast(e);
  }
}

/// A preview page for `rel` of workspace `ws` (one per file).
function openPreview(ws: string, rel: string) {
  const abs = rel.startsWith("/") ? rel : `${ws}/${rel}`;
  const id = "pv:" + abs;
  if (!PAGES[id]) {
    const kind = previewKind(abs);
    PAGES[id] = {
      title: abs.slice(abs.lastIndexOf("/") + 1),
      icon: kind === "markdown" ? ICON.files : ICON.image,
      render: (host) =>
        renderPreview(host, abs, {
          open: (other) => (previewKind(other) ? openPreview(ws, other) : openInEditor(ws, relTo(ws, other))),
          external: (url) => invoke("open_file", { path: url }).catch(toast),
          toast,
        }),
    };
  }
  openPage(id);
}

let projectsKnown = () => {};
/// Files from anywhere, not only of a project: each in its preview tab.
function openOutside(paths: string[]) {
  for (const p of paths) {
    if (previewKind(p)) openPreview(activeWs ?? "", p);
    else toast(t(`Deck can't show ${p.slice(p.lastIndexOf("/") + 1)}`, `Deck no puede mostrar ${p.slice(p.lastIndexOf("/") + 1)}`));
  }
}
async function openFileDialog() {
  try {
    openOutside(await invoke<string[]>("pick_files", { prompt: t("File to open in Deck", "Fichero para abrir en Deck"), exts: PREVIEW_EXTS }));
  } catch (e) {
    toast(e);
  }
}
/// What was opened with Deck from Finder or dropped on its icon: files in
/// a tab, folders as projects. One at a time, once the projects are known.
let opening = new Promise<void>((r) => (projectsKnown = r));
function takeOpened() {
  opening = opening.then(async () => {
    const list = await invoke<{ path: string; dir: boolean }[]>("opened_files");
    openOutside(list.filter((x) => !x.dir).map((x) => x.path));
    for (const x of list) if (x.dir) await openFolder(x.path);
  }).catch(toast);
}
listen("opened", takeOpened);

/// Goes to the folder at `path`, added as a project if it isn't in one.
async function openFolder(path: string) {
  const has = allWs().find((x) => x.w.path === path) ?? allWs().find((x) => x.f.path === path);
  if (!has) return addProjectAt(path);
  selectWs(has.w.path);
  revealHere();
}

const relTo = (ws: string, abs: string) => (abs.startsWith(ws + "/") ? abs.slice(ws.length + 1) : abs);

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
    $("search-summary").textContent = searchScope ? t(`In ${searchScope}/`, `En ${searchScope}/`) : "";
    return;
  }
  $("search-summary").textContent = t("Searching…", "Buscando…");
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
  const scope = searchScope ? t(` in ${searchScope}/`, ` en ${searchScope}/`) : "";
  $("search-summary").textContent = hits.length
    ? t(
        `${hits.length}${hits.length >= 2000 ? "+" : ""} results in ${byFile.size} files${scope}`,
        `${hits.length}${hits.length >= 2000 ? "+" : ""} resultados en ${byFile.size} ficheros${scope}`,
      )
    : t(`No results${scope}`, `Sin resultados${scope}`);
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
      box.append(el("div", "sep", t("recently opened", "abiertos recientemente")));
      shownRecent = true;
    } else if (!it.recent && shownRecent && !shownRest) {
      box.append(el("div", "sep", t("files", "ficheros")));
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
  if (!list.length) box.append(el("div", "sep", t("No matches", "Sin coincidencias")));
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
  await loadFiles(true); // it may have changed since
  if (!$("quick-wrap").hidden) renderQuick();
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

registerSideView({ id: "explorer", title: t("Explorer", "Explorador"), icon: ICON.files, pane: "explorer-pane", action: "side.explorer", onShow: () => loadFiles() });
registerSideView({
  id: "search",
  title: t("Search", "Buscar"),
  icon: ICON.search,
  pane: "search-pane",
  action: "side.search",
  onShow: () => {
    const input = $("search-input") as HTMLInputElement;
    input.focus();
    input.select();
  },
});
registerSideView({ id: "changes", title: t("Source Control", "Control de código fuente"), icon: ICON.git, pane: "changes-pane", action: "side.changes", badge: "changes-count" });

// Agents set up by hand: a section of the settings page.
initChat({
  term: (id) => terms.get(id),
  state: (id) => {
    const x = findTab(id);
    return x ? agentOf(x.t) : null;
  },
  agent: (id) => findTab(id)?.t.chat ?? null,
  dir: (id) => findTab(id)?.w.path ?? "",
  links: {
    open: (abs) => (activeWs && abs.startsWith(activeWs + "/") ? openPath(abs.slice(activeWs.length + 1)) : invoke("open_file", { path: abs }).catch(toast)),
    external: openUrl,
    toast,
  },
  toast,
  open: goToTab,
  changed: () => showTerm(),
});

function goToTab(id: string) {
  const at = findTab(id);
  if (!at) return;
  selectWs(at.w.path);
  showTab(id);
  renderTree();
}

// ── every agent in one page ─────────────────────────────────────────────

/// Agents that finished and whose result was already looked at.
const seen = new Set<string>(JSON.parse(localStorage.getItem("agentsSeen") || "[]"));

function markSeen(ids: string[]) {
  ids.forEach((id) => seen.add(id));
  localStorage.setItem("agentsSeen", JSON.stringify([...seen].filter((id) => findTab(id))));
  agentsChanged();
}

function inboxAgents(): InboxAgent[] {
  return allWs().flatMap(({ p, w }) => w.tabs.filter((x) => x.chat && x.status === "running").map((x): InboxAgent => {
    const s = agentOf(x) ?? "idle";
    return { id: x.id, title: tabTitle(x), project: p.name, color: p.color, branch: w.branch || w.name, group: p.group ?? "", kind: x.kind, dir: w.path, state: s === "done" && seen.has(x.id) ? "idle" : s };
  }));
}

/// Is the user looking at this tab right now?
const lookingAt = (id: string) => document.hasFocus() && !activePage && !diffActive() && activeTab === id;

/// The count in the left bar and the page itself.
function agentsChanged() {
  if (activeTab && lookingAt(activeTab) && !seen.has(activeTab)) {
    const x = findTab(activeTab);
    if (x && agentOf(x.t) === "done") return markSeen([activeTab]);
  }
  const all = inboxAgents();
  const [wait, done] = ["waiting", "done"].map((s) => all.filter((a) => a.state === s).length);
  const n = $("agents-n");
  n.hidden = !wait && !done;
  n.textContent = String(wait || done);
  n.classList.toggle("wait", wait > 0);
  n.title = wait ? t(`${wait} need you`, `${wait} te necesitan`) : t(`${done} finished`, `${done} han terminado`);
  drawInbox();
  const c = $("consoles-n"), open = allConsoles().length;
  c.hidden = !open;
  c.textContent = String(open);
  drawConsoles();
}
window.addEventListener("focus", () => agentsChanged());

function allConsoles(): ConsoleRow[] {
  return allWs().flatMap(({ p, w }) => w.tabs.map((x): ConsoleRow => {
    const s = agentOf(x);
    return { id: x.id, title: tabTitle(x), project: p.name, color: p.color, branch: w.branch || w.name, kind: x.kind, running: x.status === "running", state: s === "done" && seen.has(x.id) ? "idle" : s };
  }));
}
initConsoles({
  list: allConsoles,
  icon,
  open: goToTab,
  close: async (rows, ask) => {
    if (ask) {
      const names = el("ul", "cs-names");
      names.append(...rows.map((r) => el("li", "", `${r.title} — ${r.project} · ${r.branch}`)));
      const n = rows.length;
      const text = n === 1
        ? t("Close this console? What it is running stops.", "¿Cerrar esta consola? Lo que esté ejecutando se detiene.")
        : t(`Close these ${n} consoles? What they are running stops.`, `¿Cerrar estas ${n} consolas? Lo que estén ejecutando se detiene.`);
      if (!(await confirmBox(text, t("Close", "Cerrar"), names))) return;
    }
    await closeTabs(rows.map((r) => r.id));
  },
});
// The one in view is in use.
setInterval(() => {
  if (activeTab && lookingAt(activeTab)) used(activeTab);
  saveUses();
}, 60_000);

initInbox({
  agents: inboxAgents,
  groups: () => [...grouped().keys()].map((key) => ({ key, name: key || listTitle() })),
  icon,
  open: goToTab,
  attach: (id) => {
    if (!read.has(id)) {
      read.add(id);
      tellLooking();
    }
    const tm = termFor(id);
    if (tm.attached) return;
    tm.attached = true;
    invoke("open_tab", { id, ...tm.size() }).catch((e) => {
      tm.attached = false;
      toast(e);
    });
  },
  seen: markSeen,
  links: { open: (abs) => invoke("open_file", { path: abs }).catch(toast), external: openUrl, toast },
});
$("view-chat").onclick = () => activeTab && setView(activeTab, "chat");
$("view-term").onclick = () => activeTab && setView(activeTab, "terminal");

registerSettingsSection({
  id: "agent-view",
  title: t("Agent view", "Vista de los agentes"),
  render: (host) => {
    host.replaceChildren(el("p", "muted", t(
      "How Claude and Codex tabs open. Each tab can be switched at any time (⌘⇧J): it is the same session. Other agents only have the terminal.",
      "Cómo se abren las tabs de Claude y Codex. Cada tab se puede cambiar cuando quieras (⌘⇧J): es la misma sesión. Los demás agentes solo tienen terminal.",
    )));
    const box = el("div", "lang-opts");
    const draw = () => {
      const cur: AgentView = getSetting("agentView") === "chat" ? "chat" : "terminal";
      box.replaceChildren();
      const opts: [AgentView, string, string][] = [
        ["terminal", "Terminal", t("The agent's own interface", "La interfaz propia del agente")],
        ["chat", "Chat", t("Messages, with the console a click away", "Mensajes, con la consola a un clic")],
      ];
      for (const [id, name, hint] of opts) {
        const b = el("button", "lang-opt" + (id === cur ? " on" : ""));
        b.append(el("span", "dot"), el("span", "nm", name), el("span", "hint", hint));
        b.onclick = () => {
          resetViews();
          setSetting("agentView", id === "terminal" ? undefined : id).catch(toast);
          draw();
        };
        box.append(b);
      }
    };
    draw();
    host.append(box);
  },
});

registerSettingsSection({
  id: "agents",
  title: t("Agents", "Agentes"),
  render: (host) => {
    host.replaceChildren();
    const intro = el("p", "muted", t("Claude, Codex, Copilot, Antigravity… added by hand: command, arguments and how it takes the prompt.", "Claude, Codex, Copilot, Antigravity… añadidos a mano: comando, argumentos y cómo recibe el prompt."));
    const list = el("div", "agents-list");
    for (const i of integrations) {
      const r = el("div", "row");
      r.append(el("span", "grow", i.name), el("span", i.found ? "muted" : "warn-text", i.found ? (i.resolved ?? i.command) : i.command ? t("not found", "no encontrado") : t("no command", "sin comando")));
      r.onclick = () => openAgentsEditor(i.id);
      list.append(r);
    }
    const btn = el("button", "primary", t("Edit agents…", "Editar agentes…"));
    btn.onclick = () => openAgentsEditor();
    host.append(intro, list, btn);
  },
});

let curSide = localStorage.getItem("sideView") || "changes";
const sideHidden = () => $("ws-view").classList.contains("no-side");

/// Show `curSide`'s pane and light its icon.
function drawSide() {
  if (!sideViews().some((d) => d.id === curSide)) curSide = sideViews()[0]?.id ?? "";
  for (const d of sideViews()) {
    const pane = document.getElementById(d.pane);
    if (pane) pane.hidden = d.id !== curSide;
  }
  renderActivityBar($("activity"), curSide, (id) => sideView(id));
}

function sideView(v: string) {
  if (sideHidden()) toggleSide();
  curSide = v;
  localStorage.setItem("sideView", v);
  drawSide();
  sideViews().find((d) => d.id === v)?.onShow?.();
}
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
renderBots();
renderTasks();

// Left sidebar: Search, Automations, Bots, Projects (+).
const tasksPane = $("tasks-pane");
$("nav-search").onclick = () => openPalette();
$("nav-auto").onclick = () => openPage("automations");
$("nav-agents").onclick = () => openPage("agents");
$("nav-consoles").onclick = () => openPage("consoles");

async function addProject(group = "") {
  const path = await invoke<string | null>("pick_folder", { prompt: t("Folder of the new project", "Carpeta del nuevo proyecto") }).catch((e) => (toast(e), null));
  if (path) await addProjectAt(path, group);
}
async function addProjectAt(path: string, group = "") {
  try {
    const ws = await invoke<string>("project_add", { path, name: null });
    // Seen where it lands.
    if (collapsed.has(groupKey(group))) fold(groupKey(group), false);
    await reload();
    if (group) await putInGroup(tree.projects.length - 1, group);
    selectWs(ws);
    toast(t(`Project “${path.split("/").pop()}” added`, `Proyecto «${path.split("/").pop()}» añadido`));
  } catch (e) {
    toast(e);
  }
}
async function addFolder(project: number) {
  const name = tree.projects[project]?.name ?? "";
  const path = await invoke<string | null>("pick_folder", { prompt: t(`Folder to add to “${name}”`, `Carpeta para añadir a «${name}»`) }).catch((e) => (toast(e), null));
  if (!path) return;
  try {
    const ws = await invoke<string>("folder_add", { project, path });
    collapsed.delete(name);
    await reload();
    selectWs(ws);
  } catch (e) {
    toast(e);
  }
}
$("add-project").onclick = () => addProject();

initNewWorkspace({
  folders: () => tree.projects.flatMap((p) => p.folders.map((f) => ({ label: p.folders.length > 1 ? `${p.name} / ${f.name}` : p.name, repo: f.path }))),
  defaultRepo: () => allWs().find((x) => x.w.path === activeWs)?.f.path ?? null,
  openIn: (repo, branch) => wsOn(repo, branch),
  goTo: selectWs,
  toast,
  created: async (ws, tab) => {
    await reload();
    selectWs(ws);
    if (tab) {
      activeTab = tab;
      renderTabs();
    }
    toast(t("Workspace ready", "Workspace listo"));
  },
});

// Drag the left bar's edge to resize it; a double click puts it back.
$("left-grip").onmousedown = (e) => {
  e.preventDefault();
  const grip = $("left-grip"), root = document.documentElement;
  grip.classList.add("drag");
  const move = (m: MouseEvent) => {
    root.style.setProperty("--left-w", `${Math.max(180, Math.min(480, window.innerWidth * 0.5, m.clientX))}px`);
    fitActive();
  };
  const up = () => {
    grip.classList.remove("drag");
    localStorage.setItem("leftW", root.style.getPropertyValue("--left-w"));
    window.removeEventListener("mousemove", move);
    window.removeEventListener("mouseup", up);
  };
  window.addEventListener("mousemove", move);
  window.addEventListener("mouseup", up);
};
$("left-grip").ondblclick = () => {
  document.documentElement.style.removeProperty("--left-w");
  localStorage.removeItem("leftW");
  fitActive();
};
if (localStorage.getItem("leftW")) document.documentElement.style.setProperty("--left-w", localStorage.getItem("leftW")!);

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

function toggleSide() {
  $("ws-view").classList.toggle("no-side");
  localStorage.setItem("side", sideHidden() ? "0" : "1");
  drawSide();
  refreshGit();
  setTimeout(fitActive, 0);
}
if (localStorage.getItem("side") === "0") $("ws-view").classList.add("no-side");

/// Show or hide the projects tree on the left.
function toggleLeft() {
  $("ws-view").classList.toggle("no-left");
  localStorage.setItem("left", $("ws-view").classList.contains("no-left") ? "0" : "1");
  setTimeout(fitActive, 0);
}
if (localStorage.getItem("left") === "0") $("ws-view").classList.add("no-left");
drawSide();

// ── pages in the main area (Ajustes) ────────────────────────────────────

const ICON_AGENTS = `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 13l2.2-7.2A1.5 1.5 0 0 1 7.6 4.7h8.8a1.5 1.5 0 0 1 1.4 1.1L20 13v4.8a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 17.800z"/><path d="M4 13h4.500l1.300 2.400h4.400L15.500 13H20"/></svg>`;
const ICON_CONSOLES = `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3.5" y="5" width="17" height="14" rx="2.5"/><path d="M7.5 9.5l3 2.5-3 2.5M12.5 15h4"/></svg>`;
const PAGES: Record<string, { title: string; icon: string; render: (host: HTMLElement) => void }> = {
  settings: { title: t("Settings", "Ajustes"), icon: ICON.gear, render: (host) => renderSettings(host) },
  agents: { title: t("Agents", "Agentes"), icon: ICON_AGENTS, render: (host) => renderInbox(host) },
  consoles: { title: t("Consoles", "Consolas"), icon: ICON_CONSOLES, render: (host) => renderConsoles(host) },
  automations: {
    title: t("Automations", "Automatizaciones"),
    icon: ICON.clock,
    render: (host) => {
      const wrap = el("div", "auto-page");
      wrap.append(tasksPane);
      host.replaceChildren(wrap);
      renderTasks();
    },
  },
};

function openPage(id: string) {
  leaveDiff();
  if (!openPages.includes(id)) openPages.push(id);
  activePage = id;
  renderTabs();
}

async function closePage(id: string) {
  if (id.startsWith("pv:") && previewDirty(id.slice(3)) && !(await confirmBox(t("This file has unsaved changes. Close and discard them?", "Hay cambios sin guardar en este fichero. ¿Cerrar y descartarlos?"), t("Discard", "Descartar")))) return;
  if (id.startsWith("pv:")) forgetPreview(id.slice(3));
  const i = openPages.indexOf(id);
  if (i >= 0) openPages.splice(i, 1);
  const ph = $("page-host");
  if (ph.dataset.page === id) {
    ph.dataset.page = "";
    ph.replaceChildren();
  }
  if (activePage === id) activePage = null;
  if (id.startsWith("pv:")) delete PAGES[id];
  renderTabs();
}
$("open-settings").onclick = () => openPage("settings");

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
          activePage = null;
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

const wsTabs = () => currentWs()?.tabs ?? [];
function cycleTab(d: number) {
  const tabs = wsTabs();
  if (!tabs.length) return;
  const i = tabs.findIndex((t) => t.id === activeTab);
  showTab(tabs[(i + d + tabs.length) % tabs.length].id);
}

const PANELS = t("Panels", "Paneles");
registerAction({ id: "app.settings", label: t("Open settings", "Abrir ajustes"), group: "General", keys: ["cmd+,"], run: () => openPage("settings") });
registerAction({ id: "app.quickOpen", label: t("Open file by name", "Abrir fichero por nombre"), group: "General", keys: ["cmd+p"], run: () => openQuick() });
registerAction({ id: "app.palette", label: t("Go to workspace or tab", "Ir a workspace o tab"), group: "General", keys: ["cmd+k", "cmd+shift+p"], run: () => openPalette() });
registerAction({ id: "file.open", label: t("Open file (Markdown, images, PDF…)", "Abrir fichero (Markdown, imágenes, PDF…)"), group: "General", keys: ["cmd+o"], run: () => openFileDialog() });
registerAction({ id: "app.agents", label: t("Agents that need you", "Agentes que te necesitan"), group: "General", keys: ["cmd+shift+a"], run: () => openPage("agents") });
registerAction({ id: "app.consoles", label: t("Every console", "Todas las consolas"), group: "General", keys: ["cmd+shift+c"], run: () => openPage("consoles") });
registerAction({ id: "ws.new", label: t("New workspace (branch)", "Nuevo workspace (rama)"), group: "General", keys: ["cmd+n"], run: () => openNewWorkspace() });
registerAction({ id: "tab.new", label: t("New tab", "Nueva tab"), group: "Tabs", keys: ["cmd+t"], run: () => templateMenu($("new-tab")) });
registerAction({
  id: "tab.close",
  label: t("Close tab", "Cerrar tab"),
  group: "Tabs",
  keys: ["cmd+w"],
  run: () => closeActiveDiff() || (activePage ? closePage(activePage) : activeTab && closeTab(activeTab)),
});
registerAction({
  id: "tab.agentView", label: t("Agent as chat / terminal", "Agente como chat / terminal"), group: "Tabs", keys: ["cmd+shift+j"],
  run: () => activeTab && findTab(activeTab)?.t.chat && setView(activeTab, viewOf(activeTab) === "chat" ? "terminal" : "chat"),
});
registerAction({ id: "tab.next", label: t("Next tab", "Tab siguiente"), group: "Tabs", keys: ["cmd+shift+]"], run: () => cycleTab(1) });
registerAction({ id: "tab.prev", label: t("Previous tab", "Tab anterior"), group: "Tabs", keys: ["cmd+shift+["], run: () => cycleTab(-1) });
for (let n = 1; n <= 9; n++) {
  registerAction({ id: `tab.go${n}`, label: t(`Go to tab ${n}`, `Ir a la tab ${n}`), group: "Tabs", keys: [`cmd+${n}`], run: () => wsTabs()[n - 1] && showTab(wsTabs()[n - 1].id) });
}
const CONSOLE = t("Consoles", "Consolas");
registerAction({ id: "console.zoomIn", label: t("Bigger text", "Texto más grande"), group: CONSOLE, keys: ["cmd+=", "cmd+shift+="], run: () => zoomConsoles(fontSize + 1) });
registerAction({ id: "console.zoomOut", label: t("Smaller text", "Texto más pequeño"), group: CONSOLE, keys: ["cmd+-"], run: () => zoomConsoles(fontSize - 1) });
registerAction({ id: "console.zoomReset", label: t("Normal text size", "Tamaño de texto normal"), group: CONSOLE, keys: ["cmd+0"], run: () => zoomConsoles(FONT.normal) });
registerAction({ id: "side.toggle", label: t("Show/hide right panel", "Mostrar/ocultar panel derecho"), group: PANELS, keys: ["cmd+b", "cmd+\\"], run: () => toggleSide() });
registerAction({ id: "left.toggle", label: t("Show/hide projects (left)", "Mostrar/ocultar proyectos (izquierda)"), group: PANELS, keys: ["cmd+l"], run: () => toggleLeft() });
registerAction({ id: "side.explorer", label: t("Explorer", "Explorador"), group: PANELS, keys: ["cmd+shift+e"], run: () => sideView("explorer") });
registerAction({ id: "side.search", label: t("Search in files", "Buscar en ficheros"), group: PANELS, keys: ["cmd+shift+f"], run: () => sideView("search") });
registerAction({ id: "side.changes", label: t("Source Control", "Control de código fuente"), group: PANELS, keys: ["cmd+shift+g"], run: () => sideView("changes") });

window.addEventListener("keydown", (e) => handleKey(e));

// ── data ────────────────────────────────────────────────────────────────

/// Have the system tell what changes in what is shown.
let watched = "";
function watchDisk() {
  const what = JSON.stringify([activeWs, tree.projects.map((p) => p.folders.map((f) => f.path))]);
  if (what === watched) return;
  watched = what;
  invoke<boolean>("watch", { ws: activeWs })
    .then((on) => {
      if (what !== watched) return;
      setTold(!!on);
      // What changed between the last look and now was not told.
      gitSoon();
      filesSoon();
    })
    .catch(() => setTold(false));
}

function renderAll() {
  watchDisk();
  renderTree();
  renderTabs();
  updateStatus();
}

function updateStatus() {
  const w = currentWs();
  const git = gitInfo.ws === activeWs && gitInfo.branch ? gitInfo : null;
  const running = allWs().flatMap((x) => x.w.tabs.filter((t) => t.status === "running"));
  renderStatus(
    {
      project: allWs().find((x) => x.w === w)?.p.name ?? null,
      branch: git?.branch ?? w?.branch ?? null,
      ahead: git?.ahead ?? 0,
      behind: git?.behind ?? 0,
      working: running.filter((t) => agentOf(t) === "working").length,
      waiting: running.filter((t) => agentOf(t) === "waiting").length,
    },
    revealHere,
    () => sideView("changes"),
  );
}

let reloading: Promise<void> | null = null;
let reloadAgain = false;
let mustDraw = false;
let treeText = "";
/// Read everything again. Asked while already reading: once more after it,
/// as that one may have read before the change.
/// `quiet`: only looking for changes, nothing is drawn without them.
function reload(quiet = false): Promise<void> {
  if (!quiet) mustDraw = true;
  if (reloading) {
    reloadAgain = true;
    return reloading;
  }
  reloading = (async () => {
    do {
      reloadAgain = false;
      await readTree();
    } while (reloadAgain);
  })().finally(() => (reloading = null));
  return reloading;
}

async function readTree() {
  try {
    const got = await invoke<Tree>("tree");
    const text = JSON.stringify(got);
    if (text === treeText && !mustDraw) return;
    treeText = text;
    mustDraw = false;
    tree = got;
    const ws = allWs();
    if (!ws.some((x) => x.w.path === activeWs)) {
      const p = tree.projects[tree.active] ?? tree.projects[0];
      activeWs = p?.folders[0]?.workspaces[0]?.path ?? ws[0]?.w.path ?? null;
    }
    renderAll();
  } catch (e) {
    toast(e);
  }
}

listen<{ id: string; data: string }>("output", (e) => {
  used(e.payload.id);
  terms.get(e.payload.id)?.term.write(b64(e.payload.data));
});
listen<{ id: string; rows: number; cols: number; data: string }>("snapshot", (e) => {
  const t = termFor(e.payload.id);
  t.term.reset();
  // It is drawn for the size the console had there: read it at that size,
  // then fit it to this window (before any output that follows).
  t.term.resize(e.payload.cols, e.payload.rows);
  t.term.write(b64(e.payload.data), () => {
    if (e.payload.id === activeTab) {
      lastSize = "";
      fitActive();
    }
    t.toEnd();
  });
});
listen<{ id: string; code: number }>("exited", () => reload(true));
listen("sessions", () => reload(true));
listen<string>("notification-open", (e) => {
  goToTab(e.payload);
});
onSettingChange((key) => {
  if (key === "fileIcons") {
    renderExplorer();
    renderTabs();
    refreshScm();
  } else if (key === "consoleGpu") {
    showTerm();
  } else if (key === "vimTheme") {
    for (const [id, x] of terms) if (findTab(id)?.t.kind === "editor") x.paint(vimBackground());
  }
});
initEditor(toast);
initNotify(toast);
$("fold-all").onclick = () => foldAll("");
$("fold-all").before(moreBtn(listMenu));
$("tree-head").onclick = (e) => {
  if (!(e.target as HTMLElement).closest("button, input")) fold(groupKey(""), !collapsed.has(groupKey("")));
};
$("tree-head").oncontextmenu = (e) => {
  e.preventDefault();
  listMenu(e.clientX, e.clientY);
};
looker(loadPorts, 5000, 20_000);
// A conversation gets its name while its agent works.
let quietTitles = 0;
setInterval(() => {
  if (document.hidden) return;
  if ([...agents.values()].includes("working") || ++quietTitles % 6 === 0) loadTitles();
}, 5000);
setTimeout(() => {
  loadPorts();
  loadTitles();
}, 800);
listen<{ id: string; state: AgentState }>("agent", (e) => {
  const at = findTab(e.payload.id);
  if (at) {
    const looking = lookingAt(at.t.id);
    const agent = at.t.chat === "codex" ? "Codex" : at.t.chat === "claude" ? "Claude" : at.t.name;
    const title = tabTitle(at.t);
    agentNews(at.t.id, agentOf(at.t), e.payload.state, looking, { agent, title: title === at.t.name && agentName(at.t) ? "" : title, place: `${at.p.name} · ${at.w.branch || at.w.name}` });
  }
  if (e.payload.state === "done") setTimeout(loadTitles, 800);
  if (e.payload.state !== "done" || (at && agentOf(at.t) !== "done")) seen.delete(e.payload.id);
  agents.set(e.payload.id, e.payload.state);
  chatState(e.payload.id, e.payload.state);
  renderTree();
  renderTabs();
  updateStatus();
});
// One typed in a console was left: the console is a shell again.
listen<{ id: string }>("agent-gone", (e) => {
  agents.delete(e.payload.id);
  seen.delete(e.payload.id);
  delete titles[e.payload.id];
  forgetChat(e.payload.id);
  reload().then(() => loadTitles());
});
listen<string>("daemon-error", (e) => toast(e.payload));
listen("gone", () => {
  toast(t("Lost the daemon; reconnecting…", "Se perdió el daemon; reconectando…"));
  setTimeout(() => invoke("reconnect").then(() => {
    for (const t of terms.values()) t.attached = false;
    reload();
  }).catch(toast), 800);
});

// Sessions can change from the TUI too: look again every few seconds.
setInterval(() => {
  if (document.hasFocus()) invoke("refresh").catch(() => {});
}, 8000);
window.addEventListener("focus", () => {
  filesSoon();
  gitSoon();
  treeSoon();
});
const tellAwake = () => invoke("awake", { on: !document.hidden }).catch(() => {});
document.addEventListener("visibilitychange", tellAwake);
// Reloading the page (another language) says it is hidden on its way out.
tellAwake();
looker(loadUsage, 5 * 60 * 1000, 5 * 60 * 1000);

loadSettings().then(() => {
  drawSide();
  renderTree();
  renderTabs();
  loadThemes().then(fitActive);
  zoomConsoles(Number(getSetting("consoleFontSize")) || FONT.normal, false);
});
initFileOps({
  ws: () => activeWs,
  sel: () => selPath,
  select: (p) => (selPath = p),
  expanded: () => expanded,
  saveExpanded,
  render: renderExplorer,
  reload: () => loadFiles(true),
  refreshGit,
  openPath: (rel) => openPath(rel),
  pasteToTerminal: (text) => {
    const t = activeTab ? terms.get(activeTab) : undefined;
    if (!t) return false;
    const c = chatShown();
    if (c && !c.peek) {
      c.insert(text);
      return true;
    }
    t.term.paste(text);
    t.term.focus();
    return true;
  },
  toast,
  confirm: confirmBox,
});

reload().then(() => {
  if (!sideHidden() && curSide === "explorer") loadFiles();
  refreshGit();
  loadUsage();
  takeOpened();
  projectsKnown();
});
