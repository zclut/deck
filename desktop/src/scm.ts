// Source Control view, as VS Code draws it: message box and Commit
// button, groups of staged / unstaged / conflicting files (list or tree)
// with their actions, branch with ahead/behind and Sync, branch picker.
// Clicking a file opens the diff editor (diffview.ts).

import { invoke } from "@tauri-apps/api/core";
import { closeActiveDiff, diffActive, diffTabs, initDiff, leaveDiff, openDiff, refreshDiff } from "./diffview";
import { iconBtn, svg } from "./icons";
import { initHistory, refreshHistory } from "./history";
import "./scm.css";
import { t } from "./i18n";

export { closeActiveDiff, diffActive, diffTabs, leaveDiff };

export interface ScmChange {
  section: string;
  path: string;
  orig: string | null;
  mark: string;
  added: number | null;
  removed: number | null;
}
interface ScmStatus {
  branch: string;
  upstream: string | null;
  ahead: number;
  behind: number;
  changes: ScmChange[];
  hasHead: boolean;
  lastMessage: string;
  remotes: string[];
  merging: boolean;
}
interface Branch { name: string; remote: boolean; current: boolean; hash: string; date: string; subject: string }

export interface ScmHost {
  ws(): string | null;
  toast(m: unknown): void;
  confirm(text: string, yes?: string): Promise<boolean>;
  /// The other workspace of this repository that is on `branch`, if any.
  openIn(branch: string): string | null;
  goTo(ws: string): void;
  /// The dialog for a workspace of its own on `name`, from `base`.
  ownWorkspace(name: string, base?: string): void;
  /// Agents working in this workspace.
  working(): number;
  openPath(rel: string): void;
  fileIcon(name: string): HTMLElement;
  /// New status: the explorer's marks and the badge follow it.
  onChanges(list: ScmChange[]): void;
  /// Branch of the workspace (null: not a repo), for the status bar.
  onBranch?(b: { branch: string; ahead: number; behind: number } | null): void;
  renderTabs(): void;
}

let host: ScmHost;
let st: ScmStatus | null = null;
let stFor: string | null = null;
let noRepo = false;
let viewMode: "list" | "tree" = localStorage.getItem("scm.view") === "tree" ? "tree" : "list";
const folded = new Set<string>(JSON.parse(localStorage.getItem("scm.folded") || "[]"));
let busy = 0;
let refreshing = false;

const $ = (sel: string, root: ParentNode = document) => root.querySelector(sel) as HTMLElement;
const h = (tag: string, cls = "", text = "") => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
};
const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);
const dirOf = (p: string) => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "");

const GROUPS: { id: string; title: string; sections: string[] }[] = [
  { id: "conflicts", title: t("Merge Changes", "Conflictos de combinación"), sections: ["conflicts"] },
  { id: "staged", title: t("Staged Changes", "Cambios almacenados provisionalmente"), sections: ["staged"] },
  { id: "changes", title: t("Changes", "Cambios"), sections: ["unstaged", "untracked"] },
];
const MARK_TITLE: Record<string, string> = {
  M: t("Modified", "Modificado"),
  A: t("Index Added", "Agregado al índice"),
  D: t("Deleted", "Eliminado"),
  R: t("Renamed", "Cambio de nombre"),
  U: t("Untracked", "Sin seguimiento"),
  C: t("Conflict", "Conflicto"),
};

// ── DOM ──

let pane: HTMLElement, msg: HTMLTextAreaElement, mainBtn: HTMLButtonElement, groupsBox: HTMLElement, branchLine: HTMLElement;

