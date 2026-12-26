// Bots: an agent + a prompt (+ arguments, + workspace), saved in
// `bots.json`. "Ejecutar" opens a tab running the agent with the prompt.

import { invoke } from "@tauri-apps/api/core";
import { button, ctx, el, field, input, select, wsLabel } from "./ext";
import { argsEditor } from "./agentopts";
import { t } from "./i18n";
import { integration, integrationIcon, integrations, onIntegrations, openAgentsEditor } from "./integrations";

export interface Bot {
  id: string;
  name: string;
  agent: string;
  prompt: string;
  args: string;
  workspace: string | null;
}

export let bots: Bot[] = [];
let pane: HTMLElement;

export async function loadBots() {
  bots = await invoke<Bot[]>("bots_list").catch((e) => {
    ctx.toast(e);
    return [] as Bot[];
  });
  renderBots();
}

export function initBots(host: HTMLElement) {
  pane = host;
  onIntegrations(() => renderBots());
  loadBots();
}

export async function runBot(id: string) {
  const { rows, cols } = ctx.termSize();
  try {
    const r = await invoke<{ tab: string; ws: string }>("bot_run", { id, ws: ctx.activeWs(), rows, cols });
    await ctx.focusTab(r.ws, r.tab);
  } catch (e) {
    ctx.toast(e);
  }
}

export function renderBots() {
  if (!pane) return;
  const blank = () => edit({ id: "", name: "", agent: integrations.find((i) => i.command.trim())?.id ?? "", prompt: "", args: "", workspace: null });
  const head = el("div", "pane-head");
  head.append(el("span", "grow", "Bots"), button("+", t("New bot", "Nuevo bot"), blank, "lsec-btn"));
  const body = el("div", "auto-body");
  if (!bots.length) {
    const add = el("button", "lnav-new", t("+ New bot", "+ Nuevo bot"));
    add.title = t("A bot saves an agent with a specific prompt. Run it with one click or schedule it in Automations.", "Un bot guarda un agente con un prompt concreto. Ejecútalo con un clic o prográmalo en Automatizaciones.");
    add.onclick = blank;
    body.append(add);
  } else {
    for (const b of bots) {
      const ag = integration(b.agent);
      const r = el("div", "auto-item");
      r.append(integrationIcon(ag) ?? el("span", "ico muted", "?"));
      const txt = el("div", "grow");
      txt.append(el("div", "auto-name", b.name));
      txt.append(el("div", "auto-sub", `${ag?.name ?? t(`agent “${b.agent}” does not exist`, `agente «${b.agent}» no existe`)} · ${wsLabel(b.workspace)}`));
      r.append(txt);
      r.title = b.prompt;
      r.append(
        button("▶", t("Run", "Ejecutar"), () => runBot(b.id)),
        button("✎", t("Edit", "Editar"), () => edit({ ...b })),
        button("✕", t("Delete", "Eliminar"), async () => {
          if (!(await ctx.confirm(t(`Delete the bot “${b.name}”?`, `¿Eliminar el bot «${b.name}»?`), t("Delete", "Eliminar")))) return;
          await invoke("bot_delete", { id: b.id }).catch(ctx.toast);
          loadBots();
        }),
      );
      r.ondblclick = () => runBot(b.id);
      body.append(r);
    }
  }
  pane.replaceChildren(head, body);
}

/// New or edit: a modal over the app.
function edit(b: Bot) {
  const wrap = el("div", "overlay bot-wrap");
  const box = el("div", "modal bot-modal");
  const close = () => {
    wrap.remove();
    window.removeEventListener("keydown", esc, true);
  };
  const esc = (e: KeyboardEvent) => {
    // The agents editor, opened from here, closes first.
    if (e.key !== "Escape" || document.getElementById("agents-wrap")?.hidden === false) return;
    e.stopPropagation();
    close();
  };
  window.addEventListener("keydown", esc, true);
  wrap.onmousedown = (e) => {
    // In braces: a handler that returns false cancels the click.
    if (e.target === wrap) close();
  };
  box.append(form(b, close));
  wrap.append(box);
  document.getElementById("app")!.append(wrap);
  (box.querySelector("input") as HTMLInputElement | null)?.focus();
}

function form(b: Bot, close: () => void): HTMLElement {
  const f = el("div", "bot-form");
  const head = el("div", "modal-head");
  head.append(el("span", "grow", b.id ? t("Edit bot", "Editar bot") : t("New bot", "Nuevo bot")), button("✕", t("Close (Esc)", "Cerrar (Esc)"), close));
  const body = el("div", "auto-form bot-body");
  const name = input(b.name, t("PR reviewer", "Revisor de PR"));
  name.oninput = () => (b.name = name.value);

  const usable = integrations.filter((i) => i.command.trim() || i.id === b.agent);
  const agent = select(usable.map((i) => [i.id, i.name + (i.found === false ? t(" (not found)", " (no encontrado)") : "")]), b.agent);
  const agentRow = el("div", "f-inline");
  agentRow.append(agent, button("⚙", t("Configure agents", "Configurar agentes"), () => openAgentsEditor(b.agent)));
  const top = el("div", "bot-grid");
  top.append(field(t("Name", "Nombre"), name), field(t("Agent", "Agente"), agentRow));
  body.append(top);
  const prompt = el("textarea");
  prompt.rows = 4;
  prompt.value = b.prompt;
  prompt.placeholder = t("Review the uncommitted changes and suggest improvements…", "Revisa los cambios sin commitear y sugiere mejoras…");
  prompt.oninput = () => (b.prompt = prompt.value);
  body.append(field("Prompt", prompt));
  // Model and options of the chosen agent; they live in `args`.
  const argsBox = el("div", "args-host");
  const preview = el("div", "args-preview mono");
  const showPreview = () => {
    const ag = integration(b.agent);
    const p = b.prompt.trim().replace(/\s+/g, " ");
    const parts = [ag?.command.trim() || "?", ag?.args.trim() ?? "", b.args.trim(), p ? `"${p.length > 40 ? p.slice(0, 40) + "…" : p}"` : ""];
    preview.textContent = "$ " + parts.filter(Boolean).join(" ");
  };
  const drawArgs = () => {
    argsBox.replaceChildren(
      argsEditor(integration(b.agent)?.command ?? "", b.args, (a) => {
        b.args = a;
        showPreview();
      }),
    );
    showPreview();
  };
  agent.onchange = () => {
    b.agent = agent.value;
    b.args = ""; // each CLI has its own flags
    drawArgs();
  };
  prompt.addEventListener("input", showPreview);
  drawArgs();
  body.append(argsBox, preview);
  const ws = select([["", t("Whichever is open", "El que esté abierto")], ...ctx.workspaces().map((w) => [w.path, w.label] as [string, string])], b.workspace ?? "");
  ws.onchange = () => (b.workspace = ws.value || null);
  top.append(field("Workspace", ws));
  const row = el("div", "modal-foot");
  row.append(
    el("span", "grow"),
    button(t("Cancel", "Cancelar"), "", close, ""),
    button(b.id ? t("Save", "Guardar") : t("Create bot", "Crear bot"), "", async () => {
      if (!b.name.trim()) return ctx.toast(t("Give the bot a name", "Ponle un nombre al bot"));
      try {
        await invoke("bot_save", { bot: b });
        close();
        await loadBots();
      } catch (e) {
        ctx.toast(e);
      }
    }, "primary"),
  );
  f.append(head, body, row);
  return f;
}
