// "Nuevo workspace", like Orca's Create worktree: a git worktree of one of
// the project's folders on a new (or existing) branch, from a branch picked
// in a list with a search, optionally opening an agent in it. The folder of the branch it
// comes from is only read: what is open or working there goes on.

import { invoke } from "@tauri-apps/api/core";
import { button, el, input } from "./ext";
import { integrations, loadIntegrations } from "./integrations";
import { t } from "./i18n";
import { getSetting, setSetting } from "./settings";

export interface FolderChoice {
  label: string;
  /// The folder's repository.
  repo: string;
}
interface Branch { name: string; remote: boolean; current: boolean; date: string; subject: string }

export interface NewWsHost {
  folders(): FolderChoice[];
  /// The folder to offer first (the open workspace's).
  defaultRepo(): string | null;
  /// The workspace of `repo` that is on `branch`, if any.
  openIn(repo: string, branch: string): string | null;
  goTo(ws: string): void;
  toast(e: unknown): void;
  /// The workspace was created (and maybe an agent tab in it).
  created(ws: string, tab: string | null): Promise<void>;
}

let host: NewWsHost;
export function initNewWorkspace(h: NewWsHost) {
  host = h;
}

const slug = (s: string) =>
  s.trim().toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "")
    .replace(/[^a-z0-9/._-]+/g, "-").replace(/-+/g, "-").replace(/^[-/.]+|[-/.]+$/g, "");

/// What the dialog starts with: the branch to come from, or a name (one that
/// exists is opened as it is). `among`: the folders to choose from, when
/// there is more than one; without it, only the given one.
export interface NewWsStart { base?: string; name?: string; among?: string[] }

/// A small "i" that explains on hover or focus.
function info(text: string): HTMLElement {
  const i = el("button", "nw-info", "i");
  i.type = "button";
  i.dataset.tip = text;
  i.setAttribute("aria-label", text);
  i.onclick = (e) => e.preventDefault();
  return i;
}

/// A select of branches with a search on top.
function branchSelect(changed: () => void) {
  const box = el("div", "nw-combo");
  const btn = el("button", "nw-pick");
  btn.type = "button";
  const pop = el("div", "nw-pop");
  pop.hidden = true;
  const find = input("", t("Search branch…", "Buscar rama…"));
  const list = el("div", "nw-list");
  pop.append(find, list);
  box.append(btn, pop);
  let all: Branch[] = [], value = "", shown: string[] = [], at = 0;

  const label = () => {
    btn.replaceChildren(el("span", "br", "⎇"), el("span", "nw-name", value || t("Loading…", "Cargando…")));
    btn.title = value;
  };
  const set = (v: string) => {
    value = v;
    label();
  };
  const open = (yes: boolean) => {
    pop.hidden = !yes;
    btn.classList.toggle("open", yes);
    if (!yes) return;
    find.value = "";
    draw();
    at = Math.max(0, shown.indexOf(value));
    mark();
    find.focus();
  };
  const choose = (v: string | undefined) => {
    if (!v) return;
    set(v);
    open(false);
    btn.focus();
    changed();
  };
  const mark = () => {
    const rows = list.querySelectorAll(".nw-opt");
    rows.forEach((r, i) => r.classList.toggle("sel", i === at));
    rows[at]?.scrollIntoView({ block: "nearest" });
  };
  const draw = () => {
    const words = find.value.toLowerCase().split(/\s+/).filter(Boolean);
    const found = all.filter((b) => words.every((w) => b.name.toLowerCase().includes(w)));
    shown = [];
    list.replaceChildren();
    for (const remote of [false, true]) {
      const some = found.filter((b) => b.remote === remote);
      if (!some.length) continue;
      list.append(el("div", "nw-group", remote ? t("Remote", "Remotas") : t("Local", "Locales")));
      for (const b of some) {
        const r = el("div", "nw-opt" + (b.name === value ? " on" : ""));
        r.title = b.subject ? `${b.name}\n${b.subject}` : b.name;
        r.append(el("span", "nw-name", b.name), el("span", "nw-date", b.date));
        const v = b.name;
        r.onclick = () => choose(v);
        list.append(r);
        shown.push(v);
      }
    }
    if (!shown.length) list.append(el("div", "nw-none", t("No branch like that", "No hay ninguna rama así")));
  };
  find.oninput = () => {
    draw();
    at = 0;
    mark();
  };
  find.onkeydown = (e) => {
    if (e.key === "ArrowDown") at = Math.min(at + 1, shown.length - 1);
    else if (e.key === "ArrowUp") at = Math.max(at - 1, 0);
    else if (e.key === "Enter" && !e.metaKey && !e.ctrlKey) choose(shown[at]);
    else return;
    e.preventDefault();
    e.stopPropagation();
    mark();
  };
  btn.onclick = () => open(pop.hidden);
  label();
  return {
    box,
    set,
    get value() {
      return value;
    },
    get isOpen() {
      return !pop.hidden;
    },
    close: () => open(false),
    fill(b: Branch[]) {
      all = b;
      if (!pop.hidden) draw();
    },
  };
}