export function initScm(h0: ScmHost) {
  host = h0;
  initDiff({
    ws: () => host.ws(),
    toast: (m) => host.toast(m),
    fileIcon: (n) => host.fileIcon(n),
    openPath: (r) => host.openPath(r),
    renderTabs: () => host.renderTabs(),
    stage: (path, on) => act(on ? "scm_stage" : "scm_unstage", { files: [path] }),
  });
  pane = document.getElementById("changes-pane")!;
  pane.classList.add("scm");
  pane.replaceChildren();

  const head = h("div", "scm-head");
  head.append(h("span", "grow", t("Source Control", "Control de código fuente")));
  const viewBtn = iconBtn(viewMode === "tree" ? "list" : "tree", "", () => setViewMode(viewMode === "tree" ? "list" : "tree"));
  viewBtn.id = "scm-view-btn";
  head.append(
    viewBtn,
    iconBtn("check", t("Commit (⌘⏎)", "Confirmar (⌘⏎)"), () => commit("auto", false)),
    iconBtn("refresh", t("Refresh", "Actualizar"), () => refreshScm()),
    iconBtn("more", t("More Actions…", "Más acciones…"), (e) => moreMenu(e.currentTarget as HTMLElement)),
  );
  const progress = h("div", "scm-progress");
  const body = h("div", "scm-body");

  const input = h("div", "scm-input");
  msg = h("textarea") as HTMLTextAreaElement;
  msg.rows = 1;
  msg.spellcheck = false;
  msg.oninput = () => {
    autosize();
    const ws = host.ws();
    if (ws) localStorage.setItem("scm.msg:" + ws, msg.value);
  };
  msg.onkeydown = (e) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      commit("auto", false);
    }
  };
  const gen = iconBtn("sparkle", t("Generate Commit Message (right-click: choose model)", "Generar mensaje de confirmación (clic derecho: elegir modelo)"), () => generate(), "scm-ib scm-gen");
  gen.oncontextmenu = (e) => {
    e.preventDefault();
    modelMenu(gen);
  };
  input.append(msg, gen);

  const actions = h("div", "scm-actions");
  mainBtn = h("button", "scm-main") as HTMLButtonElement;
  mainBtn.onclick = () => mainAction();
  const drop = iconBtn("down", t("More Commit Actions", "Más acciones de confirmación"), (e) => commitMenu(e.currentTarget as HTMLElement), "scm-drop");
  actions.append(mainBtn, drop);

  branchLine = h("div", "scm-branch");
  groupsBox = h("div", "scm-groups");
  body.append(input, actions, branchLine, groupsBox);
  pane.append(head, progress, body);
  initHistory(pane, {
    ws: () => host.ws(),
    toast: (m) => host.toast(m),
    fileIcon: (n) => host.fileIcon(n),
    menu: (x, y, items) => menu(x, y, items),
  });
  render();
}

function autosize() {
  msg.style.height = "auto";
  // The whole message shows, up to most of the panel.
  const max = Math.max(200, Math.round(pane.clientHeight * 0.6));
  msg.style.height = `${Math.min(msg.scrollHeight + 2, max)}px`;
  msg.style.overflowY = msg.scrollHeight + 2 > max ? "auto" : "hidden";
}

function setBusy(on: boolean) {
  busy += on ? 1 : -1;
  $(".scm-progress", pane).classList.toggle("on", busy > 0);
}

function setViewMode(v: "list" | "tree") {
  viewMode = v;
  localStorage.setItem("scm.view", v);
  const b = document.getElementById("scm-view-btn")!;
  b.innerHTML = svg(v === "tree" ? "list" : "tree");
  render();
}

// ── data ──

/// What `st` was read from, to draw only what changed.
let stText = "";

/// Read git's status again (and the open diff page's files). `quiet`: only
/// looking for changes; `commits`: there may be new ones.
export async function refreshScm(quiet = false, commits = true) {
  const ws = host.ws();
  if (!ws || refreshing) return;
  refreshing = true;
  try {
    const s = await invoke<ScmStatus>("scm_status", { path: ws });
    if (ws !== host.ws()) return;
    const text = JSON.stringify(s);
    if (quiet && stFor === ws && !noRepo && text === stText) {
      refreshDiff();
      if (commits) refreshHistory();
      return;
    }
    stText = text;
    if (stFor !== ws) {
      msg.value = localStorage.getItem("scm.msg:" + ws) ?? "";
      autosize();
    }
    st = s;
    stFor = ws;
    noRepo = false;
  } catch {
    if (ws !== host.ws() || (quiet && noRepo && stFor === ws)) return;
    st = null;
    stFor = ws;
    noRepo = true;
  } finally {
    refreshing = false;
  }
  host.onChanges(st?.changes ?? []);
  host.onBranch?.(st ? { branch: st.branch, ahead: st.ahead, behind: st.behind } : null);
  render();
  refreshDiff();
  refreshHistory();
}

/// Run a backend command on the workspace, then look again.
async function act(cmd: string, args: Record<string, unknown> = {}, done?: (r: unknown) => void): Promise<void> {
  const ws = host.ws();
  if (!ws) return;
  setBusy(true);
  try {
    const r = await invoke(cmd, { path: ws, ...args });
    done?.(r);
  } catch (e) {
    host.toast(e);
  } finally {
    setBusy(false);
  }
  await refreshScm();
}

