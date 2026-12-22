// Agent CLIs added by hand (`agents.json`): the editor (a modal), their
// entries in the "new tab" menu and their tab icons.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { button, ctx, el, field, input, select } from "./ext";

export type PromptMode = "arg" | "flag" | "type" | "none";
export interface Integration {
  id: string;
  name: string;
  command: string;
  args: string;
  icon: string;
  color: string;
  prompt: PromptMode;
  prompt_flag: string;
  type_delay_ms: number;
  env: Record<string, string>;
  note: string;
  // From the backend, not saved:
  found?: boolean;
  resolved?: string | null;
  kind?: string;
}

export let integrations: Integration[] = [];
const listeners: (() => void)[] = [];
export function onIntegrations(f: () => void) {
  listeners.push(f);
}

export async function loadIntegrations() {
  try {
    integrations = await invoke<Integration[]>("integrations_list");
  } catch (e) {
    integrations = [];
    ctx.toast(e);
  }
  listeners.forEach((f) => f());
}
listen("integrations", () => loadIntegrations());

export function integration(id: string) {
  return integrations.find((i) => i.id === id);
}

/// Icon of an integration (or of the integration a tab kind belongs to).
export function integrationIcon(i: Integration | undefined): HTMLElement | null {
  if (!i) return null;
  const s = el("span", "ico", i.icon || "•");
  if (i.color) s.style.color = i.color;
  return s;
}
export function iconForKind(kind: string): HTMLElement | null {
  return integrationIcon(integrations.find((i) => i.kind === kind && i.command.trim()));
}

/// Is a detected template ("claude", "codex"…) already an integration?
export function coversTemplate(label: string): boolean {
  return integrations.some((i) => i.command.trim() === label);
}

/// Entries for the "new tab" menu.
export function menuEntries(): { icon: HTMLElement; label: string; sub: string; go: () => void }[] {
  // Only agents whose program is installed (⌘T must not offer the others).
  return integrations
    .filter((i) => i.command.trim() && i.found !== false)
    .map((i) => ({
      icon: integrationIcon(i)!,
      label: i.name,
      sub: "",
      go: () => integrationTab(i.id),
    }));
}

async function integrationTab(id: string) {
  const ws = ctx.activeWs();
  if (!ws) return;
  try {
    const tab = await invoke<string>("integration_tab", { path: ws, id });
    await ctx.focusTab(ws, tab);
  } catch (e) {
    ctx.toast(e);
  }
}

// ── editor ──────────────────────────────────────────────────────────────

const PROMPT_MODES: [PromptMode, string][] = [
  ["arg", "Argumento final (agente \"prompt\")"],
  ["flag", "Tras un flag (agente -p \"prompt\")"],
  ["type", "Escribirlo en la tab al arrancar"],
  ["none", "No acepta prompt"],
];

let draft: Integration[] = [];
let sel = 0;
let wrap: HTMLElement | null = null;

const blank = (): Integration => ({
  id: "", name: "Nuevo agente", command: "", args: "", icon: "•", color: "#a1a1a6", prompt: "arg",
  prompt_flag: "", type_delay_ms: 2500, env: {}, note: "",
});

export async function openAgentsEditor(focusId?: string) {
  await loadIntegrations();
  draft = integrations.map((i) => ({ ...i, env: { ...i.env } }));
  sel = Math.max(0, draft.findIndex((i) => i.id === focusId));
  if (!wrap) {
    wrap = el("div", "overlay");
    wrap.id = "agents-wrap";
    wrap.onmousedown = (e) => {
      if (e.target === wrap) closeEditor();
    };
    document.getElementById("app")!.append(wrap);
  }
  wrap.hidden = false;
  render();
  window.addEventListener("keydown", escKey, true);
}

function escKey(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.stopPropagation();
    closeEditor();
  }
}

function closeEditor() {
  if (wrap) wrap.hidden = true;
  window.removeEventListener("keydown", escKey, true);
}

function render() {
  if (!wrap) return;
  const box = el("div", "modal agents");
  const head = el("div", "modal-head");
  head.append(el("span", "grow", "Agentes"), button("✕", "Cerrar (Esc)", closeEditor));
  const body = el("div", "modal-body");
  const list = el("div", "a-list");
  draft.forEach((i, n) => {
    const r = el("div", "a-item" + (n === sel ? " sel" : ""));
    r.append(integrationIcon(i)!, el("span", "grow", i.name || "(sin nombre)"));
    r.append(statusDot(i));
    r.onclick = () => {
      sel = n;
      render();
    };
    list.append(r);
  });
  const add = el("div", "a-actions");
  add.append(
    button("+ Añadir", "Añadir un agente a mano", () => {
      draft.push(blank());
      sel = draft.length - 1;
      render();
    }, ""),
    button("Presets", "Añadir los presets que falten (Claude, Codex, Copilot, Gemini, Antigravity)", addPresets, ""),
  );
  const left = el("div", "a-left");
  left.append(list, add);
  body.append(left, form(draft[sel]));
  const foot = el("div", "modal-foot");
  foot.append(
    el("span", "muted grow", "Se guardan en ~/.config/deck/agents.json"),
    button("Cancelar", "", closeEditor, ""),
    button("Guardar", "", save, "primary"),
  );
  box.append(head, body, foot);
  wrap.replaceChildren(box);
}

