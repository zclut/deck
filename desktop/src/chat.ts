// The chat view of an agent's tab: the same session as its console, shown
// as messages. The backend reads them from the agent's own files; what is
// written here is typed in the console. When the agent opens a dialog there
// (a permission, a menu), the bottom of the console shows under the chat,
// so it is answered in the real thing.

import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import { el } from "./ext";
import { t } from "./i18n";
import { markdown, type PreviewHost } from "./preview";
import { getSetting } from "./settings";

export type AgentView = "chat" | "terminal";

interface Item { k: "user" | "text" | "thinking" | "tool" | "result" | "note"; id?: string; text: string; input?: Record<string, unknown>; error: boolean }
interface Cursor { file: string; start: number; end: number }
interface Page { cursor: Cursor | null; items: Item[]; fresh: boolean; busy: boolean | null }

export interface ChatHost {
  term(id: string): { term: Terminal; box: HTMLElement; toEnd(): void } | undefined;
  /// "working", "waiting", "done", "idle" or null.
  state(id: string): string | null;
  /// The workspace's folder, for the files a message links to.
  dir(id: string): string;
  links: PreviewHost;
  toast(e: unknown): void;
  /// The view changed: draw the tab again.
  changed(): void;
}

let host: ChatHost;
const area = () => document.getElementById("chat-host")!;

// ── which view ──────────────────────────────────────────────────────────

/// Tabs switched by hand; the rest follow the setting "agentView".
const views: Record<string, AgentView> = JSON.parse(localStorage.getItem("agentViews") || "{}");
const saveViews = () => localStorage.setItem("agentViews", JSON.stringify(views));

export function viewOf(id: string): AgentView {
  return views[id] ?? (getSetting<AgentView>("agentView") === "chat" ? "chat" : "terminal");
}
export function setView(id: string, v: AgentView) {
  views[id] = v;
  saveViews();
  chats.get(id)?.setPeek(false);
  host.changed();
}
/// The setting changed: every tab follows it again.
export function resetViews() {
  for (const k of Object.keys(views)) delete views[k];
  saveViews();
}
export function forgetChat(id: string) {
  delete views[id];
  saveViews();
  chats.delete(id);
}

// ── is there a dialog in the console? ───────────────────────────────────

/// Looks at the end of the console's screen: a list with its cursor on a
/// numbered option, or the keys a dialog explains at its foot.
export function dialogIn(term: Terminal): boolean {
  const b = term.buffer.active;
  const rows: string[] = [];
  for (let y = b.baseY + term.rows - 1; y >= b.baseY && rows.length < 24; y--) {
    const s = b.getLine(y)?.translateToString(true).replace(/[│┃|]/g, " ").trimEnd() ?? "";
    if (s || rows.length) rows.unshift(s);
  }
  if (rows.slice(-4).some((s) => /\besc to (cancel|exit|go back)\b|\benter to (confirm|select|submit|continue)\b/i.test(s))) return true;
  const at = rows.findIndex((s) => /^\s*[❯›]\s*\d+\.\s/.test(s));
  if (at < 0) return false;
  // An empty prompt after it: that was a message, not a menu.
  const after = rows.slice(at + 1);
  return rows.some((s, i) => i !== at && /^\s*\d+\.\s/.test(s)) && !after.some((s) => /^\s*[❯›](\s*$|\s+\D)/.test(s));
}

/// The last row with something on it, to bring it to the bottom.
function lastRow(term: Terminal): number {
  const b = term.buffer.active;
  for (let y = term.rows - 1; y > 0; y--) if (b.getLine(b.viewportY + y)?.translateToString(true).trim()) return y;
  return 0;
}

// ── a conversation ──────────────────────────────────────────────────────

const chats = new Map<string, Chat>();
let shown: Chat | null = null;

class Chat {
  root = el("div", "chat");
  scroll = el("div", "ch-scroll");
  more = el("button", "ch-more", t("Show earlier messages", "Ver mensajes anteriores"));
  list = el("div", "ch-list");
  status = el("div", "ch-status");
  input = el("textarea", "ch-input") as HTMLTextAreaElement;
  sendB = el("button", "primary ch-send", "↑");
  peekB = el("button", "ch-peek");
  cursor: Cursor | null = null;
  reading = false;
  loaded = false;
  busy: boolean | null = null;
  stopped = false;
  peek = false;
  /// The console was opened because the agent waits, not by the user.
  asked = false;
  dialog = false;
  follow = true;
  tools = new Map<string, HTMLElement>();
  /// Messages sent whose line is not in the file yet.
  pending: { text: string; e: HTMLElement }[] = [];

