// The Explorer's file operations, like VS Code's: drag files in from
// Finder, drag rows to move them (⌥ copies), drop files on a terminal to
// paste their paths, new file / folder, rename (F2, ⏎), delete (to the
// Trash), duplicate, and copy / cut / paste (⌘C ⌘X ⌘V).
//
// main.ts owns the tree; this module gets what it needs through `Host`.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import "./fileops.css";
import { t } from "./i18n";

export interface FileNode { name: string; path: string; dir: boolean; kids: FileNode[] }

export interface Host {
  ws(): string | null;
  sel(): string | null;
  select(path: string | null): void;
  expanded(): Set<string>;
  saveExpanded(): void;
  render(): void;
  reload(): Promise<void>;
  refreshGit(): void;
  openPath(rel: string): void;
  /// Paste text into the terminal shown now, as if typed (bracketed paste).
  pasteToTerminal(text: string): boolean;
  toast(msg: unknown): void;
  confirm(text: string, yes: string): Promise<boolean>;
}

let host: Host;

const $ = (id: string) => document.getElementById(id) as HTMLElement;
const el = (tag: string, cls = "", text = "") => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
};
const parentOf = (rel: string) => (rel.includes("/") ? rel.slice(0, rel.lastIndexOf("/")) : "");
const baseOf = (rel: string) => rel.slice(rel.lastIndexOf("/") + 1);
const abs = (rel: string) => `${host.ws()}/${rel}`;

/// A path as a shell word, the way Terminal and Ghostty paste dropped files.
export function shellQuote(path: string): string {
  return path.replace(/[^A-Za-z0-9_\-./,:+@%=\u0080-\uffff]/g, "\\$&");
}

// ── operations ──────────────────────────────────────────────────────────

type OnConflict = "ask" | "replace" | "keep";
interface Transfer { done: string[]; conflicts: string[] }

/// Ask what to do with names already taken: replace, keep both or cancel.
function askConflict(names: string[], into: string): Promise<OnConflict | null> {
  return new Promise((resolve) => {
    const wrap = el("div", "overlay fo-dialog");
    const box = el("div", "fo-box");
    const list = `${names.slice(0, 3).join(", ")}${names.length > 3 ? "…" : ""}`;
    const what = names.length === 1 ? t(`«${names[0]}» already exists`, `Ya existe «${names[0]}»`) : t(`${names.length} items already exist (${list})`, `Ya existen ${names.length} elementos (${list})`);
    const where = into || t("the workspace root", "la raíz del workspace");
    box.append(el("p", "", t(`${what} in ${where}. Do you want to replace it?`, `${what} en ${where}. ¿Quieres reemplazarlo?`)));
    box.append(el("p", "muted", t("Replaced items go to the Trash.", "Lo reemplazado va a la Papelera.")));
    const row = el("div", "row");
    const done = (v: OnConflict | null) => {
      wrap.remove();
      window.removeEventListener("keydown", key, true);
      resolve(v);
    };
    const btn = (label: string, cls: string, v: OnConflict | null) => {
      const b = el("button", cls, label);
      b.onclick = () => done(v);
      row.append(b);
      return b;
    };
    btn(t("Cancel", "Cancelar"), "", null);
    btn(t("Keep Both", "Conservar ambos"), "", "keep");
    btn(t("Replace", "Reemplazar"), "danger", "replace");
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") done(null);
      e.stopPropagation();
    };
    window.addEventListener("keydown", key, true);
    box.append(row);
    wrap.append(box);
    wrap.onmousedown = (e) => {
      // In braces: a handler that returns false cancels the click.
      if (e.target === wrap) done(null);
    };
    document.body.append(wrap);
    (row.lastElementChild as HTMLElement).focus();
  });
}

async function afterChange(select?: string) {
  if (select) {
    const parts = select.split("/");
    for (let i = 1; i < parts.length; i++) host.expanded().add(parts.slice(0, i).join("/"));
    host.saveExpanded();
    host.select(select);
  }
  await host.reload();
  host.refreshGit();
  $("explorer").querySelector(".node.sel")?.scrollIntoView({ block: "nearest" });
}

