// Scheduled tasks: a bot or a shell command on a schedule (every N
// minutes/hours, daily, weekdays or cron), saved in `schedules.json`. The
// backend runs them while the app is open; this pane lists and edits them.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { bots, loadBots } from "./bots";
import { button, checkbox, ctx, dateTime, el, field, input, relTime, select, wsLabel } from "./ext";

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
      return w.minutes % 60 === 0 ? `cada ${w.minutes / 60} h` : `cada ${w.minutes} min`;
    case "daily":
      return `cada día a las ${w.at}`;
    case "weekdays":
      return `L-V a las ${w.at}`;
    case "cron":
      return `cron ${w.expr}`;
  }
}

function actionText(s: Schedule): string {
  if (s.action.kind === "command") return `$ ${s.action.command}`;
  const id = s.action.bot;
  return `bot ${bots.find((b) => b.id === id)?.name ?? "(eliminado)"}`;
}

function result(r: Run): [string, string] {
  if (r.error) return ["err", r.error];
  if (r.code == null) return ["", "en curso"];
  return r.code === 0 ? ["ok", "código 0"] : ["err", `código ${r.code}`];
}

export function renderTasks() {
  if (!pane) return;
  const head = el("div", "pane-head");
  head.append(el("span", "grow", "Tareas programadas"), button("＋", "Nueva tarea", () => edit(newTask())));
  const body = el("div", "auto-body");
  if (editing) body.append(form(editing));
  else if (!tasks.length) {
    body.append(el("p", "auto-empty", "Ejecuta un bot o un comando cada cierto tiempo, a una hora o con una expresión cron. Funcionan mientras Deck esté abierto."));
    body.append(button("Crear tarea", "", () => edit(newTask()), "primary"));
  } else {
    for (const s of tasks) body.append(row(s));
  }
  pane.replaceChildren(head, body);
}

function row(s: Schedule): HTMLElement {
  const box = el("div", "auto-task" + (s.enabled ? "" : " off"));
  const r = el("div", "auto-item");
  const [tog, c] = checkbox("", s.enabled);
  tog.title = s.enabled ? "Activada" : "Desactivada";
  c.onchange = async () => {
    await invoke("schedule_toggle", { id: s.id, enabled: c.checked }).catch(ctx.toast);
    loadTasks();
  };
  tog.onclick = (e) => e.stopPropagation();
  const txt = el("div", "grow");
  txt.append(el("div", "auto-name", s.name));
  txt.append(el("div", "auto-sub", `${describe(s.when)} · ${actionText(s)}`));
  const last = s.history[s.history.length - 1];
  const next = el("div", "auto-sub");
  next.append(document.createTextNode(s.enabled ? `próxima ${relTime(s.next_run)}` : "desactivada"));
  if (last) {
    const [cls, text] = result(last);
    next.append(document.createTextNode(" · última "), el("span", `res ${cls}`, text));
  }
  if (s.next_run) next.title = dateTime(s.next_run);
  txt.append(next);
  r.append(tog, txt,
    button("▶", "Ejecutar ahora", async () => {
      try {
        await invoke("schedule_run", { id: s.id });
      } catch (e) {
        ctx.toast(e);
      }
      loadTasks();
    }),
    button("✎", "Editar", () => edit(structuredClone(s))),
    button("✕", "Eliminar", async () => {
      if (!(await ctx.confirm(`¿Eliminar la tarea «${s.name}»?`, "Eliminar"))) return;
      await invoke("schedule_delete", { id: s.id }).catch(ctx.toast);
      loadTasks();
    }),
  );
  r.onclick = () => {
    if (open.has(s.id)) open.delete(s.id);
    else open.add(s.id);
    renderTasks();
  };
  box.append(r);
  if (open.has(s.id)) {
    const h = el("div", "auto-history");
    h.append(el("div", "auto-sub", `${wsLabel(s.workspace)}${s.reuse_tab ? " · reutiliza la tab" : ""}${s.catch_up ? " · recupera ejecuciones perdidas" : ""}`));
    if (!s.history.length) h.append(el("div", "muted", "Sin ejecuciones todavía."));
    for (const run of [...s.history].reverse()) {
      const l = el("div", "h-line");
      const [cls, text] = result(run);
      l.append(el("span", "", dateTime(run.at)), el("span", "muted", run.manual ? "a mano" : "programada"), el("span", `res ${cls}`, text));
      l.title = text;
      h.append(l);
    }
    box.append(h);
  }
  return box;
}

function newTask(): Schedule {
  return {
    id: "", name: "", enabled: true, when: { kind: "daily", at: "09:00" },
    action: bots.length ? { kind: "bot", bot: bots[0].id } : { kind: "command", command: "" },
    workspace: ctx.activeWs(), reuse_tab: false, catch_up: false, last_run: null, next_run: null, history: [],
  };
}

async function edit(s: Schedule) {
  await loadBots();
  editing = s;
  renderTasks();
  (pane.querySelector(".auto-form input") as HTMLInputElement | null)?.focus();
}

type WhenUi = "minutes" | "hours" | "daily" | "weekdays" | "cron";