  constructor(public id: string) {
    this.more.hidden = true;
    this.more.onclick = () => this.earlier();
    this.scroll.append(this.more, this.list, this.status);
    this.scroll.onscroll = () => (this.follow = this.scroll.scrollHeight - this.scroll.scrollTop - this.scroll.clientHeight < 40);
    this.input.rows = 1;
    this.input.spellcheck = false;
    this.input.oninput = () => this.grow();
    this.input.onkeydown = (e) => {
      if (e.isComposing) return;
      if (e.key === "Enter" && !e.shiftKey && !e.altKey && !e.metaKey) {
        e.preventDefault();
        this.send();
      } else if (e.key === "Escape" && this.working()) {
        e.preventDefault();
        this.stop();
      }
    };
    this.sendB.onclick = () => (this.working() && !this.input.value.trim() ? this.stop() : this.send());
    this.peekB.title = t("Show the console under the chat", "Mostrar la consola debajo del chat");
    this.peekB.textContent = "›_";
    this.peekB.onclick = () => this.setPeek(!this.peek);
    const box = el("div", "ch-box");
    box.append(this.input, this.peekB, this.sendB);
    const foot = el("div", "ch-foot");
    foot.append(box);
    this.root.append(this.scroll, foot);
    this.draw();
  }

  working() {
    if (this.stopped) return false;
    return this.busy ?? host.state(this.id) === "working";
  }

  grow() {
    this.input.style.height = "auto";
    this.input.style.height = `${Math.min(this.input.scrollHeight, 220)}px`;
    this.draw();
  }

  insert(text: string) {
    this.input.focus();
    this.input.setRangeText(text, this.input.selectionStart, this.input.selectionEnd, "end");
    this.grow();
  }

  /// Everything around the messages: status line, buttons, the console.
  draw() {
    const tm = host.term(this.id);
    const was = this.dialog;
    this.dialog = !!tm && dialogIn(tm.term);
    if (this.dialog !== was) this.setPeek(this.dialog);
    const working = this.working();
    const text = this.dialog
      ? t("The agent is asking something: answer in the console below", "El agente pregunta algo: responde en la consola de abajo")
      : working
        ? t("Working…", "Trabajando…")
        : !this.loaded
          ? t("Loading…", "Cargando…")
          : !this.list.childElementCount
            ? t("Write a message to start.", "Escribe un mensaje para empezar.")
            : "";
    if (this.status.textContent !== text) this.status.textContent = text;
    this.status.className = "ch-status" + (this.dialog ? " ask" : working ? " work" : "");
    const stop = working && !this.input.value.trim();
    this.sendB.textContent = stop ? "■" : "↑";
    this.sendB.title = stop ? t("Stop (⎋)", "Parar (⎋)") : t("Send (⏎)", "Enviar (⏎)");
    (this.sendB as HTMLButtonElement).disabled = this.dialog || (!stop && !this.input.value.trim());
    this.input.placeholder = this.dialog ? t("Answer below first", "Responde abajo primero") : t("Message (⇧⏎ for a new line, / for commands)", "Mensaje (⇧⏎ para otra línea, / para comandos)");
    this.peekB.classList.toggle("on", this.peek);
    this.place();
  }

  /// With the console in view, its last lines go at the bottom.
  place() {
    if (shown !== this) return;
    const tm = host.term(this.id);
    if (!tm) return;
    const row = tm.box.querySelector<HTMLElement>(".xterm-rows > div")?.offsetHeight ?? 0;
    const down = this.peek ? (tm.term.rows - 1 - lastRow(tm.term)) * row : 0;
    tm.box.style.transform = down > 0 ? `translateY(${down}px)` : "";
  }

  setPeek(on: boolean) {
    if (this.peek === on) return;
    this.peek = on;
    if (shown === this) {
      area().classList.toggle("peek", on);
      host.term(this.id)?.toEnd();
      this.focus();
    }
    this.draw();
    this.end();
  }

