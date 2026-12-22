// Commit history at the bottom of the Source Control view: a section that
// folds open from below (its height can be dragged), commits newest first,
// more as it scrolls. A commit opens to its files; a file opens the diff
// of that commit (parent ↔ commit).

import { invoke } from "@tauri-apps/api/core";
import { openDiff } from "./diffview";
import { svg } from "./icons";
import { t } from "./i18n";

export interface Commit {
  hash: string;
  short: string;
  author: string;
  email: string;
  time: number;
  date: string;
  refs: string[];
  parents: number;
  subject: string;
  body: string;
}
interface CommitFile { path: string; orig: string | null; mark: string; added: number | null; removed: number | null }

export interface HistoryHost {
  ws(): string | null;
  toast(m: unknown): void;
  fileIcon(name: string): HTMLElement;
  menu(x: number, y: number, items: ({ label: string; fn: () => void } | "sep")[]): void;
}

const PAGE = 50;
const h = (tag: string, cls = "", text = "") => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
};
const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);
const dirOf = (p: string) => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "");

let host: HistoryHost;
let box: HTMLElement, head: HTMLElement, list: HTMLElement, count: HTMLElement;
let open = localStorage.getItem("scm.hist") === "1";
let commits: Commit[] = [];
let forWs: string | null = null;
let more = true;
let loading = false;
const expanded = new Set<string>();
const files = new Map<string, CommitFile[]>();

export function initHistory(pane: HTMLElement, h0: HistoryHost) {
  host = h0;
  box = h("div", "scm-hist" + (open ? " open" : ""));
  const grip = h("div", "scm-hist-grip");
  grip.title = t("Drag to resize", "Arrastra para cambiar la altura");
  head = h("div", "scm-row scm-ghead scm-hist-head");
  count = h("span", "scm-badge");
  list = h("div", "scm-hist-list");
  list.onscroll = () => {
    if (more && !loading && list.scrollTop + list.clientHeight > list.scrollHeight - 80) load(false);
  };
  head.onclick = () => toggle();
  box.append(grip, head, list);
  pane.append(box);
  const saved = Number(localStorage.getItem("scm.hist.h"));
  if (saved > 0) box.style.setProperty("--hist-h", `${saved}px`);
  dragHeight(grip, pane);
  drawHead();
}

function drawHead() {
  head.innerHTML = svg(open ? "down" : "right", "tw");
  head.append(h("span", "nm", t("History", "Historial")), count);
  count.textContent = commits.length ? String(commits.length) + (more ? "+" : "") : "";
  count.hidden = !commits.length;
}

function toggle() {
  open = !open;
  localStorage.setItem("scm.hist", open ? "1" : "0");
  box.classList.toggle("open", open);
  drawHead();
  if (open) refreshHistory();
}

/// The workspace or its HEAD may have changed: look again (when open).
export async function refreshHistory() {
  const ws = host?.ws() ?? null;
  if (!box) return;
  if (ws !== forWs) {
    commits = [];
    files.clear();
    expanded.clear();
    more = true;
    forWs = ws;
    list.replaceChildren();
    list.scrollTop = 0;
    drawHead();
  }
  if (open && ws) await load(true);
}

/// `fresh`: reload what is shown (at least a page); else the next page.
async function load(fresh: boolean) {
  const ws = forWs;
  if (!ws || loading) return;
  loading = true;
  try {
    const skip = fresh ? 0 : commits.length;
    const limit = fresh ? Math.max(PAGE, commits.length) : PAGE;
    const got = await invoke<Commit[]>("scm_log", { path: ws, skip, limit });
    if (ws !== forWs) return;
    if (fresh) {
      const same = got.length === commits.length && got.every((c, i) => c.hash === commits[i].hash && c.refs.join() === commits[i].refs.join());
      if (same && list.childElementCount) return;
      commits = got;
    } else commits.push(...got);
    more = got.length === limit;
    render();
  } catch (e) {
    if (ws === forWs) {
      commits = [];
      more = false;
      list.replaceChildren(h("div", "scm-empty", String(e).includes("not a git") ? t("Not a git repository.", "No es un repositorio git.") : String(e)));
    }
  } finally {
    loading = false;
    drawHead();
  }
}

function render() {
  const top = list.scrollTop;
  list.replaceChildren();
  if (!commits.length) {
    list.append(h("div", "scm-empty", t("No commits yet.", "Todavía no hay commits.")));
    return;
  }
  commits.forEach((c, i) => list.append(commitRow(c, i === 0, i === commits.length - 1 && !more)));
  if (more) list.append(h("div", "scm-hist-more", t("Loading more…", "Cargando más…")));
  list.scrollTop = top;
}

