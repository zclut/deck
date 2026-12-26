// Scheduled tasks: a bot or a shell command on a schedule (every N
// minutes/hours, daily, weekdays or cron), saved in `schedules.json`. The
// backend runs them while the app is open; this pane lists and edits them.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { bots, loadBots } from "./bots";
import { t } from "./i18n";
import { button, ctx, dateTime, el, field, input, relTime, select, wsLabel } from "./ext";

type When =
  | { kind: "every"; minutes: number }
  | { kind: "daily"; at: string }
  | { kind: "weekdays"; at: string }
  | { kind: "cron"; expr: string };
type Action = { kind: "bot"; bot: string } | { kind: "command"; command: string };
interface Run { at: number; manual: boolean; tab: string | null; code: number | null; error: string | null }
export interface Schedule {
  id: string;
  name: string;
  enabled: boolean;
  when: When;
  action: Action;
  workspace: string | null;
  reuse_tab: boolean;
  catch_up: boolean;
  last_run: number | null;
  next_run: number | null;
  history: Run[];
}

let tasks: Schedule[] = [];
let editing: Schedule | null = null;
const open = new Set<string>();
let pane: HTMLElement;

export async function loadTasks() {
  tasks = await invoke<Schedule[]>("schedules_list").catch((e) => {
    ctx.toast(e);
    return [] as Schedule[];
  });
  renderTasks();
}

export function initTasks(host: HTMLElement) {
  pane = host;
  listen("schedules", () => {
    if (!editing) loadTasks();
  });
  loadTasks();
  // Keep "en 5 min" fresh.
  setInterval(() => {
    if (!editing && !pane.hidden) renderTasks();
  }, 30_000);
}

export function describe(w: When): string {
  switch (w.kind) {
    case "every":
      return w.minutes % 60 === 0 ? t(`every ${w.minutes / 60} h`, `cada ${w.minutes / 60} h`) : t(`every ${w.minutes} min`, `cada ${w.minutes} min`);
    case "daily":
      return t(`daily at ${w.at}`, `cada día a las ${w.at}`);
    case "weekdays":
      return t(`Mon–Fri at ${w.at}`, `L-V a las ${w.at}`);
    case "cron":
      return `cron ${w.expr}`;
  }
}

function actionText(s: Schedule): string {
  if (s.action.kind === "command") return `$ ${s.action.command}`;
  const id = s.action.bot;
  return `bot ${bots.find((b) => b.id === id)?.name ?? t("(deleted)", "(eliminado)")}`;
}

function result(r: Run): [string, string] {
  if (r.error) return ["err", r.error];
  if (r.code == null) return ["", t("running", "en curso")];
  return r.code === 0 ? ["ok", t("exit 0", "código 0")] : ["err", t(`exit ${r.code}`, `código ${r.code}`)];
}

export function renderTasks() {
  if (!pane) return;
  const head = el("div", "tk-head");
  const titles = el("div", "grow");
  titles.append(el("h1", "tk-title", t("Automations", "Automatizaciones")), el("p", "tk-sub", t("Run a bot or a command every so often, at a set time or with cron. They run while Deck is open.", "Ejecuta un bot o un comando cada cierto tiempo, a una hora o con cron. Funcionan mientras Deck esté abierto.")));
  head.append(titles, button(t("+ New task", "+ Nueva tarea"), t("New task", "Nueva tarea"), () => edit(newTask()), "primary tk-new"));
  const body = el("div", "tk-list");
  if (!tasks.length) {
    const empty = el("div", "tk-empty");
    const ic = el("div", "tk-empty-ic");
    ic.innerHTML = CLOCK;
    empty.append(ic, el("div", "tk-empty-t", t("No tasks yet", "Aún no hay tareas")), el("div", "tk-sub", t("For example: review PRs every day at 9:00 or run the tests every hour.", "Por ejemplo: revisar los PRs cada día a las 9:00 o pasar los tests cada hora.")));
    empty.append(button(t("Create the first one", "Crear la primera"), "", () => edit(newTask()), "primary"));
    body.append(empty);
  } else {
    for (const s of tasks) body.append(row(s));
  }
  pane.replaceChildren(head, body);
}

const CLOCK = `<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/></svg>`;

