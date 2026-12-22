// The diff editor: a page in the main area, beside the terminal tabs,
// like VS Code's (side by side or inline, word changes, hidden unchanged
// regions, previous/next change). Pages live only in the window.

import { invoke } from "@tauri-apps/api/core";
import { buildModel, fold, type DiffModel, type Range, type Shown } from "./diff";
import { iconBtn, svg } from "./icons";
import { t } from "./i18n";

export interface DiffHost {
  ws(): string | null;
  toast(m: unknown): void;
  fileIcon(name: string): HTMLElement;
  openPath(rel: string): void;
  /// Tabs changed: draw the tab bar again.
  renderTabs(): void;
  /// Stage (or unstage) a file from the diff editor's title.
  stage(path: string, on: boolean): Promise<void>;
}

interface SideData { exists: boolean; text: string; binary: boolean; big: boolean; title: string }
interface DiffData { left: SideData; right: SideData }

export interface DiffTarget { path: string; orig: string | null; section: string; mark: string }

interface Page extends DiffTarget {
  key: string;
  ws: string;
  preview: boolean;
  data?: DiffData;
  model?: DiffModel;
  opened: Set<number>;
}

let host: DiffHost;
const pages: Page[] = [];
let activeKey: string | null = null;
let inlineMode = localStorage.getItem("diff.inline") === "1";
let hideUnchanged = localStorage.getItem("diff.hide") === "1";
let box: HTMLElement;

const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);
const SUFFIX: Record<string, string> = {
  staged: t("Index", "Índice"),
  unstaged: t("Working Tree", "Árbol de trabajo"),
  untracked: t("Untracked", "Sin seguimiento"),
  conflicts: t("Conflict", "Conflicto"),
};

export function initDiff(h: DiffHost) {
  host = h;
  box = document.createElement("div");
  box.id = "diff-host";
  box.tabIndex = 0;
  box.hidden = true;
  document.getElementById("main")!.append(box);
  box.addEventListener("keydown", (e) => {
    if (e.key === "F7" || (e.altKey && (e.key === "ArrowDown" || e.key === "ArrowUp"))) {
      e.preventDefault();
      jump(e.shiftKey || e.key === "ArrowUp" ? -1 : 1);
    }
  });
  new ResizeObserver(() => place()).observe(document.getElementById("main")!);
}

function active(): Page | undefined {
  const p = pages.find((p) => p.key === activeKey);
  return p && p.ws === host.ws() ? p : undefined;
}

export function diffActive(): boolean {
  return !!active();
}

/// A terminal tab was chosen: the diff page steps back.
export function leaveDiff() {
  if (!activeKey) return;
  activeKey = null;
  box.hidden = true;
}

export function tabLabel(t: DiffTarget) {
  const commit = t.section.startsWith("commit:") ? t.section.slice(7, 14) : null;
  return `${base(t.path)} (${commit ?? SUFFIX[t.section] ?? t.section})`;
}

/// Open (or show) the diff of a change. A single click opens a preview
/// page that the next one replaces, like VS Code; `pin` keeps it.
export async function openDiff(t: DiffTarget, pin = false) {
  const ws = host.ws();
  if (!ws) return;
  const key = `${ws}\0${t.section}\0${t.path}`;
  let p = pages.find((p) => p.key === key);
  if (!p) {
    const prev = pin ? -1 : pages.findIndex((p) => p.preview && p.ws === ws);
    p = { ...t, key, ws, preview: !pin, opened: new Set() };
    if (prev >= 0) pages[prev] = p;
    else pages.push(p);
  } else {
    Object.assign(p, t);
    if (pin) p.preview = false;
  }
  activeKey = key;
  host.renderTabs();
  await load(p, true);
  box.focus();
}

export function closeDiff(key: string) {
  const i = pages.findIndex((p) => p.key === key);
  if (i < 0) return;
  pages.splice(i, 1);
  if (activeKey === key) {
    const next = pages.filter((p) => p.ws === host.ws());
    activeKey = next.length ? next[Math.min(i, next.length - 1)].key : null;
  }
  host.renderTabs();
  show();
}