  focus() {
    if (this.peek) host.term(this.id)?.term.focus();
    else this.input.focus();
  }

  end(force = false) {
    if (force) this.follow = true;
    if (this.follow) this.scroll.scrollTop = this.scroll.scrollHeight;
  }

  async send() {
    const text = this.input.value.trim();
    const tm = host.term(this.id);
    // Enter would answer a dialog: look at the console right now.
    if (!text || !tm) return;
    if (dialogIn(tm.term)) return this.draw();
    this.input.value = "";
    this.grow();
    const command = text.startsWith("/") && !text.includes("\n");
    if (!command) {
      const e = this.message({ k: "user", text, error: false });
      e.classList.add("pending");
      this.list.append(e);
      this.pending.push({ text, e });
    }
    this.end(true);
    try {
      await invoke("chat_send", { id: this.id, text });
      // A command answers in the console, often with a menu.
      if (command) this.setPeek(true);
    } catch (e) {
      this.pending.pop()?.e.remove();
      this.input.value = text;
      this.grow();
      host.toast(e);
    }
  }

  stop() {
    this.stopped = true;
    invoke("input", { id: this.id, data: "\x1b", binary: false }).catch(host.toast);
    this.draw();
  }

  async read() {
    if (this.reading) return;
    this.reading = true;
    try {
      const p = await invoke<Page>("chat_read", { id: this.id, cursor: this.cursor, earlier: false });
      if (p.fresh) {
        this.list.replaceChildren();
        this.tools.clear();
        this.busy = null;
        for (const x of this.pending) this.list.append(x.e);
      }
      this.cursor = p.cursor;
      this.loaded = true;
      if (p.busy != null) {
        this.busy = p.busy;
        if (p.busy) this.stopped = false;
      }
      this.more.hidden = !p.cursor || p.cursor.start === 0;
      if (p.items.length) {
        const first = this.pending[0]?.e ?? null;
        this.list.insertBefore(this.render(p.items, true), first?.isConnected ? first : null);
        if (p.items[p.items.length - 1].k === "note" && !p.fresh) this.stopped = true;
      }
      if (p.items.length || p.fresh) this.end(p.fresh);
    } catch (e) {
      this.loaded = true;
      host.toast(e);
    } finally {
      this.reading = false;
      this.draw();
    }
  }

  async earlier() {
    if (this.reading || !this.cursor) return;
    this.reading = true;
    try {
      const p = await invoke<Page>("chat_read", { id: this.id, cursor: this.cursor, earlier: true });
      if (p.fresh) return void (this.cursor = null); // another conversation: read next
      this.cursor = p.cursor;
      const h = this.scroll.scrollHeight;
      this.list.prepend(this.render(p.items, false));
      this.more.hidden = !p.cursor || p.cursor.start === 0;
      this.scroll.scrollTop += this.scroll.scrollHeight - h;
    } catch (e) {
      host.toast(e);
    } finally {
      this.reading = false;
    }
  }

  render(items: Item[], live: boolean): DocumentFragment {
    const f = document.createDocumentFragment();
    for (const it of items) {
      if (it.k === "result") {
        const tool = this.tools.get(it.id ?? "");
        if (tool) finishTool(tool, it);
        continue;
      }
      if (live && it.k === "user") {
        const same = (a: string) => a.replace(/\s+/g, " ").trim();
        const i = this.pending.findIndex((p) => same(p.text) === same(it.text));
        if (i >= 0) this.pending.splice(i, 1)[0].e.remove();
      }
      const e = this.message(it);
      if (it.k === "tool" && it.id) this.tools.set(it.id, e);
      f.append(e);
    }
    return f;
  }