/// An on/off switch.
function toggle(on: boolean, change: (on: boolean) => void, title = ""): HTMLElement {
  const l = el("label", "switch");
  l.title = title;
  const c = el("input");
  c.type = "checkbox";
  c.checked = on;
  c.onchange = () => change(c.checked);
  l.append(c, el("span", "knob"));
  l.onclick = (e) => e.stopPropagation();
  return l;
}

/// Buttons where one is chosen (a segmented control).
function segmented(options: [string, string][], value: string, pick: (v: string) => void): HTMLElement {
  const box = el("div", "segc");
  for (const [v, label] of options) {
    const b = el("button", v === value ? "on" : "", label);
    b.type = "button";
    b.onclick = () => {
      box.querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
      pick(v);
    };
    box.append(b);
  }
  return box;
}

function row(s: Schedule): HTMLElement {
  const card = el("div", "tk-card" + (s.enabled ? "" : " off") + (open.has(s.id) ? " open" : ""));
  const r = el("div", "tk-row");
  const sw = toggle(s.enabled, async (on) => {
    await invoke("schedule_toggle", { id: s.id, enabled: on }).catch(ctx.toast);
    loadTasks();
  }, s.enabled ? t("Enabled", "Activada") : t("Disabled", "Desactivada"));
  const txt = el("div", "grow tk-main");
  const top = el("div", "tk-line");
  top.append(el("span", "tk-name", s.name), el("span", "tk-pill", describe(s.when)));
  const what = el("div", "tk-what");
  if (s.action.kind === "command") what.append(el("code", "", `$ ${s.action.command}`));
  else what.append(document.createTextNode(actionText(s)));
  what.append(el("span", "tk-dot", "·"), document.createTextNode(wsLabel(s.workspace)));
  txt.append(top, what);
  const side = el("div", "tk-side");
  const next = el("div", "tk-next", s.enabled ? t(`next ${relTime(s.next_run)}`, `próxima ${relTime(s.next_run)}`) : t("paused", "pausada"));
  if (s.next_run) next.title = dateTime(s.next_run);
  side.append(next);
  const last = s.history[s.history.length - 1];
  if (last) {
    const [cls, text] = result(last);
    const l = el("div", `tk-last ${cls}`, t("last: ", "última: ") + (cls === "ok" ? t("ok", "bien") : cls === "err" ? t("failed", "falló") : text));
    l.title = `${dateTime(last.at)} · ${text}`;
    side.append(l);
  }
  const acts = el("div", "tk-acts");
  acts.append(
    button("▶", t("Run now", "Ejecutar ahora"), async () => {
      try {
        await invoke("schedule_run", { id: s.id });
      } catch (e) {
        ctx.toast(e);
      }
      loadTasks();
    }),
    button("✎", t("Edit", "Editar"), () => edit(structuredClone(s))),
    button("✕", t("Delete", "Eliminar"), async () => {
      if (!(await ctx.confirm(t(`Delete the task “${s.name}”?`, `¿Eliminar la tarea «${s.name}»?`), t("Delete", "Eliminar")))) return;
      await invoke("schedule_delete", { id: s.id }).catch(ctx.toast);
      loadTasks();
    }),
  );
  acts.onclick = (e) => e.stopPropagation();
  r.append(sw, txt, side, acts);
  r.onclick = () => {
    if (open.has(s.id)) open.delete(s.id);
    else open.add(s.id);
    renderTasks();
  };
  card.append(r);
  if (open.has(s.id)) {
    const h = el("div", "tk-history");
    const flags = [s.reuse_tab ? t("reuses the tab", "reutiliza la tab") : "", s.catch_up ? t("catches up on missed runs", "recupera ejecuciones perdidas") : ""].filter(Boolean).join(" · ");
    if (flags) h.append(el("div", "tk-sub", flags));
    if (!s.history.length) h.append(el("div", "tk-sub", t("No runs yet.", "Sin ejecuciones todavía.")));
    for (const run of [...s.history].reverse()) {
      const l = el("div", "h-line");
      const [cls, text] = result(run);
      l.append(el("span", `h-dot ${cls}`), el("span", "", dateTime(run.at)), el("span", "muted", run.manual ? t("manual", "a mano") : t("scheduled", "programada")), el("span", `res ${cls}`, text));
      l.title = text;
      h.append(l);
    }
    card.append(h);
  }
  return card;
}