function inGroup(id: string): ScmChange[] {
  const g = GROUPS.find((g) => g.id === id)!;
  return (st?.changes ?? []).filter((c) => g.sections.includes(c.section));
}

// ── commit ──

async function commit(mode: "auto" | "staged" | "all", amend: boolean, then?: "push" | "sync") {
  if (!st) return;
  const message = msg.value.trim();
  if (!message && !amend) {
    host.toast(t("Enter a commit message", "Escriba un mensaje de confirmación"));
    msg.focus();
    return;
  }
  if (mode === "auto" && !inGroup("staged").length) {
    if (!inGroup("changes").length && !amend) return host.toast(t("There are no changes to commit", "No hay cambios para confirmar"));
    if (localStorage.getItem("scm.smart") !== "1") {
      const ok = await host.confirm(
        t(
          "There are no staged changes to commit. Would you like to stage all your changes and commit them directly? (you won't be asked again)",
          "No hay cambios almacenados provisionalmente. ¿Desea almacenar todos los cambios y confirmarlos directamente? (no se volverá a preguntar)",
        ),
        t("Yes", "Sí"),
      );
      if (!ok) return;
      localStorage.setItem("scm.smart", "1");
    }
    mode = "all";
  }
  await act("scm_commit", { message, mode, amend }, (line) => {
    msg.value = "";
    autosize();
    const ws = host.ws();
    if (ws) localStorage.removeItem("scm.msg:" + ws);
    host.toast(t(`Committed ${line}`, `Confirmado ${line}`));
  });
  if (then) await act(then === "push" ? "scm_push" : "scm_sync", {}, (m) => host.toast(m));
}

async function generate() {
  const btn = $(".scm-gen", pane);
  btn.classList.add("spin");
  await act("scm_generate", { model: localStorage.getItem("scm.model") ?? "" }, (m) => {
    msg.value = String(m);
    autosize();
    const ws = host.ws();
    if (ws) localStorage.setItem("scm.msg:" + ws, msg.value);
  });
  btn.classList.remove("spin");
}

async function modelMenu(anchor: HTMLElement) {
  const list = await invoke<string[]>("scm_models").catch(() => [] as string[]);
  const cur = localStorage.getItem("scm.model") || list[0];
  const r = anchor.getBoundingClientRect();
  menu(
    r.left,
    r.bottom + 2,
    list.length
      ? list.map((m) => ({ label: (m === cur ? "✓ " : "   ") + m, fn: () => localStorage.setItem("scm.model", m) }))
      : [{ label: t("No models (set commit_models)", "Sin modelos (configura commit_models)"), fn: () => {}, disabled: true }],
  );
}

/// What the big button does: commit, or with nothing to commit publish
/// the branch or sync it, like VS Code.
function mainState(): { label: string; icon: string; title: string; fn: () => void; disabled?: boolean } {
  const b = st?.branch ?? "";
  if (st && st.changes.length) return { label: t("Commit", "Confirmar"), icon: "check", title: t(`Commit Changes on "${b}"`, `Confirmar cambios en "${b}"`), fn: () => commit("auto", false) };
  if (st && st.hasHead && !st.upstream && st.remotes.length && b && !b.startsWith("HEAD"))
    return { label: t("Publish Branch", "Publicar rama"), icon: "cloud", title: t(`Publish ${b} to ${st.remotes.includes("origin") ? "origin" : st.remotes[0]}`, `Publicar ${b} en ${st.remotes.includes("origin") ? "origin" : st.remotes[0]}`), fn: () => act("scm_push", {}, (m) => host.toast(m)) };
  if (st && st.upstream && (st.ahead || st.behind))
    return { label: `${t("Sync Changes", "Sincronizar cambios")} ${st.behind ? st.behind + "↓ " : ""}${st.ahead ? st.ahead + "↑" : ""}`.trim(), icon: "sync", title: t(`Pull and push with ${st.upstream}`, `Extraer y enviar con ${st.upstream}`), fn: () => act("scm_sync", {}, (m) => host.toast(m)) };
  return { label: t("Commit", "Confirmar"), icon: "check", title: t("No changes", "No hay cambios"), fn: () => {}, disabled: true };
}

function mainAction() {
  mainState().fn();
}