export function closeActiveDiff(): boolean {
  const p = active();
  if (!p) return false;
  closeDiff(p.key);
  return true;
}

/// The diff pages of the workspace, as tabs after the terminal ones.
export function diffTabs(bar: HTMLElement) {
  for (const p of pages.filter((p) => p.ws === host.ws())) {
    const t = document.createElement("div");
    t.className = "tab dtab" + (p.key === activeKey ? " on" : "") + (p.preview ? " preview" : "");
    t.title = `${p.path} — ${p.data ? `${p.data.left.title} ↔ ${p.data.right.title}` : tabLabel(p)}`;
    const name = document.createElement("span");
    name.textContent = tabLabel(p);
    const x = document.createElement("span");
    x.className = "x";
    x.textContent = "✕";
    x.onclick = (e) => {
      e.stopPropagation();
      closeDiff(p.key);
    };
    t.append(host.fileIcon(base(p.path)), name, x);
    t.onclick = () => {
      activeKey = p.key;
      host.renderTabs();
      box.focus();
    };
    t.ondblclick = () => {
      p.preview = false;
      host.renderTabs();
    };
    t.onauxclick = (e) => {
      if (e.button === 1) closeDiff(p.key);
    };
    bar.append(t);
  }
  show();
}

/// Read the active page's files again (after git changed them).
export async function refreshDiff() {
  const p = active();
  if (p) await load(p, false);
}

async function load(p: Page, first: boolean) {
  try {
    const data = await invoke<DiffData>("scm_diff", { path: p.ws, file: p.path, orig: p.orig, section: p.section });
    const same = p.data && p.data.left.text === data.left.text && p.data.right.text === data.right.text && p.data.left.exists === data.left.exists && p.data.right.exists === data.right.exists;
    if (same && !first) return;
    p.data = data;
    p.model = undefined;
  } catch (e) {
    if (first) host.toast(e);
    return;
  }
  if (p.key === activeKey) render(first);
}

function place() {
  if (box.hidden) return;
  const th = document.getElementById("term-host");
  box.style.top = `${th ? th.offsetTop : 0}px`;
}

function show() {
  const p = active();
  box.hidden = !p;
  if (p) {
    place();
    if (p.data && box.dataset.key !== p.key) render(true);
  }
}

// ── drawing ──

const ROW = 19;

function textHtml(text: string, ranges: Range[] | undefined) {
  if (!ranges || !ranges.length) return esc(text);
  let out = "", at = 0;
  for (const [s, e] of ranges) {
    out += esc(text.slice(at, s)) + `<span class="w">${esc(text.slice(s, e)) || " "}</span>`;
    at = e;
  }
  return out + esc(text.slice(at));
}

function foldHtml(f: [number, number]) {
  return `<div class="dl fold" data-fold="${f[0]}">${svg("fold")}<span>${t(`${f[1] - f[0]} hidden lines`, `${f[1] - f[0]} líneas ocultas`)}</span><span class="muted">${t("— click to show", "— clic para mostrar")}</span></div>`;
}