function form(s: Schedule): HTMLElement {
  const f = el("div", "auto-form");
  f.append(el("div", "auto-title", s.id ? "Editar tarea" : "Nueva tarea"));
  const name = input(s.name, "Revisión diaria");
  name.oninput = () => (s.name = name.value);
  f.append(field("Nombre", name, "También es el nombre de la tab"));

  // What.
  const kind = select([["bot", "Ejecutar un bot"], ["command", "Ejecutar un comando de shell"]], s.action.kind);
  const botSel = select(bots.map((b) => [b.id, b.name]), s.action.kind === "bot" ? s.action.bot : bots[0]?.id ?? "");
  const cmd = input(s.action.kind === "command" ? s.action.command : "", "npm test");
  const botRow = field("Bot", bots.length ? botSel : el("span", "muted", "No hay bots: créalos en el panel Bots."));
  const cmdRow = field("Comando", cmd);
  const setAction = () => {
    s.action = kind.value === "bot" ? { kind: "bot", bot: botSel.value } : { kind: "command", command: cmd.value };
    botRow.hidden = kind.value !== "bot";
    cmdRow.hidden = kind.value !== "command";
  };
  kind.onchange = () => {
    setAction();
    fillWs();
  };
  botSel.onchange = setAction;
  cmd.oninput = setAction;
  f.append(field("Qué", kind), botRow, cmdRow);

  // Where.
  const ws = el("select");
  const fillWs = () => {
    const opts: [string, string][] = ctx.workspaces().map((w) => [w.path, w.label]);
    if (kind.value === "bot") opts.unshift(["", "El del bot"]);
    ws.replaceChildren(...opts.map(([v, t]) => Object.assign(el("option", "", t), { value: v })));
    ws.value = s.workspace ?? "";
    if (ws.selectedIndex < 0) ws.selectedIndex = 0;
    s.workspace = ws.value || null;
  };
  ws.onchange = () => (s.workspace = ws.value || null);
  fillWs();
  f.append(field("Workspace", ws));

  // When.
  const w = s.when;
  const ui: WhenUi = w.kind === "every" ? (w.minutes % 60 === 0 ? "hours" : "minutes") : w.kind;
  const whenSel = select([["minutes", "Cada N minutos"], ["hours", "Cada N horas"], ["daily", "Cada día a una hora"], ["weekdays", "Días laborables (L-V) a una hora"], ["cron", "Expresión cron"]], ui);
  const n = input(w.kind === "every" ? String(ui === "hours" ? w.minutes / 60 : w.minutes) : "30");
  n.type = "number";
  n.min = "1";
  const at = input(w.kind === "daily" || w.kind === "weekdays" ? w.at : "09:00");
  at.type = "time";
  const expr = input(w.kind === "cron" ? w.expr : "0 9 * * 1-5", "min hora día mes díasemana");
  const nRow = field("Intervalo", n);
  const atRow = field("Hora", at);
  const exprRow = field("Cron", expr, "5 campos: min hora día mes díasemana (*, */n, a-b, listas, mon-fri)");
  const preview = el("div", "auto-preview muted");
  let seq = 0;
  const setWhen = () => {
    const v = whenSel.value as WhenUi;
    nRow.hidden = v !== "minutes" && v !== "hours";
    atRow.hidden = v !== "daily" && v !== "weekdays";
    exprRow.hidden = v !== "cron";
    const num = Math.max(1, Math.round(Number(n.value) || 1));
    s.when =
      v === "minutes" ? { kind: "every", minutes: num }
      : v === "hours" ? { kind: "every", minutes: num * 60 }
      : v === "cron" ? { kind: "cron", expr: expr.value.trim() }
      : { kind: v, at: at.value || "09:00" };
    const mine = ++seq;
    invoke<number[]>("schedule_preview", { when: s.when, n: 3 })
      .then((list) => {
        if (mine === seq) preview.textContent = list.length ? "Próximas: " + list.map(dateTime).join(" · ") : "Nunca se ejecutaría";
        preview.classList.remove("err");
      })
      .catch((e) => {
        if (mine !== seq) return;
        preview.textContent = String(e);
        preview.classList.add("err");
      });
  };
  for (const e of [whenSel, n, at, expr]) e.addEventListener("input", setWhen);
  f.append(field("Cuándo", whenSel), nRow, atRow, exprRow, preview);
  setAction();
  setWhen();

  const [reuseRow, reuse] = checkbox("Reutilizar la tab de la tarea (si no, una nueva cada vez)", s.reuse_tab);
  reuse.onchange = () => (s.reuse_tab = reuse.checked);
  const [catchRow, catchUp] = checkbox("Si Deck estaba cerrado a su hora, ejecutarla una vez al abrir", s.catch_up);
  catchUp.onchange = () => (s.catch_up = catchUp.checked);
  const [enRow, en] = checkbox("Activada", s.enabled);
  en.onchange = () => (s.enabled = en.checked);
  f.append(reuseRow, catchRow, enRow);

  const buttons = el("div", "f-buttons");
  buttons.append(
    button("Cancelar", "", () => {
      editing = null;
      renderTasks();
    }, ""),
    button("Guardar", "", async () => {
      try {
        await invoke("schedule_save", { schedule: s });
        editing = null;
        await loadTasks();
      } catch (e) {
        ctx.toast(e);
      }
    }, "primary"),
  );
  f.append(buttons);
  return f;
}