/// Copy or move absolute `sources` into the folder `dest` (relative, "" =
/// root), asking on conflicts.
export async function transfer(sources: string[], dest: string, moving: boolean) {
  const ws = host.ws();
  if (!ws || !sources.length) return;
  try {
    let tr = await invoke<Transfer>("fs_transfer", { ws, sources, dest, moving, conflict: "ask" });
    if (tr.conflicts.length) {
      const choice = await askConflict(tr.conflicts, dest);
      if (!choice) return;
      tr = await invoke<Transfer>("fs_transfer", { ws, sources, dest, moving, conflict: choice });
    }
    if (dest) host.expanded().add(dest);
    await afterChange(tr.done[0]);
    if (tr.done.length) host.toast(`${moving ? t("Moved", "Movido") : t("Copied", "Copiado")}: ${tr.done.map(baseOf).join(", ")}`);
  } catch (e) {
    host.toast(e);
    afterChange();
  }
}

async function remove(rel: string, dir: boolean) {
  const ws = host.ws();
  if (!ws) return;
  const ok = await host.confirm(
    t(`Move ${dir ? "the folder " : ""}«${baseOf(rel)}» to the Trash? You can restore it from Finder.`, `¿Mover ${dir ? "la carpeta " : ""}«${baseOf(rel)}» a la Papelera? Se puede recuperar desde Finder.`),
    t("Move to Trash", "Mover a la Papelera"),
  );
  if (!ok) return;
  try {
    await invoke("fs_delete", { ws, rels: [rel] });
    if (host.sel() === rel) host.select(null);
    host.toast(t(`«${baseOf(rel)}» is in the Trash`, `«${baseOf(rel)}» está en la Papelera`));
  } catch (e) {
    host.toast(e);
  }
  afterChange();
}

// ── clipboard (⌘C ⌘X ⌘V) ────────────────────────────────────────────────

let clip: { paths: string[]; cut: boolean } | null = null;

function copyItems(rels: string[], cut: boolean) {
  clip = { paths: rels.map(abs), cut };
  document.querySelectorAll("#explorer .node.cut").forEach((n) => n.classList.remove("cut"));
  host.render();
  host.toast(`${cut ? t("Cut", "Cortado") : t("Copied", "Copiado")}: ${rels.map(baseOf).join(", ")} ${t("(⌘V to paste)", "(⌘V para pegar)")}`);
}

async function paste(into: string) {
  if (!clip) return;
  const { paths, cut } = clip;
  if (cut) clip = null; // a cut pastes once
  await transfer(paths, into, cut);
}

/// The folder a "paste" or "new file" acts in for the selected row.
function folderFor(rel: string | null, dir: boolean): string {
  if (rel == null) return "";
  return dir ? rel : parentOf(rel);
}

// ── inline name editing (new file, new folder, rename) ──────────────────

let editing: { input: HTMLInputElement } | null = null;

/// True while a name is being typed: the tree must not be redrawn.
export function isEditing() {
  return editing != null;
}

function rowOf(rel: string): HTMLElement | null {
  for (const n of $("explorer").querySelectorAll<HTMLElement>(".node")) if (n.dataset.path === rel) return n;
  return null;
}