function render(first: boolean) {
  const p = active();
  if (!p || !p.data) return;
  const old = box.querySelector<HTMLElement>(".dv-pane");
  const keep = !first && old ? old.scrollTop : 0;
  box.dataset.key = p.key;
  const { left, right } = p.data;
  p.model ??= buildModel(left.exists ? left.text : "", right.exists ? right.text : "");
  const m = p.model;
  box.replaceChildren();

  // Title bar, like the editor's: name, sides, stats and actions.
  const head = document.createElement("div");
  head.className = "dv-head";
  const title = document.createElement("div");
  title.className = "dv-title";
  title.append(host.fileIcon(base(p.path)));
  const names = document.createElement("span");
  names.textContent = left.exists && right.exists ? `${left.title} ↔ ${right.title}` : right.exists ? right.title : `${left.title} ${t("(deleted)", "(eliminado)")}`;
  const dir = document.createElement("span");
  dir.className = "dv-dir";
  dir.textContent = p.path.includes("/") ? p.path.slice(0, p.path.lastIndexOf("/")) : "";
  const stats = document.createElement("span");
  stats.className = "dv-stats";
  stats.innerHTML = `<span class="a">+${m.added}</span> <span class="r">−${m.removed}</span>`;
  title.append(names, dir, stats);
  const acts = document.createElement("div");
  acts.className = "dv-acts";
  acts.append(iconBtn("up", t("Previous Change (⇧F7)", "Cambio anterior (⇧F7)"), () => jump(-1)), iconBtn("arrowDown", t("Next Change (F7)", "Cambio siguiente (F7)"), () => jump(1)));
  if (left.exists && right.exists)
    acts.append(
      iconBtn(inlineMode ? "split" : "inline", inlineMode ? t("Side by Side View", "Vista en paralelo") : t("Inline View", "Vista en línea"), () => {
        inlineMode = !inlineMode;
        localStorage.setItem("diff.inline", inlineMode ? "1" : "0");
        render(true);
      }),
    );
  acts.append(toggleBtn());
  if (p.section.startsWith("commit:")) {
    /* a past commit: nothing to stage */
  } else if (p.section === "staged") acts.append(iconBtn("remove", t("Unstage Changes", "Dejar de almacenar provisionalmente los cambios"), () => host.stage(p.path, false)));
  else acts.append(iconBtn("add", t("Stage Changes", "Almacenar cambios provisionalmente"), () => host.stage(p.path, true)));
  if (right.exists) acts.append(iconBtn("open", t("Open File", "Abrir archivo"), () => host.openPath(p.path)));
  head.append(title, acts);
  box.append(head);

  const body = document.createElement("div");
  body.className = "dv-body";
  box.append(body);

  const note = left.binary || right.binary ? t("Binary file: diff not shown.", "Archivo binario: no se muestra el diff.") : left.big || right.big ? t("File too large to show the diff.", "Archivo demasiado grande para mostrar el diff.") : "";
  if (note) {
    body.append(Object.assign(document.createElement("div"), { className: "dv-note", textContent: note }));
    return;
  }
  if (!m.added && !m.removed) {
    body.append(Object.assign(document.createElement("div"), { className: "dv-note", textContent: t("The files are identical.", "Los archivos son idénticos.") }));
  }

  // One side only (new or deleted file): a single editor, like VS Code.
  const single = !left.exists || !right.exists;
  const hide = hideUnchanged || m.rows.length > 40000;
  if (inlineMode || single) {
    const shown = fold(m.inline.map((l) => l.kind), hide, p.opened);
    const hunks = new Set(m.inlineHunks);
    let html = "";
    for (const s of shown) {
      if ("fold" in s) {
        html += foldHtml(s.fold);
        continue;
      }
      const l = m.inline[s.i];
      const cls = l.kind === "eq" ? "" : l.kind;
      const h = hunks.has(s.i) ? ` data-h="1"` : "";
      const nums = single ? `<span class="ln">${l.new ?? l.old ?? ""}</span>` : `<span class="ln">${l.old ?? ""}</span><span class="ln">${l.new ?? ""}</span>`;
      const sign = single ? "" : `<span class="sg">${l.kind === "del" ? "−" : l.kind === "add" ? "+" : ""}</span>`;
      html += `<div class="dl ${cls}"${h}>${nums}${sign}<span class="tx">${textHtml(l.text, l.ranges)}</span></div>`;
    }
    const pane = paneEl("single" + (single ? " one" : ""), html);
    body.append(pane, ruler(m.inline.map((l) => l.kind), shown));
    pane.scrollTop = keep;
  } else {
    const shown = fold(m.rows.map((r) => r.kind), hide, p.opened);
    const hunks = new Set(m.hunks);
    let lh = "", rh = "";
    for (const s of shown) {
      if ("fold" in s) {
        lh += foldHtml(s.fold);
        rh += foldHtml(s.fold);
        continue;
      }
      const r = m.rows[s.i];
      const h = hunks.has(s.i) ? ` data-h="1"` : "";
      const side = (x: typeof r.left, cls: string) =>
        x ? `<div class="dl ${r.kind === "chg" ? cls : ""}"${h}><span class="ln">${x.n}</span><span class="tx">${textHtml(x.text, x.ranges)}</span></div>` : `<div class="dl fill"${h}></div>`;
      lh += side(r.left, "del");
      rh += side(r.right, "add");
    }
    const lp = paneEl("left", lh), rp = paneEl("right", rh);
    let lock = false;
    const sync = (from: HTMLElement, to: HTMLElement) => () => {
      if (lock) return;
      lock = true;
      to.scrollTop = from.scrollTop;
      requestAnimationFrame(() => (lock = false));
    };
    lp.onscroll = sync(lp, rp);
    rp.onscroll = sync(rp, lp);
    body.append(lp, rp, ruler(m.rows.map((r) => (r.kind === "eq" ? "eq" : !r.left ? "add" : !r.right ? "del" : "chg")), shown));
    lp.scrollTop = rp.scrollTop = keep;
  }
  body.onclick = (e) => {
    const f = (e.target as HTMLElement).closest<HTMLElement>("[data-fold]");
    if (!f) return;
    p.opened.add(Number(f.dataset.fold));
    render(false);
  };
  if (first && !keep) requestAnimationFrame(() => jump(1, true));
}