function commitMenu(anchor: HTMLElement) {
  const r = anchor.getBoundingClientRect();
  menu(r.right - 240, r.bottom + 2, [
    { label: t("Commit", "Confirmar"), fn: () => commit("auto", false) },
    { label: t("Commit Staged", "Confirmar almacenados provisionalmente"), fn: () => commit("staged", false) },
    { label: t("Commit All", "Confirmar todo"), fn: () => commit("all", false) },
    "sep",
    { label: t("Commit (Amend)", "Confirmar (modificar)"), fn: () => commit("auto", true), disabled: !st?.hasHead },
    { label: t("Commit Staged (Amend)", "Confirmar almacenados (modificar)"), fn: () => commit("staged", true), disabled: !st?.hasHead },
    { label: t("Commit All (Amend)", "Confirmar todo (modificar)"), fn: () => commit("all", true), disabled: !st?.hasHead },
    "sep",
    { label: t("Commit & Push", "Confirmar y enviar (push)"), fn: () => commit("auto", false, "push") },
    { label: t("Commit & Sync", "Confirmar y sincronizar"), fn: () => commit("auto", false, "sync") },
  ]);
}

function moreMenu(anchor: HTMLElement) {
  const r = anchor.getBoundingClientRect();
  const has = !!st;
  menu(r.right - 250, r.bottom + 2, [
    { label: t("Pull", "Extraer (pull)"), fn: () => act("scm_pull", {}, (m) => host.toast(m)), disabled: !has },
    { label: t("Push", "Enviar (push)"), fn: () => act("scm_push", {}, (m) => host.toast(m)), disabled: !has },
    { label: t("Sync", "Sincronizar"), fn: () => act("scm_sync", {}, (m) => host.toast(m)), disabled: !has },
    { label: t("Fetch", "Recuperar (fetch)"), fn: () => act("scm_fetch", {}, (m) => host.toast(m)), disabled: !has },
    "sep",
    { label: t("Checkout to…", "Cambiar de rama…"), fn: () => branchPicker(), disabled: !has },
    { label: t("Create Branch…", "Crear rama…"), fn: () => branchPicker(true), disabled: !has },
    "sep",
    { label: t("Stage All Changes", "Almacenar todos los cambios provisionalmente"), fn: () => act("scm_stage_all"), disabled: !has },
    { label: t("Unstage All Changes", "Dejar de almacenar todos los cambios"), fn: () => act("scm_unstage_all"), disabled: !has },
    { label: t("Discard All Changes", "Descartar todos los cambios"), fn: () => discard(inGroup("changes")), disabled: !has },
    "sep",
    { label: viewMode === "tree" ? t("View as List", "Ver como lista") : t("View as Tree", "Ver como árbol"), fn: () => setViewMode(viewMode === "tree" ? "list" : "tree") },
  ]);
}

// ── stage / discard ──

function stageFiles(list: ScmChange[], on: boolean) {
  if (!list.length) return;
  // Unstaging a rename puts back its old name too.
  const files = list.flatMap((c) => (!on && c.orig ? [c.path, c.orig] : [c.path]));
  return act(on ? "scm_stage" : "scm_unstage", { files });
}

async function discard(list: ScmChange[]) {
  list = list.filter((c) => c.section !== "conflicts");
  if (!list.length) return;
  const untracked = list.filter((c) => c.section === "untracked" || (c.section === "staged" && c.mark === "A"));
  let text: string;
  if (list.length === 1) {
    const c = list[0];
    text = untracked.length
      ? t(`Are you sure you want to DELETE ${c.path}? It will be moved to the Trash.`, `¿Está seguro de que desea eliminar ${c.path}? Se moverá a la Papelera.`)
      : t(`Are you sure you want to discard changes in ${c.path}? A copy is kept in the Trash.`, `¿Está seguro de que quiere descartar los cambios en ${c.path}? Se guarda una copia en la Papelera.`);
  } else {
    text =
      t(`Are you sure you want to discard ALL changes in ${list.length} files?`, `¿Está seguro de que quiere descartar TODOS los cambios en ${list.length} archivos?`) +
      (untracked.length === 1
        ? t(" 1 new file will be moved to the Trash.", " 1 archivo nuevo se moverá a la Papelera.")
        : untracked.length
          ? t(` ${untracked.length} new files will be moved to the Trash.`, ` ${untracked.length} archivos nuevos se moverán a la Papelera.`)
          : "") +
      t(" A copy is kept in the Trash.", " Se guarda una copia en la Papelera.");
  }
  if (!(await host.confirm(text, list.length === 1 ? (untracked.length ? t("Delete File", "Eliminar archivo") : t("Discard File", "Descartar archivo")) : t(`Discard ${list.length} Files`, `Descartar ${list.length} archivos`)))) return;
  await act("scm_discard", { items: list.map((c) => ({ path: c.path, section: c.section, mark: c.mark })) }, (msgs) => {
    const m = msgs as string[];
    if (m.length) host.toast(m.length === 1 ? m[0] : t(`${m.length} files discarded (copy in the Trash)`, `${m.length} archivos descartados (copia en la Papelera)`));
  });
}