function editName(row: HTMLElement, initial: string, commit: (name: string) => Promise<void>, cancel: () => void) {
  const input = el("input", "fo-edit") as HTMLInputElement;
  input.value = initial;
  input.spellcheck = false;
  const nm = row.querySelector(".nm");
  nm ? nm.replaceWith(input) : row.append(input);
  editing = { input };
  let over = false;
  const finish = async (save: boolean) => {
    if (over) return;
    over = true;
    editing = null;
    const name = input.value.trim();
    if (save && name && name !== initial) await commit(name);
    else cancel();
    $("explorer").focus();
  };
  input.onkeydown = (e) => {
    e.stopPropagation();
    if (e.key === "Enter") {
      e.preventDefault();
      finish(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      finish(false);
    }
  };
  // Still the active element: only the window lost the focus. Keep typing later.
  input.onblur = () => document.activeElement !== input && finish(true);
  input.onmousedown = (e) => e.stopPropagation();
  input.onclick = (e) => e.stopPropagation();
  input.focus();
  // Select the name without its extension, like VS Code.
  const dot = initial.lastIndexOf(".");
  input.setSelectionRange(0, dot > 0 ? dot : initial.length);
}

function startRename(rel: string) {
  const row = rowOf(rel);
  if (!row || !host.ws()) return;
  editName(
    row,
    baseOf(rel),
    async (name) => {
      try {
        const to = await invoke<string>("fs_rename", { ws: host.ws(), rel, name });
        const ex = host.expanded();
        if (ex.delete(rel)) ex.add(to);
        await afterChange(to);
      } catch (e) {
        host.toast(e);
        host.render();
      }
    },
    () => host.render(),
  );
}

function startNew(folder: string, dir: boolean) {
  if (!host.ws()) return;
  if (folder) host.expanded().add(folder);
  host.saveExpanded();
  host.render();
  const box = $("explorer");
  const parentRow = folder ? rowOf(folder) : null;
  const depth = folder ? folder.split("/").length : 0;
  const row = el("div", "node fo-new");
  row.style.paddingLeft = `${8 + depth * 12}px`;
  row.append(el("span", "tw", dir ? "›" : ""), el("span", "fi", dir ? "" : "≡"));
  if (parentRow) parentRow.after(row);
  else box.prepend(row);
  row.scrollIntoView({ block: "nearest" });
  editName(
    row,
    "",
    async (name) => {
      const rel = folder ? `${folder}/${name}` : name;
      try {
        const made = await invoke<string>("fs_create", { ws: host.ws(), rel, dir });
        if (dir) host.expanded().add(made);
        row.remove();
        await afterChange(made);
        if (!dir) host.openPath(made);
      } catch (e) {
        host.toast(e);
        row.remove();
        host.render();
      }
    },
    () => {
      row.remove();
      host.render();
    },
  );
}

// ── context menu ────────────────────────────────────────────────────────

type Item = (label: string, key: string, fn: () => void, cls?: string) => void;

/// The operations added to a row's context menu.
export function menuItems(item: Item, node: FileNode) {
  const m = $("ctx");
  const sep = () => m.append(el("div", "fo-sep"));
  const folder = folderFor(node.path, node.dir);
  sep();
  item(t("New File…", "Nuevo archivo…"), "", () => startNew(folder, false));
  item(t("New Folder…", "Nueva carpeta…"), "", () => startNew(folder, true));
  sep();
  item(t("Cut", "Cortar"), "⌘X", () => copyItems([node.path], true));
  item(t("Copy", "Copiar"), "⌘C", () => copyItems([node.path], false));
  if (clip) item(t("Paste", "Pegar"), "⌘V", () => paste(folder));
  item(t("Duplicate", "Duplicar"), "", () => transfer([abs(node.path)], parentOf(node.path), false));
  sep();
  item(t("Rename…", "Renombrar…"), "F2", () => startRename(node.path));
  sep();
  item(t("Delete", "Eliminar"), "⌘⌫", () => remove(node.path, node.dir), "danger");
}

/// Context menu on the tree's empty space: acts in the root.
function rootMenu(x: number, y: number) {
  const m = $("ctx");
  m.replaceChildren();
  const item: Item = (label, key, fn) => {
    const it = el("div", "item");
    it.append(el("span", "", label), el("span", "k", key));
    it.onclick = () => {
      m.hidden = true;
      fn();
    };
    m.append(it);
  };
  item(t("New File…", "Nuevo archivo…"), "", () => startNew("", false));
  item(t("New Folder…", "Nueva carpeta…"), "", () => startNew("", true));
  if (clip) {
    m.append(el("div", "fo-sep"));
    item(t("Paste", "Pegar"), "⌘V", () => paste(""));
  }
  m.hidden = false;
  m.style.left = `${Math.min(x, window.innerWidth - m.offsetWidth - 4)}px`;
  m.style.top = `${Math.min(y, window.innerHeight - m.offsetHeight - 4)}px`;
}

// ── drag and drop ───────────────────────────────────────────────────────

type Target = { kind: "folder"; rel: string } | { kind: "term" } | null;

/// What is under the point (CSS pixels): a folder of the tree ("" is the
/// root; a file means its folder) or the terminal.
function targetAt(x: number, y: number): Target {
  const e = document.elementFromPoint(x, y) as HTMLElement | null;
  if (!e || !host.ws()) return null;
  if (e.closest("#term-host, #chat-host")) return { kind: "term" };
  if (!e.closest("#explorer")) return null;
  const row = e.closest<HTMLElement>(".node");
  if (!row || row.dataset.path == null) return { kind: "folder", rel: "" };
  return { kind: "folder", rel: row.dataset.dir ? row.dataset.path : parentOf(row.dataset.path) };
}

let hoverRel: string | null = null;
let hoverTimer = 0;

/// Highlight the drop target like VS Code: the folder and what it holds.
function highlight(t: Target, bad = false) {
  const box = $("explorer");
  const rel = t?.kind === "folder" ? t.rel : null;
  box.classList.toggle("fo-drop-root", rel === "" && !bad);
  for (const n of box.querySelectorAll<HTMLElement>(".node")) {
    const p = n.dataset.path ?? "";
    n.classList.toggle("fo-drop", !!rel && !bad && (p === rel || p.startsWith(rel + "/")));
  }
  $("term-host").classList.toggle("fo-drop-term", t?.kind === "term");
  if (rel !== hoverRel) {
    hoverRel = rel;
    clearTimeout(hoverTimer);
    // Hovering a closed folder opens it after a moment.
    if (rel && !host.expanded().has(rel))
      hoverTimer = window.setTimeout(() => {
        host.expanded().add(rel);
        host.saveExpanded();
        host.render();
        highlight(t, bad);
      }, 600);
  }
}

function clearHighlight() {
  clearTimeout(hoverTimer);
  hoverRel = null;
  highlight(null);
}

/// Moving `src` (relative) into `dest` makes no sense: itself, its own
/// subfolder, or where it already is.
function pointless(src: string, dest: string) {
  return dest === src || dest.startsWith(src + "/") || parentOf(src) === dest;
}

/// Drags of tree rows, with the mouse (HTML5 drag and drop does not reach
/// the page while Tauri handles drops from Finder).
function rowDrags() {
  const box = $("explorer");
  let start: { x: number; y: number; rel: string; dir: boolean } | null = null;
  let ghost: HTMLElement | null = null;
  let target: Target = null;

  box.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || editing) return;
    const row = (e.target as HTMLElement).closest<HTMLElement>(".node");
    if (!row || row.dataset.path == null) return;
    start = { x: e.clientX, y: e.clientY, rel: row.dataset.path, dir: !!row.dataset.dir };
  });
  window.addEventListener("mousemove", (e) => {
    if (!start) return;
    if (!ghost) {
      if (Math.hypot(e.clientX - start.x, e.clientY - start.y) < 5) return;
      ghost = el("div", "fo-ghost");
      const src = box.querySelector<HTMLElement>(`.node[data-path="${CSS.escape(start.rel)}"]`);
      const fi = src?.querySelector(".fi");
      if (fi) ghost.append(fi.cloneNode(true));
      ghost.append(el("span", "nm", baseOf(start.rel)));
      src?.classList.add("fo-src");
      document.body.append(ghost);
      document.body.classList.add("fo-dragging");
    }
    ghost.style.transform = `translate(${e.clientX + 10}px, ${e.clientY - 11}px)`;
    target = targetAt(e.clientX, e.clientY);
    const copying = e.altKey;
    const bad = target?.kind === "folder" && !copying && pointless(start.rel, target.rel);
    ghost.dataset.mode = target?.kind === "term" ? t("paste path", "pegar ruta") : !target || bad ? "" : copying ? t("copy", "copiar") : t("move", "mover");
    highlight(target, bad);
  });
  window.addEventListener("mouseup", (e) => {
    const s = start;
    start = null;
    if (!s || !ghost) return;
    ghost.remove();
    ghost = null;
    $("explorer").querySelectorAll(".fo-src").forEach((n) => n.classList.remove("fo-src"));
    document.body.classList.remove("fo-dragging");
    clearHighlight();
    // The click that ends a drag must not open the row.
    const swallow = (c: MouseEvent) => c.stopPropagation();
    window.addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => window.removeEventListener("click", swallow, true), 0);
    const tg = targetAt(e.clientX, e.clientY);
    if (tg?.kind === "term") {
      host.pasteToTerminal(shellQuote(abs(s.rel)) + " ");
    } else if (tg?.kind === "folder") {
      if (!e.altKey && pointless(s.rel, tg.rel)) {
        if (tg.rel === s.rel || tg.rel.startsWith(s.rel + "/")) host.toast(t("Can't move a folder into itself", "No se puede mover una carpeta dentro de sí misma"));
        return;
      }
      transfer([abs(s.rel)], tg.rel, !e.altKey);
    }
  });
}

