// Easy arguments for a bot's agent: the model and the usual options of
// each known CLI as menus and switches, with the rest as free text. They
// all end up in the bot's `args` string, so nothing else changes.

import { invoke } from "@tauri-apps/api/core";
import { el } from "./ext";
import { t } from "./i18n";

/// The models worth showing first: the newest of each Claude family, or
/// the first few of the others.
export function main(agent: string, list: [string, string][]): string[] {
  if (agent !== "claude") return list.slice(0, 3).map(([id]) => id);
  const seen = new Set<string>();
  const out: string[] = [];
  for (const [id] of list) {
    const fam = /^claude-(opus|sonnet|haiku|fable)/.exec(id)?.[1] ?? id;
    if (!seen.has(fam)) {
      seen.add(fam);
      out.push(id);
    }
  }
  return out;
}

/// The agent's own model list, asked once per app run.
const models = new Map<string, Promise<[string, string][]>>();
export function cachedModels(agent: string): Promise<[string, string][]> {
  let p = models.get(agent);
  if (!p) {
    p = invoke<[string, string][]>("agent_models", { agent }).catch(() => []);
    models.set(agent, p);
    p.then((l) => l.length || models.delete(agent)); // retry next time if it failed
  }
  return p;
}

interface Choice {
  label: string;
  flag: string;
  /// [value, label]; "" is the CLI's default (the flag is left out).
  values: [string, string][];
  /// A value can also be typed (e.g. a model the list does not have).
  custom?: boolean;
  hint?: string;
  /// The models come from the agent itself (`agent_models`); `values`
  /// is what shows until they arrive (or if they can't be read).
  live?: string;
  /// Always offered after the live list (e.g. Claude's "latest" aliases).
  extra?: [string, string][];
}
interface Toggle {
  label: string;
  args: string[];
  hint?: string;
  danger?: boolean;
}
interface Spec {
  choices: Choice[];
  toggles: Toggle[];
}

const SPECS: Record<string, Spec> = {
  claude: {
    choices: [
      {
        label: t("Model", "Modelo"),
        flag: "--model",
        custom: true,
        live: "claude",
        values: [
          ["", t("Default", "Por defecto")],
          ["claude-opus-5-6", "Opus 5.6"],
          ["claude-sonnet-5-6", "Sonnet 5.6"],
          ["claude-haiku-5-5", "Haiku 5.5"],
          ["claude-fable-5-2", "Fable 5.2"],
        ],
        extra: [
          ["opus", t("Opus (always the latest)", "Opus (siempre la última)")],
          ["sonnet", t("Sonnet (always the latest)", "Sonnet (siempre la última)")],
          ["haiku", t("Haiku (always the latest)", "Haiku (siempre la última)")],
        ],
        hint: t(
          "The list comes from your Claude account. A fixed version never changes by itself; “always the latest” uses the newest of that family.",
          "La lista sale de tu cuenta de Claude. Una versión fija no cambia sola; «siempre la última» usa la más nueva de esa familia.",
        ),
      },
      {
        label: t("Permissions", "Permisos"),
        flag: "--permission-mode",
        values: [
          ["", t("Ask (default)", "Preguntar (por defecto)")],
          ["plan", t("Plan only", "Solo planificar")],
          ["acceptEdits", t("Accept edits", "Aceptar ediciones")],
          ["bypassPermissions", t("Never ask", "Sin preguntar nada")],
        ],
        hint: t("“Never ask” lets it run any command.", "«Sin preguntar nada» deja que ejecute cualquier comando."),
      },
    ],
    toggles: [{ label: t("Continue the last conversation", "Seguir la última conversación"), args: ["--continue"] }],
  },
  codex: {
    choices: [
      { label: t("Model", "Modelo"), flag: "-m", custom: true, live: "codex", values: [["", t("Default", "Por defecto")], ["gpt-5-codex", "GPT-5 Codex"], ["gpt-5", "GPT-5"]], hint: t("The list is the one Codex keeps in ~/.codex/models_cache.json.", "La lista es la que Codex guarda en ~/.codex/models_cache.json.") },
      {
        label: "Sandbox",
        flag: "-s",
        values: [["", t("Default", "Por defecto")], ["read-only", t("Read only", "Solo lectura")], ["workspace-write", t("Write in the workspace", "Escribir en el workspace")], ["danger-full-access", t("Full access", "Acceso total")]],
      },
    ],
    toggles: [
      { label: t("Automatic (--full-auto)", "Automático (--full-auto)"), args: ["--full-auto"] },
      { label: t("Web search", "Buscar en la web"), args: ["--search"] },
    ],
  },
  gemini: {
    choices: [{ label: t("Model", "Modelo"), flag: "-m", custom: true, values: [["", t("Default", "Por defecto")], ["gemini-2.5-pro", "Gemini 2.5 Pro"], ["gemini-2.5-flash", "Gemini 2.5 Flash"]] }],
    toggles: [{ label: t("Approve everything (--yolo)", "Aprobar todo (--yolo)"), args: ["--yolo"], danger: true }],
  },
  copilot: {
    choices: [{ label: t("Model", "Modelo"), flag: "--model", custom: true, values: [["", t("Default", "Por defecto")], ["claude-sonnet-4.5", "Claude Sonnet 4.5"], ["gpt-5", "GPT-5"]] }],
    toggles: [{ label: t("Allow all tools", "Permitir todas las herramientas"), args: ["--allow-all-tools"], danger: true }],
  },
};