// ── drawing ──

function render() {
  if (!pane) return;
  const ws = host.ws();
  const ms = mainState();
  mainBtn.innerHTML = `${svg(ms.icon)}<span>${ms.label.replace(/&/g, "&amp;").replace(/</g, "&lt;")}</span>`;
  mainBtn.title = ms.title;
  mainBtn.disabled = !!ms.disabled || !st;
  msg.placeholder = st ? t(`Message (⌘⏎ to commit on "${st.branch}")`, `Mensaje (⌘⏎ para confirmar en "${st.branch}")`) : t("Message (⌘⏎ to commit)", "Mensaje (⌘⏎ para confirmar)");
  msg.disabled = !st;
  branchLine.replaceChildren();
  groupsBox.replaceChildren();
  if (!ws || stFor !== ws) return;
  if (noRepo || !st) {
    groupsBox.append(h("div", "scm-empty", t("The open folder does not have a git repository.", "La carpeta abierta no tiene un repositorio git.")));
    return;
  }

  // Branch, like VS Code's status bar item: name, then ↓behind ↑ahead.
  const br = h("button", "scm-br");
  br.innerHTML = `${svg("branch")}<span>${st.branch || t("(no branch)", "(sin rama)")}${st.changes.length ? "*" : ""}</span>`;
  br.title = `${st.branch}${st.upstream ? ` → ${st.upstream}` : t(" (no upstream)", " (sin rama remota)")} — ${t("Checkout Branch", "Cambiar de rama")}`;
  br.onclick = () => branchPicker();
  branchLine.append(br);
  if (st.upstream) {
    const sy = h("button", "scm-br sync");
    sy.innerHTML = `${svg("sync")}<span>${st.behind}↓ ${st.ahead}↑</span>`;
    sy.title = t(`Sync Changes with ${st.upstream}`, `Sincronizar cambios con ${st.upstream}`);
    sy.onclick = () => act("scm_sync", {}, (m) => host.toast(m));
    branchLine.append(sy);
  } else if (st.hasHead && st.remotes.length) {
    const pb = h("button", "scm-br sync");
    pb.innerHTML = svg("cloud");
    pb.title = t("Publish Branch", "Publicar rama");
    pb.onclick = () => act("scm_push", {}, (m) => host.toast(m));
    branchLine.append(pb);
  }
  if (st.merging) branchLine.append(h("span", "scm-merging", t("merge in progress", "fusión en curso")));

  for (const g of GROUPS) {
    const list = inGroup(g.id);
    if (!list.length && g.id !== "changes") continue;
    groupsBox.append(groupEl(g.id, g.title, list));
  }
}

function groupEl(id: string, title: string, list: ScmChange[]) {
  const box = h("div", "scm-group");
  const open = !folded.has(id);
  const head = h("div", "scm-row scm-ghead");
  head.innerHTML = svg(open ? "down" : "right", "tw");
  head.append(h("span", "nm", title));
  head.append(groupActions(id, list), h("span", "scm-badge", String(list.length)));
  head.onclick = () => {
    if (folded.has(id)) folded.delete(id);
    else folded.add(id);
    localStorage.setItem("scm.folded", JSON.stringify([...folded]));
    render();
  };
  box.append(head);
  if (!open) return box;
  const sorted = [...list].sort((a, b) => (viewMode === "list" ? base(a.path).localeCompare(base(b.path)) || a.path.localeCompare(b.path) : a.path.localeCompare(b.path)));
  if (viewMode === "list") for (const c of sorted) box.append(fileRow(c, 1, false));
  else treeRows(box, id, sorted);
  return box;
}