function newTask(): Schedule {
  return {
    id: "", name: "", enabled: true, when: { kind: "daily", at: "09:00" },
    action: bots.length ? { kind: "bot", bot: bots[0].id } : { kind: "command", command: "" },
    workspace: ctx.activeWs(), reuse_tab: false, catch_up: false, last_run: null, next_run: null, history: [],
  };
}

/// New or edit: a modal, like the bots'.
async function edit(s: Schedule) {
  await loadBots();
  editing = s;
  const wrap = el("div", "overlay bot-wrap");
  const box = el("div", "modal bot-modal tk-modal");
  const close = () => {
    editing = null;
    wrap.remove();
    window.removeEventListener("keydown", esc, true);
    loadTasks();
  };
  const esc = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    close();
  };
  window.addEventListener("keydown", esc, true);
  wrap.onmousedown = (e) => {
    // In braces: a handler that returns false cancels the click.
    if (e.target === wrap) close();
  };
  box.append(form(s, close));
  wrap.append(box);
  document.getElementById("app")!.append(wrap);
  (box.querySelector("input") as HTMLInputElement | null)?.focus();
}

type WhenUi = "minutes" | "hours" | "daily" | "weekdays" | "cron";

function form(s: Schedule, close: () => void): HTMLElement {
  const f = el("div", "bot-form");
  const headEl = el("div", "modal-head");
  headEl.append(el("span", "grow", s.id ? t("Edit task", "Editar tarea") : t("New task", "Nueva tarea")), button("✕", t("Close (Esc)", "Cerrar (Esc)"), close));
  const body = el("div", "auto-form bot-body");

  const name = input(s.name, t("Daily review", "Revisión diaria"));
  name.oninput = () => (s.name = name.value);

  // What.
  let kind: "bot" | "command" = s.action.kind;
  const botSel = select(bots.map((b) => [b.id, b.name]), s.action.kind === "bot" ? s.action.bot : bots[0]?.id ?? "");
  const cmd = input(s.action.kind === "command" ? s.action.command : "", "npm test");
  cmd.classList.add("mono");
  const botRow = field("Bot", bots.length ? botSel : el("span", "tk-sub", t("No bots: create them in the Bots panel.", "No hay bots: créalos en el panel Bots.")));
  const cmdRow = field(t("Command", "Comando"), cmd);
  const ws = el("select");
  const fillWs = () => {
    const opts: [string, string][] = ctx.workspaces().map((w) => [w.path, w.label]);
    if (kind === "bot") opts.unshift(["", t("The bot’s own", "El del bot")]);
    ws.replaceChildren(...opts.map(([v, label]) => Object.assign(el("option", "", label), { value: v })));
    ws.value = s.workspace ?? "";
    if (ws.selectedIndex < 0) ws.selectedIndex = 0;
    s.workspace = ws.value || null;
  };
  ws.onchange = () => (s.workspace = ws.value || null);
  const setAction = () => {
    s.action = kind === "bot" ? { kind: "bot", bot: botSel.value } : { kind: "command", command: cmd.value };
    botRow.hidden = kind !== "bot";
    cmdRow.hidden = kind !== "command";
  };
  const kindSeg = segmented([["bot", t("A bot", "Un bot")], ["command", t("A command", "Un comando")]], kind, (v) => {
    kind = v as "bot" | "command";
    setAction();
    fillWs();
  });
  botSel.onchange = setAction;
  cmd.oninput = setAction;
  fillWs();

  const top = el("div", "bot-grid tk-grid2");
  top.append(field(t("Name", "Nombre"), name, t("Also the tab’s name", "También es el nombre de la tab")), field(t("What it runs", "Qué ejecuta"), kindSeg));
  const what = el("div", "bot-grid tk-grid2");
  what.append(botRow, cmdRow, field("Workspace", ws));
  body.append(top, what);

  // When.
  const w = s.when;
  let ui: WhenUi = w.kind === "every" ? (w.minutes % 60 === 0 ? "hours" : "minutes") : w.kind;
  const n = input(w.kind === "every" ? String(ui === "hours" ? w.minutes / 60 : w.minutes) : "30");
  n.type = "number";
  n.min = "1";
  const at = input(w.kind === "daily" || w.kind === "weekdays" ? w.at : "09:00");
  at.type = "time";
  const expr = input(w.kind === "cron" ? w.expr : "0 9 * * 1-5", t("min hour day month weekday", "min hora día mes díasemana"));
  expr.classList.add("mono");
  const nRow = field(t("Every", "Cada"), n);
  const atRow = field(t("At", "A las"), at);
  const exprRow = field("Cron", expr, t("min hour day month weekday (*, */n, a-b, lists, mon-fri)", "min hora día mes díasemana (*, */n, a-b, listas, mon-fri)"));
  const preview = el("div", "tk-preview");
  let seq = 0;
  const setWhen = () => {
    nRow.hidden = ui !== "minutes" && ui !== "hours";
    (nRow.querySelector(".f-label") as HTMLElement).textContent = ui === "hours" ? t("Every (hours)", "Cada (horas)") : t("Every (minutes)", "Cada (minutos)");
    atRow.hidden = ui !== "daily" && ui !== "weekdays";
    exprRow.hidden = ui !== "cron";
    const num = Math.max(1, Math.round(Number(n.value) || 1));
    s.when =
      ui === "minutes" ? { kind: "every", minutes: num }
      : ui === "hours" ? { kind: "every", minutes: num * 60 }
      : ui === "cron" ? { kind: "cron", expr: expr.value.trim() }
      : { kind: ui, at: at.value || "09:00" };
    const mine = ++seq;
    invoke<number[]>("schedule_preview", { when: s.when, n: 3 })
      .then((list) => {
        if (mine !== seq) return;
        preview.replaceChildren(el("span", "tk-prev-l", t("Next", "Próximas")), ...(list.length ? list.map((at) => el("span", "tk-pill", dateTime(at))) : [el("span", "", t("would never run", "nunca se ejecutaría"))]));
        preview.classList.remove("err");
      })
      .catch((e) => {
        if (mine !== seq) return;
        preview.textContent = String(e);
        preview.classList.add("err");
      });
  };
  const whenSeg = segmented([["minutes", t("Minutes", "Minutos")], ["hours", t("Hours", "Horas")], ["daily", t("Daily", "Cada día")], ["weekdays", t("Mon–Fri", "L-V")], ["cron", "Cron"]], ui, (v) => {
    ui = v as WhenUi;
    setWhen();
  });
  for (const e of [n, at, expr]) e.addEventListener("input", setWhen);
  const whenRow = el("div", "bot-grid tk-grid2");
  whenRow.append(nRow, atRow, exprRow);
  body.append(field(t("When", "Cuándo"), whenSeg), whenRow, preview);
  setAction();
  setWhen();

  const opts = el("div", "tk-opts");
  const opt = (label: string, hint: string, on: boolean, set: (v: boolean) => void) => {
    const r = el("div", "tk-opt");
    const txt = el("div", "grow");
    txt.append(el("div", "", label), el("div", "tk-sub", hint));
    r.append(txt, toggle(on, set));
    return r;
  };
  opts.append(
    opt(t("Reuse the tab", "Reutilizar la tab"), t("Otherwise each run opens a new tab.", "Si no, abre una tab nueva en cada ejecución."), s.reuse_tab, (v) => (s.reuse_tab = v)),
    opt(t("Catch up on missed runs", "Recuperar ejecuciones perdidas"), t("If Deck was closed when it was due, it runs once on opening.", "Si Deck estaba cerrado a su hora, la ejecuta una vez al abrir."), s.catch_up, (v) => (s.catch_up = v)),
    opt(t("Enabled", "Activada"), t("Turn it off to pause it without deleting it.", "Desactívala para pausarla sin borrarla."), s.enabled, (v) => (s.enabled = v)),
  );
  body.append(opts);

  const foot = el("div", "modal-foot");
  foot.append(
    el("span", "grow"),
    button(t("Cancel", "Cancelar"), "", close, ""),
    button(s.id ? t("Save", "Guardar") : t("Create task", "Crear tarea"), "", async () => {
      if (!s.name.trim()) return ctx.toast(t("Give the task a name", "Ponle un nombre a la tarea"));
      try {
        await invoke("schedule_save", { schedule: s });
        close();
      } catch (e) {
        ctx.toast(e);
      }
    }, "primary"),
  );
  f.append(headEl, body, foot);
  return f;
}