/// The spec for an agent's command (`claude`, `/opt/bin/codex`…).
function specFor(command: string): Spec | null {
  const base = command.trim().split(/\s+/)[0]?.split("/").pop() ?? "";
  return SPECS[base] ?? null;
}

/// Split like a shell (quotes and backslashes), enough for flags.
export function splitArgs(s: string): string[] {
  const out: string[] = [];
  let cur = "";
  let q: string | null = null;
  let any = false;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (q) {
      if (c === q) q = null;
      else if (c === "\\" && q === '"' && i + 1 < s.length) cur += s[++i];
      else cur += c;
    } else if (c === '"' || c === "'") {
      q = c;
      any = true;
    } else if (c === "\\" && i + 1 < s.length) {
      cur += s[++i];
      any = true;
    } else if (/\s/.test(c)) {
      if (cur || any) out.push(cur);
      cur = "";
      any = false;
    } else cur += c;
  }
  if (cur || any) out.push(cur);
  return out;
}

function quote(a: string): string {
  return /^[\w@%+=:,./-]+$/.test(a) ? a : `'${a.replace(/'/g, `'\\''`)}'`;
}
const join = (list: string[]) => list.map(quote).join(" ");

interface Parsed {
  choice: Map<string, string>;
  toggle: Set<number>;
  extra: string;
}

function parse(spec: Spec, args: string): Parsed {
  let list = splitArgs(args);
  const choice = new Map<string, string>();
  for (const c of spec.choices) {
    for (let i = 0; i < list.length; i++) {
      if (list[i] === c.flag && i + 1 < list.length) {
        choice.set(c.flag, list[i + 1]);
        list.splice(i, 2);
        break;
      }
      if (list[i].startsWith(c.flag + "=")) {
        choice.set(c.flag, list[i].slice(c.flag.length + 1));
        list.splice(i, 1);
        break;
      }
    }
  }
  const toggle = new Set<number>();
  spec.toggles.forEach((t, ti) => {
    const i = list.findIndex((_, k) => t.args.every((a, j) => list[k + j] === a));
    if (i >= 0) {
      toggle.add(ti);
      list = [...list.slice(0, i), ...list.slice(i + t.args.length)];
    }
  });
  return { choice, toggle, extra: join(list) };
}

function build(spec: Spec, p: Parsed): string {
  const out: string[] = [];
  for (const c of spec.choices) {
    const v = p.choice.get(c.flag);
    if (v) out.push(c.flag, v);
  }
  spec.toggles.forEach((t, i) => p.toggle.has(i) && out.push(...t.args));
  return [join(out), p.extra.trim()].filter(Boolean).join(" ");
}

/// The editor for `args` of an agent run as `command`. `change` gets the
/// new args string on every edit.
export function argsEditor(command: string, args: string, change: (args: string) => void): HTMLElement {
  const box = el("div", "args-ed");
  const spec = specFor(command);
  const extra = el("input");
  extra.spellcheck = false;
  extra.className = "mono";
  if (!spec) {
    extra.value = args;
    extra.placeholder = t("--model … (optional)", "--model … (opcional)");
    extra.oninput = () => change(extra.value);
    box.append(row(t("Arguments", "Argumentos"), extra, t("Added to the agent’s command.", "Se añaden al comando del agente.")));
    return box;
  }
  const p = parse(spec, args);
  const emit = () => change(build(spec, p));

  const grid = el("div", "args-grid");
  for (const c of spec.choices) {
    const cur = p.choice.get(c.flag) ?? "";
    const sel = el("select");
    const own = el("input");
    own.className = "mono";
    own.spellcheck = false;
    own.placeholder = t("model name", "nombre del modelo");
    let more = new Set<string>();
    const fill = (values: [string, string][]) => {
      // Main ones, aliases, "Otro…", then the rest (behind "Ver más").
      const all = [...values.filter(([v]) => !more.has(v)), ...(c.extra ?? []), ...values.filter(([v]) => more.has(v))];
      const now = p.choice.get(c.flag) ?? cur;
      const known = all.some(([v]) => v === now);
      const opt = ([v, label]: [string, string]) => {
        const o = Object.assign(el("option", "", label), { value: v });
        if (more.has(v)) o.dataset.more = "";
        return o;
      };
      sel.replaceChildren(...all.filter(([v]) => !more.has(v)).map(opt));
      if (c.custom) sel.append(Object.assign(el("option", "", t("Other…", "Otro…")), { value: "\u0000other" }));
      sel.append(...all.filter(([v]) => more.has(v)).map(opt));
      own.value = known ? "" : now;
      own.hidden = known;
      sel.value = known ? now : "\u0000other";
    };
    fill(c.values);
    if (c.live) {
      cachedModels(c.live).then((list) => {
        if (!list.length) return;
        // The newest of each family first; the rest behind "Ver más".
        more = new Set(list.map(([id]) => id).filter((id) => !main(c.live!, list).includes(id)));
        fill([["", t("Default", "Por defecto")], ...list.filter(([id]) => !more.has(id)), ...list.filter(([id]) => more.has(id))]);
      });
    }
    sel.onchange = () => {
      const other = sel.value === "\u0000other";
      own.hidden = !other;
      p.choice.set(c.flag, other ? own.value.trim() : sel.value);
      if (other) own.focus();
      emit();
    };
    own.oninput = () => {
      p.choice.set(c.flag, own.value.trim());
      emit();
    };
    const cell = el("div", "args-cell");
    cell.append(sel, own);
    grid.append(row(c.label, cell, c.hint ?? ""));
  }
  box.append(grid);

  if (spec.toggles.length) {
    const chips = el("div", "args-chips");
    spec.toggles.forEach((tg, i) => {
      const chip = el("button", "chip" + (p.toggle.has(i) ? " on" : "") + (tg.danger ? " danger" : ""));
      chip.type = "button";
      chip.textContent = tg.label;
      chip.title = tg.args.join(" ") + (tg.danger ? t(" — the agent acts without asking permission", " — el agente actúa sin pedir permiso") : "");
      chip.onclick = () => {
        p.toggle.has(i) ? p.toggle.delete(i) : p.toggle.add(i);
        chip.classList.toggle("on", p.toggle.has(i));
        emit();
      };
      chips.append(chip);
    });
    box.append(row(t("Options", "Opciones"), chips));
  }

  extra.value = p.extra;
  extra.placeholder = t("other flags (optional)", "otros flags (opcional)");
  extra.oninput = () => {
    p.extra = extra.value;
    emit();
  };
  box.append(row(t("More arguments", "Más argumentos"), extra));
  return box;
}

function row(label: string, input: HTMLElement, hint = ""): HTMLElement {
  const r = el("div", "f-row");
  const l = el("span", "f-label", label);
  if (hint) {
    // An ⓘ beside the label instead of a line of text under the field.
    const i = el("button", "info-btn", "i");
    i.type = "button";
    i.dataset.tip = hint;
    i.setAttribute("aria-label", hint);
    i.onclick = (e) => {
      e.preventDefault();
      i.classList.toggle("show");
    };
    i.onblur = () => i.classList.remove("show");
    l.append(i);
  }
  r.append(l, input);
  return r;
}