  message(it: Item): HTMLElement {
    if (it.k === "tool") return toolRow(it);
    if (it.k === "thinking") {
      const d = el("details", "ch-think");
      d.append(el("summary", "", t("Thinking", "Razonamiento")), el("div", "", it.text));
      return d;
    }
    const e = el("div", `ch-${it.k}`);
    if (it.k !== "text") {
      e.textContent = it.text;
      return e;
    }
    const md = markdown(it.text, `${host.dir(this.id)}/_`, host.links);
    // Nothing is fetched from the web just by showing a message.
    for (const img of md.querySelectorAll("img")) {
      const s = img.getAttribute("src") ?? "";
      if (!/^https?:/i.test(s) || /^https?:\/\/asset\.localhost\//i.test(s)) continue;
      const a = el("a", "", img.alt || s);
      a.setAttribute("href", s);
      img.replaceWith(a);
    }
    for (const pre of md.querySelectorAll("pre")) {
      const b = el("button", "ch-copy", t("Copy", "Copiar"));
      b.onclick = () => navigator.clipboard.writeText(pre.querySelector("code")?.textContent ?? "").then(() => {
        b.textContent = "✓";
        setTimeout(() => (b.textContent = t("Copy", "Copiar")), 1200);
      }, host.toast);
      pre.append(b);
    }
    e.append(md);
    return e;
  }
}

// ── tools ───────────────────────────────────────────────────────────────

/// What a tool does, in a line: its command, file, pattern…
function summary(input: Record<string, unknown>): string {
  for (const k of ["command", "cmd", "file_path", "path", "notebook_path", "pattern", "query", "url", "description", "prompt", "skill", "input"]) {
    const v = input[k];
    const s = Array.isArray(v) ? v.join(" ") : typeof v === "string" ? v : "";
    if (s.trim()) return s.trim().split("\n")[0];
  }
  return "";
}

function toolRow(it: Item): HTMLElement {
  const input = it.input ?? {};
  const d = el("details", "ch-tool run");
  const s = el("summary");
  s.append(el("span", "ch-dot"), el("b", "", it.text), el("span", "ch-sum", summary(input)));
  d.append(s);
  // Its contents only when opened: there can be thousands.
  d.addEventListener("toggle", () => {
    if (!(d as HTMLDetailsElement).open || d.querySelector(".ch-in")) return;
    const box = el("div", "ch-in");
    const str = (k: string) => (typeof input[k] === "string" ? (input[k] as string) : null);
    const [a, b] = [str("old_string"), str("new_string")];
    if (a != null && b != null) {
      const pre = el("pre");
      for (const l of a ? a.split("\n") : []) pre.append(el("div", "del", `- ${l}`));
      for (const l of b ? b.split("\n") : []) pre.append(el("div", "add", `+ ${l}`));
      box.append(pre);
    } else {
      const one = Object.keys(input).length === 1 ? Object.values(input)[0] : null;
      const cmd = str("command") ?? str("content") ?? (typeof one === "string" ? one : null);
      box.append(el("pre", "", cmd ?? JSON.stringify(input, null, 2)));
    }
    s.after(box);
  });
  return d;
}

function finishTool(d: HTMLElement, it: Item) {
  d.classList.remove("run");
  d.classList.toggle("bad", it.error);
  d.querySelector(".ch-out")?.remove();
  if (it.text.trim()) d.append(el("pre", "ch-out", it.text));
}

// ── showing it ──────────────────────────────────────────────────────────

export function initChat(h: ChatHost) {
  host = h;
  setInterval(() => {
    if (shown && !document.hidden) shown.read();
  }, 700);
}

/// Show tab `id` as a chat over its console (null: none).
export function showChat(id: string | null) {
  const a = area();
  // Hidden with the focus in it, the console would not take it.
  if (!id && a.contains(document.activeElement)) (document.activeElement as HTMLElement).blur();
  a.style.top = `${document.getElementById("term-host")!.offsetTop}px`;
  a.hidden = !id;
  if (!id) {
    shown = null;
    return;
  }
  let c = chats.get(id);
  if (!c) chats.set(id, (c = new Chat(id)));
  const back = shown !== c;
  shown = c;
  a.classList.toggle("peek", c.peek);
  if (c.root.parentElement !== a) a.replaceChildren(c.root);
  if (back) {
    c.read();
    c.end(true);
  }
  c.draw();
}

export const chatShown = () => shown;

/// The agent's hooks told a new state.
export function chatState(id: string, state: string) {
  const c = chats.get(id);
  if (!c) return;
  if (state === "working") c.stopped = false;
  // Even if its dialog is not one `dialogIn` knows.
  if (state === "waiting" && !c.peek) {
    c.asked = true;
    c.setPeek(true);
  } else if (state !== "waiting" && c.asked) {
    c.asked = false;
    if (!c.dialog) c.setPeek(false);
  }
  if (c === shown) c.read();
}
