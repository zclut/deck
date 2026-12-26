// "Nuevo workspace", like Orca's Create worktree: a git worktree of one of
// the project's folders on a new (or existing) branch, from a branch picked
// in a menu, optionally opening an agent in it.

import { invoke } from "@tauri-apps/api/core";
import { button, el, field, input } from "./ext";
import { integrations, loadIntegrations } from "./integrations";
import { t } from "./i18n";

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

export async function openNewWorkspace(repo?: string) {
  const folders = host.folders();
  if (!folders.length) return host.toast(t("Add a project first", "Añade primero un proyecto"));
  await loadIntegrations().catch(() => {});

  const wrap = el("div", "overlay bot-wrap");
  const box = el("div", "modal bot-modal nw-modal");
  const close = () => {
    wrap.remove();
    window.removeEventListener("keydown", keys, true);
  };

  const proj = el("select");
  for (const f of folders) proj.append(Object.assign(el("option", "", f.label), { value: f.repo }));
  proj.value = repo ?? host.defaultRepo() ?? folders[0].repo;
  if (proj.selectedIndex < 0) proj.selectedIndex = 0;

  const from = el("select");
  const fromHint = el("span", "f-hint", "");
  const name = input("", t("feat/new-screen", "feat/nueva-pantalla"));
  name.classList.add("mono");
  let touched = false;
  name.oninput = () => {
    touched = true;
    sync();
  };

  const agent = el("select");
  agent.append(Object.assign(el("option", "", t("Just a shell", "Solo una shell")), { value: "" }));
  for (const i of integrations.filter((i) => i.command.trim() && i.found !== false)) agent.append(Object.assign(el("option", "", i.name), { value: i.id }));
  agent.value = localStorage.getItem("newws.agent") ?? "";
  if (agent.selectedIndex < 0) agent.value = "";

  const pathNote = el("div", "nw-path");
  const create = button(t("Create", "Crear"), t("Create (⌘⏎)", "Crear (⌘⏎)"), () => go(), "primary") as HTMLButtonElement;
  create.append(el("kbd", "", "⌘⏎"));

  let branches: Branch[] = [];
  const loadBranches = async () => {
    from.replaceChildren(Object.assign(el("option", "", t("Loading branches…", "Cargando ramas…")), { value: "" }));
    try {
      branches = await invoke<Branch[]>("scm_branches", { path: proj.value });
    } catch (e) {
      branches = [];
      host.toast(e);
    }
    const local = branches.filter((b) => !b.remote);
    const remote = branches.filter((b) => b.remote);
    from.replaceChildren();
    const group = (label: string, list: Branch[]) => {
      if (!list.length) return;
      const g = el("optgroup");
      g.label = label;
      for (const b of list) g.append(Object.assign(el("option", "", b.name + (b.current ? t("  (current)", "  (actual)") : "")), { value: b.name }));
      from.append(g);
    };
    group(t("Local", "Locales"), local);
    group(t("Remote", "Remotas"), remote);
    // Start from the remote's default branch when there is one, like Orca.
    const pick = ["origin/main", "origin/master", "origin/dev", "origin/develop"].find((n) => remote.some((b) => b.name === n));
    from.value = local.find((b) => b.current)?.name ?? pick ?? branches[0]?.name ?? "";
    sync();
  };
  proj.onchange = loadBranches;
  from.onchange = () => sync();

  /// The branch the worktree will be on.
  const target = () => (name.value.trim() ? name.value.trim() : "");
  function sync() {
    const b = branches.find((x) => x.name === from.value);
    fromHint.textContent = b ? `${b.date} · ${b.subject}` : "";
    const tgt = target();
    const exists = branches.some((x) => !x.remote && x.name === tgt);
    const repoName = proj.value.split("/").pop() ?? "repo";
    pathNote.replaceChildren();
    if (!tgt) {
      pathNote.append(t("Enter the new branch name.", "Pon el nombre de la rama nueva."));
      create.disabled = true;
      return;
    }
    create.disabled = false;
    pathNote.append(
      exists ? t("Will use the existing branch ", "Usará la rama existente ") : t("New branch ", "Rama nueva "),
      el("code", "", tgt),
      exists ? "" : t(" from ", " desde "),
      exists ? "" : el("code", "", from.value || "HEAD"),
      t(" in ", " en "),
      el("code", "", `../${repoName}-wt/${tgt.replace(/[/\s]/g, "-")}`),
    );
  }

  const go = async () => {
    const branch = target();
    if (!branch || create.disabled) return name.focus();
    create.disabled = true;
    create.firstChild!.textContent = t("Creating…", "Creando…");
    try {
      const ws = await invoke<string>("workspace_create", { repo: proj.value, branch, base: from.value });
      localStorage.setItem("newws.agent", agent.value);
      let tab: string | null = null;
      if (agent.value) tab = await invoke<string>("integration_tab", { path: ws, id: agent.value }).catch((e) => (host.toast(e), null));
      close();
      await host.created(ws, tab);
    } catch (e) {
      host.toast(e);
      create.disabled = false;
      create.firstChild!.textContent = t("Create", "Crear");
    }
  };

  const keys = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      close();
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      e.stopPropagation();
      go();
    }
  };
  window.addEventListener("keydown", keys, true);
  wrap.onmousedown = (e) => {
    // In braces: a handler that returns false cancels the click.
    if (e.target === wrap) close();
  };

  // Suggest a branch name from a free description ("Arreglar login" → arreglar-login).
  name.addEventListener("blur", () => {
    if (touched && name.value && name.value !== slug(name.value) && !name.value.includes("/")) {
      name.value = slug(name.value);
      sync();
    }
  });

  const head = el("div", "modal-head");
  head.append(el("span", "grow", t("New workspace", "Nuevo workspace")), button("✕", t("Close (Esc)", "Cerrar (Esc)"), close));
  const body = el("div", "auto-form bot-body");
  const top = el("div", "bot-grid tk-grid2");
  top.append(field(t("Project", "Proyecto"), proj), field(t("Create from", "Crear desde"), from));
  const fromRow = top.lastElementChild as HTMLElement;
  fromRow.append(fromHint);
  body.append(
    top,
    field(t("Branch name", "Nombre de la rama"), name, t("An existing branch is used as is; otherwise it is created from the selected one.", "Una rama que ya exista se usa tal cual; si no, se crea desde la elegida.")),
    field(t("Agent (optional)", "Agente (opcional)"), agent),
    pathNote,
  );
  const foot = el("div", "modal-foot");
  foot.append(el("span", "grow"), button(t("Cancel", "Cancelar"), "", close, ""), create);
  const f = el("div", "bot-form");
  f.append(head, body, foot);
  box.append(f);
  wrap.append(box);
  document.getElementById("app")!.append(wrap);
  name.focus();
  await loadBranches();
}