/// Hover actions of a group (or of a folder in tree view).
function groupActions(id: string, list: ScmChange[]) {
  const acts = h("span", "scm-acts");
  if (id === "staged") acts.append(iconBtn("remove", t("Unstage All Changes", "Dejar de almacenar provisionalmente todos los cambios"), () => stageFiles(list, false)));
  else if (id === "conflicts") acts.append(iconBtn("add", t("Stage All Changes (mark resolved)", "Almacenar todos los cambios provisionalmente (marcar resueltos)"), () => stageFiles(list, true)));
  else {
    acts.append(
      iconBtn("discard", t("Discard All Changes", "Descartar todos los cambios"), () => discard(list)),
      iconBtn("add", t("Stage All Changes", "Almacenar todos los cambios provisionalmente"), () => stageFiles(list, true)),
    );
  }
  return acts;
}

interface Dir { name: string; path: string; dirs: Map<string, Dir>; files: ScmChange[] }

function treeRows(box: HTMLElement, gid: string, list: ScmChange[]) {
  const root: Dir = { name: "", path: "", dirs: new Map(), files: [] };
  for (const c of list) {
    let d = root;
    const parts = c.path.split("/");
    parts.slice(0, -1).forEach((p, i) => {
      if (!d.dirs.has(p)) d.dirs.set(p, { name: p, path: parts.slice(0, i + 1).join("/"), dirs: new Map(), files: [] });
      d = d.dirs.get(p)!;
    });
    d.files.push(c);
  }
  const all = (d: Dir): ScmChange[] => [...d.files, ...[...d.dirs.values()].flatMap(all)];
  const walk = (d: Dir, depth: number) => {
    for (const sub of [...d.dirs.values()].sort((a, b) => a.name.localeCompare(b.name))) {
      // Compact folders with a single folder inside: "src/ui".
      let x = sub, name = sub.name;
      while (!x.files.length && x.dirs.size === 1) {
        x = [...x.dirs.values()][0];
        name += "/" + x.name;
      }
      const key = `${gid}:${x.path}`;
      const open = !folded.has(key);
      const r = h("div", "scm-row scm-dir");
      r.style.paddingLeft = `${depth * 8 + 4}px`;
      r.innerHTML = svg(open ? "down" : "right", "tw") + svg("folder", "fo");
      r.append(h("span", "nm", name), groupActions(gid, all(x)));
      r.title = x.path;
      r.onclick = () => {
        if (folded.has(key)) folded.delete(key);
        else folded.add(key);
        localStorage.setItem("scm.folded", JSON.stringify([...folded]));
        render();
      };
      box.append(r);
      if (open) walk(x, depth + 1);
    }
    for (const c of d.files.sort((a, b) => a.path.localeCompare(b.path))) box.append(fileRow(c, depth, true));
  };
  walk(root, 1);
}

function fileRow(c: ScmChange, depth: number, tree: boolean) {
  const r = h("div", `scm-row scm-file m-${c.mark}${tree ? " tree" : ""}`);
  r.style.paddingLeft = `${depth * 8 + (tree ? 20 : 12)}px`;
  r.title = `${c.orig ? `${c.orig} → ` : ""}${c.path} • ${MARK_TITLE[c.mark] ?? c.mark}${c.added != null ? `  (+${c.added} −${c.removed ?? 0})` : ""}`;
  const name = h("span", "nm", base(c.path));
  r.append(host.fileIcon(base(c.path)), name);
  if (!tree) r.append(h("span", "dir", dirOf(c.path)));
  const acts = h("span", "scm-acts");
  if (c.mark !== "D") acts.append(iconBtn("open", t("Open File", "Abrir archivo"), () => host.openPath(c.path)));
  if (c.section === "staged") acts.append(iconBtn("remove", t("Unstage Changes", "Dejar de almacenar provisionalmente los cambios"), () => stageFiles([c], false)));
  else if (c.section === "conflicts") acts.append(iconBtn("add", t("Stage Changes (mark resolved)", "Almacenar cambios provisionalmente (marcar resuelto)"), () => stageFiles([c], true)));
  else acts.append(iconBtn("discard", t("Discard Changes", "Descartar cambios"), () => discard([c])), iconBtn("add", t("Stage Changes", "Almacenar cambios provisionalmente"), () => stageFiles([c], true)));
  r.append(acts, h("span", "letter", c.mark === "C" ? "!" : c.mark));
  r.onclick = () => openChange(c, false);
  r.ondblclick = () => openChange(c, true);
  r.oncontextmenu = (e) => {
    e.preventDefault();
    fileMenu(e.clientX, e.clientY, c);
  };
  return r;
}