export async function openNewWorkspace(repo?: string, start: NewWsStart = {}) {
  const every = host.folders();
  if (!every.length) return host.toast(t("Add a project first", "Añade primero un proyecto"));
  await loadIntegrations().catch(() => {});

  // The project is the one it was asked in: only its folders can be chosen.
  const first = every.find((f) => f.repo === (repo ?? host.defaultRepo())) ?? null;
  const some = first ? every.filter((f) => f === first || start.among?.includes(f.repo)) : every;
  let repoNow = (first ?? some[0]).repo;

  const wrap = el("div", "overlay bot-wrap");
  const box = el("div", "modal nw-modal");
  const close = () => {
    wrap.remove();
    window.removeEventListener("keydown", keys, true);
  };

  let where: HTMLElement;
  if (some.length > 1) {
    const s = el("select", "nw-where");
    for (const f of some) s.append(Object.assign(el("option", "", f.label), { value: f.repo }));
    s.value = repoNow;
    s.onchange = () => {
      repoNow = s.value;
      loadBranches();
    };
    where = s;
  } else {
    where = el("span", "nw-where", some[0].label);
    where.title = repoNow;
  }

  const name = input(start.name ?? "", t("Branch name", "Nombre de la rama"));
  name.classList.add("nw-title");
  name.spellcheck = false;
  name.setAttribute("aria-label", t("Branch name", "Nombre de la rama"));
  // A free description becomes a name ("Arreglar login" → arreglar-login).
  const tidy = () => {
    if (name.value.trim() && !name.value.includes("/")) name.value = slug(name.value);
  };
  name.oninput = () => sync();
  name.onblur = () => {
    tidy();
    sync();
  };
  name.onkeydown = (e) => {
    if (e.key !== "Enter" || e.metaKey || e.ctrlKey || e.isComposing) return;
    e.preventDefault();
    go();
  };

  const from = branchSelect(() => {
    sync();
    lookAtSource();
  });
  const agent = el("select");
  agent.append(Object.assign(el("option", "", t("None", "Ninguno")), { value: "" }));
  for (const i of integrations.filter((i) => i.command.trim() && i.found !== false)) agent.append(Object.assign(el("option", "", i.name), { value: i.id }));
  agent.value = localStorage.getItem("newws.agent") ?? "";
  if (agent.selectedIndex < 0) agent.value = "";

  // What goes to the new folder.
  const option = (text: string, tip: string, on: boolean) => {
    const box = el("input") as HTMLInputElement;
    box.type = "checkbox";
    box.checked = on;
    box.setAttribute("role", "switch");
    const label = el("span", "nw-name", text);
    const row = el("label", "nw-opt-row");
    row.append(label, info(tip), el("span", "grow"), box);
    return { box, label, row };
  };
  const files = option(
    t("Copy .env and node_modules", "Copiar .env y node_modules"),
    t("What git ignores but the project needs to run.", "Lo que git ignora pero el proyecto necesita para arrancar."),
    true,
  );
  const changes = option("", t("Copied to the new branch. They also stay where they are.", "Se copian a la rama nueva. También se quedan donde están."), false);
  const prepare = input("", "pnpm install");
  prepare.classList.add("mono");
  prepare.setAttribute("aria-label", t("Setup command", "Comando de preparación"));
  const prepRow = el("label", "nw-opt-row");
  prepRow.append(
    el("span", "", t("Setup", "Preparación")),
    info(t("Optional command, run in a console of the new branch. Remembered for this folder.", "Comando opcional, se ejecuta en una consola de la rama nueva. Se recuerda para esta carpeta.")),
    prepare,
  );
  const prepared = () => getSetting<Record<string, string>>("prepare") ?? {};

  /// The folder of the branch it comes from, when it is open.
  let source: string | null = null;
  let pending = 0;
  const lookAtSource = async () => {
    const at = (source = host.openIn(repoNow, from.value));
    pending = 0;
    changes.box.checked = false;
    if (at) {
      const n = await invoke<{ changes: number }>("workspace_check", { path: at }).then((c) => c.changes, () => 0);
      // Another one was chosen meanwhile.
      if (source !== at) return;
      pending = n;
    }
    changes.label.textContent = !pending ? t("No uncommitted changes to take", "Sin cambios sin commit que llevar") : pending === 1 ? t("Take 1 uncommitted change", "Llevar 1 cambio sin commit") : t(`Take ${pending} uncommitted changes`, `Llevar ${pending} cambios sin commit`);
    sync();
  };

  const note = el("span", "nw-note");
  const createText = el("span");
  const create = button("", "", () => go(), "primary") as HTMLButtonElement;
  create.append(createText);

  let branches: Branch[] = [];
  const loadBranches = async () => {
    const repo = repoNow;
    prepare.value = prepared()[repo] ?? "";
    from.set("");
    const got = await invoke<Branch[]>("scm_branches", { path: repo }).catch((e) => (host.toast(e), [] as Branch[]));
    if (repo !== repoNow) return;
    branches = got;
    from.fill(branches);
    const local = branches.filter((b) => !b.remote);
    // Start from the remote's default branch when there is one, like Orca.
    const pick = ["origin/main", "origin/master", "origin/dev", "origin/develop"].find((n) => branches.some((b) => b.remote && b.name === n));
    const base = first && repo === first.repo ? start.base : undefined;
    from.set(base ?? local.find((b) => b.current)?.name ?? pick ?? branches[0]?.name ?? "HEAD");
    sync();
    await lookAtSource();
  };

  function sync() {
    const target = name.value.trim();
    const open = target ? host.openIn(repoNow, target) : null;
    const exists = branches.some((x) => !x.remote && x.name === target);
    createText.textContent = open ? t("Go to it", "Ir a ella") : exists ? t("Open", "Abrir") : t("Create", "Crear");
    create.disabled = !target || busy;
    // Always in its place: the dialog keeps its size.
    changes.box.disabled = !pending || exists || !!open;
    changes.row.classList.toggle("off", changes.box.disabled);
    note.textContent = open ? t("Already open", "Ya está abierta") : exists ? t("Existing branch", "Rama existente") : "";
  }

  let busy = false;
  const go = async () => {
    tidy();
    sync();
    const branch = name.value.trim();
    if (busy) return;
    if (!branch) return name.focus();
    const open = host.openIn(repoNow, branch);
    if (open) {
      close();
      return host.goTo(open);
    }
    busy = true;
    create.disabled = true;
    createText.textContent = t("Creating…", "Creando…");
    const repo = repoNow;
    try {
      const line = prepare.value.trim();
      const all = { ...prepared() };
      if ((all[repo] ?? "") !== line) {
        if (line) all[repo] = line;
        else delete all[repo];
        await setSetting("prepare", Object.keys(all).length ? all : undefined);
      }
      const got = await invoke<{ path: string; warnings: string[] }>("workspace_create", {
        repo, branch, base: from.value,
        from: source,
        changes: changes.box.checked && !changes.box.disabled,
        files: files.box.checked,
      });
      const ws = got.path;
      const setup = line ? await invoke<string>("prepare_tab", { path: ws, line }).catch((e) => (host.toast(e), null)) : null;
      localStorage.setItem("newws.agent", agent.value);
      let tab: string | null = null;
      if (agent.value) tab = await invoke<string>("integration_tab", { path: ws, id: agent.value }).catch((e) => (host.toast(e), null));
      close();
      await host.created(ws, tab ?? setup);
      got.warnings.forEach((w) => host.toast(w));
    } catch (e) {
      host.toast(e);
      busy = false;
      sync();
    }
  };

  const keys = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      from.isOpen ? from.close() : close();
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      e.stopPropagation();
      go();
    }
  };
  window.addEventListener("keydown", keys, true);
  wrap.onmousedown = (e) => {
    // In braces: a handler that returns false cancels the click.
    if (from.isOpen && !from.box.contains(e.target as Node)) from.close();
    else if (e.target === wrap) close();
  };

  const field = (label: string, what: HTMLElement) => {
    const f = el("div", "nw-field");
    f.append(el("span", "f-label", label), what);
    return f;
  };
  const head = el("div", "nw-head");
  head.append(el("b", "", t("New branch", "Nueva rama")), where, el("span", "grow"), button("✕", t("Close (Esc)", "Cerrar (Esc)"), close));
  const pair = el("div", "nw-pair");
  pair.append(field(t("From", "Desde"), from.box), field(t("Agent", "Agente"), agent));
  const options = el("div", "nw-options");
  options.append(files.row, changes.row, prepRow);
  const foot = el("div", "nw-foot");
  foot.append(note, el("span", "grow"), button(t("Cancel", "Cancelar"), "", close, ""), create);
  box.append(head, name, pair, options, foot);
  wrap.append(box);
  document.getElementById("app")!.append(wrap);
  name.focus();
  await loadBranches();
}