function toggleBtn() {
  const b = iconBtn("fold", hideUnchanged ? t("Show Unchanged Regions", "Mostrar regiones sin cambios") : t("Hide Unchanged Regions", "Ocultar regiones sin cambios"), () => {
    hideUnchanged = !hideUnchanged;
    localStorage.setItem("diff.hide", hideUnchanged ? "1" : "0");
    render(true);
  });
  b.classList.toggle("on", hideUnchanged);
  return b;
}

function paneEl(cls: string, html: string) {
  const pane = document.createElement("div");
  pane.className = "dv-pane " + cls;
  const lines = document.createElement("div");
  lines.className = "dv-lines";
  lines.innerHTML = html;
  pane.append(lines);
  return pane;
}

/// The overview ruler: where the changes are in the whole file.
function ruler(kinds: string[], shown: Shown[]) {
  const r = document.createElement("div");
  r.className = "dv-ruler";
  const total = shown.length || 1;
  let html = "";
  shown.forEach((s, i) => {
    if ("fold" in s) return;
    const k = kinds[s.i];
    if (k === "eq") return;
    html += `<i class="${k}" style="top:${(i / total) * 100}%;height:max(2px,${100 / total}%)"></i>`;
  });
  r.innerHTML = html;
  r.onclick = (e) => {
    const pane = box.querySelector<HTMLElement>(".dv-pane")!;
    const y = (e.offsetY / r.clientHeight) * total * ROW;
    pane.scrollTop = y - pane.clientHeight / 2;
  };
  return r;
}

/// Scroll to the next (1) or previous (-1) change.
function jump(dir: 1 | -1, fromTop = false) {
  const pane = box.querySelector<HTMLElement>(".dv-pane");
  if (!pane) return;
  const starts = [...pane.querySelectorAll<HTMLElement>("[data-h]")].map((d) => d.offsetTop);
  if (!starts.length) return;
  const cur = fromTop ? -1 : pane.scrollTop + 3 * ROW;
  const target =
    dir > 0 ? starts.find((t) => t > cur + 1) ?? (fromTop ? undefined : starts[0]) : [...starts].reverse().find((t) => t < cur - 1) ?? starts[starts.length - 1];
  if (target === undefined) return;
  pane.scrollTop = Math.max(0, target - 3 * ROW);
}