function openChange(c: ScmChange, pin: boolean) {
  for (const x of pane.querySelectorAll(".scm-file.sel")) x.classList.remove("sel");
  openDiff({ path: c.path, orig: c.orig, section: c.section, mark: c.mark }, pin);
}

function fileMenu(x: number, y: number, c: ScmChange) {
  const ws = host.ws() ?? "";
  menu(x, y, [
    { label: t("Open Changes", "Abrir cambios"), fn: () => openChange(c, true) },
    { label: t("Open File", "Abrir archivo"), fn: () => host.openPath(c.path), disabled: c.mark === "D" },
    "sep",
    c.section === "staged"
      ? { label: t("Unstage Changes", "Dejar de almacenar provisionalmente los cambios"), fn: () => stageFiles([c], false) }
      : { label: t("Stage Changes", "Almacenar cambios provisionalmente"), fn: () => stageFiles([c], true) },
    { label: t("Discard Changes", "Descartar cambios"), fn: () => discard([c]), disabled: c.section === "conflicts" },
    "sep",
    { label: t("Reveal in Finder", "Mostrar en Finder"), fn: () => invoke("reveal", { path: `${ws}/${c.path}` }).catch(host.toast), disabled: c.mark === "D" },
    { label: t("Copy Path", "Copiar ruta"), fn: () => copy(`${ws}/${c.path}`) },
    { label: t("Copy Relative Path", "Copiar ruta relativa"), fn: () => copy(c.path) },
  ]);
}

function copy(text: string) {
  navigator.clipboard.writeText(text).then(() => host.toast(t(`Copied: ${text}`, `Copiado: ${text}`)), host.toast);
}

// ── popup menu ──

type Item = { label: string; fn: () => void; disabled?: boolean } | "sep";
let menuEl: HTMLElement | null = null;

function menu(x: number, y: number, items: Item[]) {
  menuEl?.remove();
  const m = h("div", "popup scm-menu");
  for (const it of items) {
    if (it === "sep") {
      m.append(h("div", "sep-line"));
      continue;
    }
    const e = h("div", "item" + (it.disabled ? " disabled" : ""), it.label);
    e.onclick = () => {
      if (it.disabled) return;
      close();
      it.fn();
    };
    m.append(e);
  }
  document.body.append(m);
  m.style.left = `${Math.max(4, Math.min(x, window.innerWidth - m.offsetWidth - 4))}px`;
  m.style.top = `${Math.max(4, Math.min(y, window.innerHeight - m.offsetHeight - 4))}px`;
  menuEl = m;
  const close = () => {
    m.remove();
    if (menuEl === m) menuEl = null;
    document.removeEventListener("mousedown", out, true);
    window.removeEventListener("keydown", esc, true);
  };
  const out = (e: MouseEvent) => {
    if (!m.contains(e.target as Node)) close();
  };
  const esc = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      close();
    }
  };
  setTimeout(() => {
    document.addEventListener("mousedown", out, true);
    window.addEventListener("keydown", esc, true);
  });
}

// ── branch picker (like VS Code's "Checkout to…") ──
// A branch opens in a workspace of its own, so what runs here goes on;
// changing this folder's branch is the second choice.