function commitRow(c: Commit, first: boolean, last: boolean) {
  const wrap = h("div", "scm-commit-wrap");
  const r = h("div", "scm-row scm-commit" + (expanded.has(c.hash) ? " open" : ""));
  const graph = h("span", "scm-graph" + (first ? " first" : "") + (last ? " last" : "") + (c.parents > 1 ? " merge" : ""));
  r.append(graph);
  const subj = h("span", "nm", c.subject || t("(no message)", "(sin mensaje)"));
  r.append(subj);
  for (const ref of c.refs) {
    const name = ref.replace(/^HEAD -> /, "");
    const kind = ref.startsWith("tag: ") ? "tag" : ref.startsWith("HEAD") ? "head" : name.includes("/") ? "remote" : "local";
    r.append(h("span", `scm-ref ${kind}`, name.replace(/^tag: /, "")));
  }
  r.append(h("span", "dir", `${c.author} · ${c.date}`));
  r.title = `${c.short}  ${c.author} <${c.email}>\n${new Date(c.time * 1000).toLocaleString()}\n\n${c.subject}${c.body ? `\n\n${c.body}` : ""}`;
  r.onclick = () => {
    if (expanded.has(c.hash)) expanded.delete(c.hash);
    else expanded.add(c.hash);
    r.classList.toggle("open");
    drawFiles(c, wrap);
  };
  r.oncontextmenu = (e) => {
    e.preventDefault();
    host.menu(e.clientX, e.clientY, [
      { label: t("Copy Commit Hash", "Copiar hash del commit"), fn: () => copy(c.hash) },
      { label: t("Copy Message", "Copiar mensaje"), fn: () => copy(c.body ? `${c.subject}\n\n${c.body}` : c.subject) },
    ]);
  };
  wrap.append(r);
  if (expanded.has(c.hash)) drawFiles(c, wrap);
  return wrap;
}

async function drawFiles(c: Commit, wrap: HTMLElement) {
  wrap.querySelector(".scm-commit-files")?.remove();
  if (!expanded.has(c.hash)) return;
  const fbox = h("div", "scm-commit-files");
  wrap.append(fbox);
  let list = files.get(c.hash);
  if (!list) {
    fbox.append(h("div", "scm-hist-more", t("Loading…", "Cargando…")));
    try {
      list = await invoke<CommitFile[]>("scm_commit_files", { path: forWs, hash: c.hash });
      files.set(c.hash, list);
    } catch (e) {
      fbox.replaceChildren(h("div", "scm-empty", String(e)));
      return;
    }
  }
  fbox.replaceChildren();
  if (c.body) fbox.append(h("div", "scm-commit-body", c.body));
  for (const f of list) {
    const r = h("div", `scm-row scm-file m-${f.mark}`);
    r.style.paddingLeft = "34px";
    r.title = `${f.orig ? `${f.orig} → ` : ""}${f.path}${f.added != null ? `  (+${f.added} −${f.removed ?? 0})` : ""}`;
    r.append(host.fileIcon(base(f.path)), h("span", "nm", base(f.path)), h("span", "dir", dirOf(f.path)));
    if (f.added != null) {
      const n = h("span", "scm-num");
      n.append(h("span", "add", `+${f.added}`), h("span", "del", `−${f.removed ?? 0}`));
      r.append(n);
    }
    r.append(h("span", "letter", f.mark));
    const target = { path: f.path, orig: f.orig, section: `commit:${c.hash}`, mark: f.mark };
    r.onclick = () => openDiff(target, false);
    r.ondblclick = () => openDiff(target, true);
    fbox.append(r);
  }
}

function copy(text: string) {
  navigator.clipboard.writeText(text).then(() => host.toast(t("Copied", "Copiado")), host.toast);
}

/// Drag the section's top edge to change its height.
function dragHeight(grip: HTMLElement, pane: HTMLElement) {
  grip.onmousedown = (e) => {
    if (!open) return;
    e.preventDefault();
    const startY = e.clientY;
    const start = box.getBoundingClientRect().height;
    const max = pane.getBoundingClientRect().height - 120;
    const move = (m: MouseEvent) => {
      const hgt = Math.round(Math.max(90, Math.min(max, start + startY - m.clientY)));
      box.style.setProperty("--hist-h", `${hgt}px`);
    };
    const up = () => {
      document.removeEventListener("mousemove", move);
      document.removeEventListener("mouseup", up);
      document.body.classList.remove("resizing-v");
      localStorage.setItem("scm.hist.h", String(parseInt(box.style.getPropertyValue("--hist-h")) || ""));
    };
    document.body.classList.add("resizing-v");
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
  };
}