/// Files dragged in from Finder (Tauri gives their paths and the point).
async function finderDrops() {
  let paths: string[] = [];
  const at = (p: { x: number; y: number }) => targetAt(p.x, p.y);
  try {
    await getCurrentWebview().onDragDropEvent((ev) => {
      const p = ev.payload;
      if (p.type === "enter") {
        paths = p.paths;
        if (paths.length) highlight(at(p.position));
      } else if (p.type === "over") {
        if (paths.length) highlight(at(p.position));
      } else if (p.type === "leave") {
        paths = [];
        clearHighlight();
      } else if (p.type === "drop") {
        clearHighlight();
        const t = at(p.position);
        const list = p.paths.length ? p.paths : paths;
        paths = [];
        if (!list.length || !t) return;
        if (t.kind === "term") {
          if (host.pasteToTerminal(list.map(shellQuote).join(" ") + " ")) return;
        } else transfer(list, t.rel, false);
      }
    });
  } catch {
    // Not in Tauri (a browser preview): no drops from Finder.
  }
}

// ── empty folders ───────────────────────────────────────────────────────

let empty: string[] = [];

/// Ask for the workspace's empty folders (the tree is built from files).
export async function loadEmptyDirs(ws: string) {
  empty = await invoke<string[]>("fs_empty_dirs", { ws }).catch(() => []);
}
/// The empty folders, to add to the tree.
export function emptyDirs(): string[] {
  return empty;
}