async function branchPicker(create = false) {
  const ws = host.ws();
  if (!ws) return;
  const branches = await invoke<Branch[]>("scm_branches", { path: ws }).catch((e) => {
    host.toast(e);
    return null;
  });
  if (!branches) return;
  const wrap = h("div", "overlay scm-picker");
  const finder = h("div", "finder");
  const input = h("input") as HTMLInputElement;
  input.spellcheck = false;
  const list = h("div", "finder-list");
  finder.append(input, list);
  wrap.append(finder);
  document.body.append(wrap);
  let naming = create;
  let sel = 0;
  type Entry = { label: string; sub: string; icon: string; fn: () => void; here?: () => void };
  const close = () => wrap.remove();
  const entries = (): Entry[] => {
    const q = input.value.trim();
    if (naming)
      return [{ label: q ? t(`Create branch "${q}"`, `Crear rama "${q}"`) : t("Please provide a new branch name", "Escriba el nombre de la nueva rama"), sub: "", icon: "add", ...(q ? { fn: () => own(q), here: () => checkout(q, true) } : { fn: () => {} }) }];
    const ql = q.toLowerCase();
    const out: Entry[] = [];
    if (q && !branches.some((b) => b.name === q)) out.push({ label: t(`Create branch "${q}"`, `Crear rama "${q}"`), sub: "", icon: "add", fn: () => own(q), here: () => checkout(q, true) });
    else out.push({ label: t("Create new branch…", "Crear nueva rama…"), sub: "", icon: "add", fn: () => ((naming = true), (sel = 0), draw()) });
    for (const b of branches) {
      if (ql && !b.name.toLowerCase().includes(ql)) continue;
      const at = b.current ? null : host.openIn(local(b));
      out.push({
        label: b.name,
        sub: `${b.current ? t("current · ", "actual · ") : at ? t("open · ", "abierta · ") : ""}${b.remote ? t("remote branch · ", "rama remota · ") : ""}${b.hash} · ${b.date}`,
        icon: b.remote ? "cloud" : "branch",
        fn: () => (close(), at ? host.goTo(at) : b.current ? undefined : host.ownWorkspace(local(b), b.name)),
        // git has a branch in one folder at a time.
        here: b.current || at ? undefined : () => checkout(b.name, false),
      });
    }
    return out;
  };
  /// `origin/x` is worked on as x.
  const local = (b: Branch) => (b.remote ? b.name.slice(b.name.indexOf("/") + 1) : b.name);
  const own = (name: string) => {
    close();
    host.ownWorkspace(name, branches.find((b) => b.current)?.name);
  };
  const checkout = async (name: string, create: boolean) => {
    close();
    const n = host.working();
    // A new one from here changes no file.
    if (n && !create && !(await host.confirm(
      t(`${n} agent(s) working in this folder: changing its branch changes the files under them. Change it anyway?`, `Hay ${n} agente(s) trabajando en esta carpeta: si cambias la rama, les cambian los ficheros. ¿Cambiarla igualmente?`),
      t("Change branch", "Cambiar rama"),
    ))) return;
    if (host.ws() !== ws) return;
    act("scm_checkout", { name, create }, (m) => host.toast(m));
  };
  const draw = () => {
    input.placeholder = naming ? t("Branch name (Enter to create, Esc to cancel)", "Nombre de la rama (Enter para crearla, Esc para cancelar)") : t("Open a branch in its own workspace (⌘⏎: in this folder)", "Abrir una rama en su propio workspace (⌘⏎: en esta carpeta)");
    const es = entries();
    sel = Math.max(0, Math.min(sel, es.length - 1));
    list.replaceChildren();
    es.forEach((e, i) => {
      const it = h("div", "item" + (i === sel ? " sel" : ""));
      it.innerHTML = svg(e.icon);
      it.append(h("span", "", e.label), h("span", "sub", e.sub));
      it.onclick = () => e.fn();
      if (e.here) {
        const b = h("button", "here-btn", naming || e.icon === "add" ? t("Create here", "Crear aquí") : t("Switch here", "Cambiar aquí"));
        b.title = t("In this same folder (⌘⏎)", "En esta misma carpeta (⌘⏎)");
        b.onclick = (ev) => {
          ev.stopPropagation();
          e.here!();
        };
        it.append(b);
      } else if (e.icon !== "add") it.append(h("span", "here-btn none"));
      list.append(it);
    });
    list.querySelector(".item.sel")?.scrollIntoView({ block: "nearest" });
  };
  input.oninput = () => {
    sel = 0;
    draw();
  };
  input.onkeydown = (e) => {
    const n = entries().length;
    if (e.key === "ArrowDown") sel = Math.min(sel + 1, n - 1);
    else if (e.key === "ArrowUp") sel = Math.max(sel - 1, 0);
    else if (e.key === "Enter") {
      const it = entries()[sel];
      // Or the same key would also press the dialog's button.
      e.preventDefault();
      e.stopPropagation();
      e.metaKey || e.ctrlKey ? it?.here?.() : it?.fn();
      return;
    } else if (e.key === "Escape") {
      e.stopPropagation();
      return close();
    } else return;
    e.preventDefault();
    draw();
  };
  wrap.onmousedown = (e) => {
    if (e.target === wrap) close();
  };
  draw();
  input.focus();
}