function statusDot(i: Integration): HTMLElement {
  if (!i.command.trim()) return el("span", "pill warn", "sin comando");
  if (i.found === undefined) return el("span", "pill", "sin guardar");
  return i.found ? el("span", "pill ok", "en PATH") : el("span", "pill err", "no encontrado");
}

function form(i: Integration | undefined): HTMLElement {
  const f = el("div", "a-form");
  if (!i) {
    f.append(el("p", "muted", "No hay agentes. Añade uno o los presets."));
    return f;
  }
  const changed = () => {
    // Status is the saved command's; an edit makes it unknown.
    i.found = undefined;
    const item = wrap?.querySelectorAll(".a-item")[sel];
    if (item) {
      item.querySelector(".grow")!.textContent = i.name || "(sin nombre)";
      item.lastElementChild!.replaceWith(statusDot(i));
      item.firstElementChild!.replaceWith(integrationIcon(i)!);
    }
  };
  const bind = <T extends HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>(e: T, set: (v: string) => void) => {
    e.oninput = () => {
      set(e.value);
      changed();
    };
    return e;
  };
  if (i.note) f.append(el("div", "a-note", i.note));
  f.append(field("Nombre", bind(input(i.name), (v) => (i.name = v))));
  const cmd = bind(input(i.command, "claude, /usr/local/bin/mi-agente…"), (v) => (i.command = v));
  const where = i.found === undefined ? "" : i.found ? `Encontrado: ${i.resolved}` : i.command.trim() ? "No está en PATH ni es un ejecutable" : "";
  f.append(field("Comando", cmd, where));
  f.append(field("Argumentos por defecto", bind(input(i.args, "--model sonnet"), (v) => (i.args = v)), "Separados como en la shell; admite comillas"));
  const look = el("div", "f-inline");
  const ic = bind(input(i.icon, "✻"), (v) => (i.icon = v));
  ic.maxLength = 3;
  ic.className = "f-icon";
  const color = bind(input(i.color || "#a1a1a6"), (v) => (i.color = v));
  color.type = "color";
  look.append(ic, color);
  f.append(field("Icono y color", look));
  const mode = bind(select(PROMPT_MODES, i.prompt), (v) => {
    i.prompt = v as PromptMode;
    flagRow.hidden = i.prompt !== "flag";
    delayRow.hidden = i.prompt !== "type";
  });
  f.append(field("Cómo recibe el prompt inicial", mode));
  const flagRow = field("Flag del prompt", bind(input(i.prompt_flag, "-p"), (v) => (i.prompt_flag = v)));
  flagRow.hidden = i.prompt !== "flag";
  const delay = bind(input(String(i.type_delay_ms), "2500"), (v) => (i.type_delay_ms = Math.max(0, Number(v) || 0)));
  delay.type = "number";
  const delayRow = field("Espera antes de escribir (ms)", delay);
  delayRow.hidden = i.prompt !== "type";
  f.append(flagRow, delayRow);
  const env = el("textarea");
  env.rows = 3;
  env.spellcheck = false;
  env.placeholder = "CLAVE=valor (una por línea)";
  env.value = Object.entries(i.env).map(([k, v]) => `${k}=${v}`).join("\n");
  bind(env, (v) => {
    i.env = {};
    for (const line of v.split("\n")) {
      const at = line.indexOf("=");
      if (at > 0) i.env[line.slice(0, at).trim()] = line.slice(at + 1);
    }
  });
  f.append(field("Variables de entorno", env));
  const del = button("Eliminar agente", "", async () => {
    if (!(await ctx.confirm(`¿Eliminar «${i.name}» de la lista? Se aplica al guardar.`, "Eliminar"))) return;
    draft.splice(sel, 1);
    sel = Math.max(0, sel - 1);
    render();
  }, "danger-text");
  f.append(del);
  return f;
}

async function addPresets() {
  const presets = await invoke<Integration[]>("integrations_presets").catch(() => [] as Integration[]);
  let added = 0;
  for (const p of presets) {
    if (!draft.some((d) => d.id === p.id)) {
      draft.push(p);
      added++;
    }
  }
  ctx.toast(added ? `Añadidos ${added} presets` : "Ya están todos los presets");
  render();
}

async function save() {
  const list = draft.map(({ found: _f, resolved: _r, kind: _k, ...rest }) => rest);
  try {
    await invoke("integrations_save", { list });
    const id = draft[sel]?.id;
    await loadIntegrations();
    draft = integrations.map((i) => ({ ...i, env: { ...i.env } }));
    sel = Math.max(0, draft.findIndex((i) => i.id === id));
    if (id === "" && draft.length) sel = draft.length - 1;
    render();
    ctx.toast("Agentes guardados");
  } catch (e) {
    ctx.toast(e);
  }
}