// ── keys ────────────────────────────────────────────────────────────────

function keys() {
  // On the pane, capturing: before the tree's own keys (⏎ opens there).
  $("explorer-pane").addEventListener(
    "keydown",
    (e) => {
      if (editing || (e.target as HTMLElement).closest("input, textarea") || !(e.target as HTMLElement).closest("#explorer")) return;
      const rel = host.sel();
      const row = rel != null ? rowOf(rel) : null;
      const dir = !!row?.dataset.dir;
      const k = e.key.toLowerCase();
      if (e.metaKey && k === "c" && rel) copyItems([rel], false);
      else if (e.metaKey && k === "x" && rel) copyItems([rel], true);
      else if (e.metaKey && k === "v") paste(folderFor(rel, dir));
      else if (e.metaKey && e.key === "Backspace" && rel) remove(rel, dir);
      else if (!e.metaKey && (e.key === "F2" || e.key === "Enter") && rel && row) startRename(rel);
      // ⏎ renames (as on VS Code for macOS); ⌘↓ or space opens.
      else if ((e.metaKey && e.key === "ArrowDown") || (e.key === " " && !e.metaKey)) {
        if (!rel) return;
        if (dir) {
          const ex = host.expanded();
          ex.has(rel) ? ex.delete(rel) : ex.add(rel);
          host.saveExpanded();
          host.render();
        } else host.openPath(rel);
      } else return;
      e.preventDefault();
      e.stopPropagation();
    },
    true,
  );
}

/// Show cut rows dimmed after each redraw.
export function decorate() {
  if (!clip?.cut || !host?.ws()) return;
  const cut = new Set(clip.paths);
  for (const n of $("explorer").querySelectorAll<HTMLElement>(".node"))
    if (n.dataset.path != null && cut.has(abs(n.dataset.path))) n.classList.add("cut");
}

export function initFileOps(h: Host) {
  host = h;
  rowDrags();
  finderDrops();
  keys();
  $("explorer").addEventListener("contextmenu", (e) => {
    if ((e.target as HTMLElement).closest(".node")) return;
    e.preventDefault();
    host.select(null);
    host.render();
    rootMenu(e.clientX, e.clientY);
  });
}
