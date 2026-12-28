// The chat view of an agent's tab: the same session as its console, shown
// as messages. The backend reads them from the agent's own files; what is
// written here is typed in the console. When the agent opens a dialog there
// (a permission, a question, a menu), its options show as buttons that press
// the same keys; what can't be read as a list is answered in the console
// itself, whose end shows under the chat.

import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import { menuIn, type Menu, type Option } from "./agentmenu";
import { cachedModels, main as mainModels } from "./agentopts";
import { closeOptions, drawOptions, type Context } from "./chatopts";
import { el } from "./ext";
import { keepImage, pastedImages } from "./images";
import { t } from "./i18n";
import { markdown, type PreviewHost } from "./preview";
import { getSetting } from "./settings";

export type AgentView = "chat" | "terminal";

interface Item { k: "user" | "text" | "thinking" | "tool" | "result" | "note"; id?: string; text: string; input?: Record<string, unknown>; error: boolean }
interface Cursor { file: string; start: number; end: number }
interface Page { cursor: Cursor | null; items: Item[]; fresh: boolean; busy: boolean | null; model?: string | null; effort?: string | null; context?: Context | null }

export interface ChatHost {
  term(id: string): { term: Terminal; box: HTMLElement; toEnd(): void } | undefined;
  /// "working", "waiting", "done", "idle" or null.
  state(id: string): string | null;
  /// "claude" or "codex".
  agent(id: string): string | null;
  /// The workspace's folder, for the files a message links to.
  dir(id: string): string;
  links: PreviewHost;
  toast(e: unknown): void;
  /// Go to its tab.
  open(id: string): void;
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

/// The last row with something on it, to bring it to the bottom.
function lastRow(term: Terminal): number {
  const b = term.buffer.active;
  for (let y = term.rows - 1; y > 0; y--) if (b.getLine(b.viewportY + y)?.translateToString(true).trim()) return y;
  return 0;
}

const pause = (ms: number) => new Promise((ok) => setTimeout(ok, ms));

/// Each model's window, as the agent told it once.
const sizes: Record<string, number> = JSON.parse(localStorage.getItem("ctxSizes") || "{}");

// ── a conversation ──────────────────────────────────────────────────────

const chats = new Map<string, Chat>();
let shown: Chat | null = null;

export class Chat {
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
  /// What the console asks, when it can be shown as buttons.
  menu: Menu | null = null;
  card = el("div", "ch-ask");
  box = el("div", "ch-box");
  opts = el("div", "ch-opts");
  foot = el("div", "ch-foot");
  model: string | null = null;
  effort: string | null = null;
  context: Context | null = null;
  names: [string, string][] = [];
  standard: string | null = null;
  listed = false;
  optsKey = "";
  /// Chosen here and not used by the agent in a message yet.
  chosen: { model?: string; effort?: string } = {};
  /// A key was sent for this menu: wait until it changes.
  sent = "";
  shownAt = 0;
  /// The console is open because of a dialog, or of a command.
  forced = false;
  command = false;
  follow = true;
  tools = new Map<string, HTMLElement>();
  /// Messages sent whose line is not in the file yet.
  pending: { text: string; e: HTMLElement }[] = [];

  /// Images to send with the message.
  pics: { path: string; url: string }[] = [];
  picsRow = el("div", "ch-pics");

  constructor(public id: string) {
    this.input.onpaste = (e) => {
      const files = pastedImages(e);
      if (files.length) this.attach(files);
    };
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
    this.sendB.onclick = () => (this.working() && this.empty() ? this.stop() : this.send());
    this.peekB.title = t("Show the console under the chat", "Mostrar la consola debajo del chat");
    this.peekB.textContent = "›_";
    this.peekB.onclick = () => this.console_();
    this.picsRow.hidden = true;
    this.box.append(this.picsRow, this.input, this.peekB, this.sendB);
    this.card.hidden = true;
    this.card.tabIndex = -1;
    this.card.onkeydown = (e) => this.key(e);
    this.foot.append(this.card, this.box, this.opts);
    this.drawOpts();
    this.root.append(this.scroll, this.foot);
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

  empty() {
    return !this.input.value.trim() && !this.pics.length;
  }

  async attach(files: File[]) {
    try {
      for (const f of files) this.pics.push(await keepImage(f));
    } catch (e) {
      host.toast(e);
    }
    this.drawPics();
  }

  drawPics() {
    this.picsRow.hidden = !this.pics.length;
    this.picsRow.replaceChildren(...this.pics.map((p) => {
      const b = el("button", "ch-pic");
      const img = el("img") as HTMLImageElement;
      img.src = p.url;
      img.alt = "";
      b.append(img, el("span", "", "×"));
      b.title = t("Remove image", "Quitar imagen");
      b.setAttribute("aria-label", b.title);
      b.onclick = () => {
        this.pics = this.pics.filter((x) => x !== p);
        this.drawPics();
        this.input.focus();
      };
      return b;
    }));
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
    const found = tm ? menuIn(tm.term) : null;
    this.dialog = !!found;
    this.drawMenu(found === "other" ? null : found);
    // What can't be shown here is answered in the console.
    const console_ = found === "other";
    if (console_ !== this.forced) {
      this.forced = console_;
      this.setPeek(console_);
    } else if (was && !this.dialog && this.command) this.setPeek(false);
    if (was && !this.dialog) this.command = false;
    const working = this.working();
    const text = this.menu
      ? t("The agent is asking:", "El agente pregunta:")
      : this.dialog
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
    const stop = working && this.empty();
    this.sendB.textContent = stop ? "■" : "↑";
    this.sendB.title = stop ? t("Stop (⎋)", "Parar (⎋)") : t("Send (⏎)", "Enviar (⏎)");
    (this.sendB as HTMLButtonElement).disabled = this.dialog || (!stop && this.empty());
    this.input.placeholder = this.dialog ? t("Answer below first", "Responde abajo primero") : t("Message (⇧⏎ for a new line, / for commands)", "Mensaje (⇧⏎ para otra línea, / para comandos)");
    this.peekB.classList.toggle("on", this.peek);
    const off = String(working || this.dialog);
    if (off !== this.optsKey && !this.opts.querySelector(".on")) {
      this.optsKey = off;
      this.drawOpts();
    }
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

  /// The button for the console: from another page, its tab.
  console_() {
    shown === this ? this.setPeek(!this.peek) : host.open(this.id);
  }

  setPeek(on: boolean) {
    if (this.peek === on) return;
    this.peek = on;
    if (shown === this) {
      area().classList.toggle("peek", on);
      host.term(this.id)?.toEnd();
      // Never in the middle of a message: its Enter would answer the dialog.
      if (!on || !this.input.value) this.focus();
    }
    this.draw();
    this.end();
  }

  focus() {
    if (this.peek) host.term(this.id)?.term.focus();
    else if (this.menu) this.card.focus();
    else this.input.focus();
  }

  // ── what the agent asks ──

  drawMenu(m: Menu | null) {
    const before = this.menu;
    this.menu = m;
    if (this.sent && m?.key !== this.sent) this.sent = "";
    this.card.classList.toggle("sent", !!this.sent);
    if (before?.key === m?.key) return;
    const inside = this.root.contains(document.activeElement) || document.activeElement === document.body;
    this.box.hidden = this.opts.hidden = this.card.hidden = false;
    if (m) this.box.hidden = this.opts.hidden = true;
    else this.card.hidden = true;
    this.card.replaceChildren();
    if (m) {
      if (before?.title !== m.title) this.shownAt = Date.now();
      this.card.append(el("div", "ch-q", m.title));
      const list = el("div", "ch-choices");
      for (const o of m.options) {
        const b = el("button", "ch-choice" + (o.checked ? " on" : ""));
        const what = el("span", "ch-what");
        what.append(el("span", "", o.label));
        if (o.desc) what.append(el("small", "", o.desc));
        b.append(el("kbd", "", o.checked === null ? String(o.n) : o.checked ? "✓" : ""), what);
        b.onclick = () => (o.free ? this.write(o, b) : this.choose(o));
        list.append(b);
      }
      const row = el("div", "ch-row");
      if (m.next) {
        const n = el("button", "primary", m.next === "Submit" ? t("Submit", "Enviar") : t("Next", "Siguiente"));
        n.onclick = () => this.next();
        row.append(n);
      }
      const esc = el("button", "", t("Cancel", "Cancelar"));
      esc.title = "⎋";
      esc.onclick = () => this.press("\x1b");
      const term = el("button", "", t("Answer in the console", "Responder en la consola"));
      term.onclick = () => this.console_();
      row.append(esc, term);
      this.card.append(list, row);
    }
    // With a message half written, its next letters must not answer.
    if (shown === this && inside && !this.peek && (!m || !this.input.value)) this.focus();
    this.end();
  }

  key(e: KeyboardEvent) {
    if (e.target !== this.card || e.metaKey || e.ctrlKey || e.altKey || !this.menu) return;
    const o = this.menu.options.find((x) => String(x.n) === e.key);
    if (!o && e.key !== "Escape") return;
    e.preventDefault();
    // It has just appeared: that key was meant for something else.
    if (Date.now() - this.shownAt < 600) return;
    if (!o) this.press("\x1b");
    else (this.card.querySelectorAll(".ch-choice")[this.menu.options.indexOf(o)] as HTMLElement).click();
  }

  /// The menu on the console right now, if it is still the one shown.
  same(): Menu | null {
    const tm = host.term(this.id);
    const m = tm ? menuIn(tm.term) : null;
    if (m && m !== "other" && m.key === this.menu?.key && !this.sent) return m;
    this.draw();
    return null;
  }

  /// Press a key in the console, for the menu that is shown.
  async press(data: string) {
    const m = this.same();
    if (!m) return;
    this.sent = m.key;
    this.card.classList.add("sent");
    try {
      await invoke("input", { id: this.id, data, binary: false });
    } catch (e) {
      host.toast(e);
    }
    for (let i = 0; i < 12 && this.sent === m.key; i++) {
      await pause(100);
      this.draw();
    }
    // It didn't take it: let it be tried again.
    this.sent = "";
    this.draw();
  }

  choose(o: Option) {
    return this.press(String(o.n));
  }

  async next() {
    // From a field the arrows don't leave: Enter goes to "Next" first.
    for (let i = 0; i < 2; i++) {
      const m = this.same();
      if (!m) return;
      const enter = m.at === "next" || m.writing;
      await this.press(enter ? "\r" : "\x1b[C");
      if (m.at === "next" || !enter) return;
    }
  }

  /// "Type something else": the answer is written here.
  write(o: Option, b: HTMLElement) {
    if (o.checked) return this.choose(o);
    const i = el("input", "ch-free") as HTMLInputElement;
    i.placeholder = t("Your answer, then ⏎", "Tu respuesta y ⏎");
    i.onkeydown = async (e) => {
      if (e.isComposing) return;
      if (e.key === "Escape") {
        e.stopPropagation();
        i.replaceWith(b);
        this.card.focus();
      }
      const text = i.value.replace(/\p{Cc}/gu, " ").trim();
      if (e.key !== "Enter" || !text) return;
      e.preventDefault();
      const m = this.same();
      if (!m) return;
      i.disabled = true;
      const put = (data: string) => invoke("input", { id: this.id, data, binary: false });
      const here = () => {
        const tm = host.term(this.id);
        const now = tm ? menuIn(tm.term) : null;
        // With boxes it is ticked, and the cursor goes there when written.
        return now && now !== "other" && now.title === m.title && (now.at === o.n || !!now.options[o.n - 1]?.checked);
      };
      this.sent = m.key;
      try {
        await put(String(o.n));
        for (let k = 0; k < 15 && !here(); k++) await pause(80);
        if (!here()) throw t("The console didn't open the field: answer there", "La consola no abrió el campo: responde allí");
        await put(`\x1b[200~${text}\x1b[201~`);
        await pause(300);
        await put("\r");
        await pause(300);
      } catch (err) {
        host.toast(err);
      }
      this.sent = "";
      this.menu = null; // draw it as it is now
      this.draw();
      if (this.menu) this.focus();
    };
    b.replaceWith(i);
    i.focus();
  }

  // ── model and effort ──

  drawOpts() {
    const agent = host.agent(this.id);
    // An open menu is not redrawn under the pointer.
    if (this.opts.querySelector(".on")) return void (this.optsKey = "");
    const show = (list: [string, string][], standard: string | null) => {
      const named = list.map(([id, n]): [string, string] => [id, n.replace(/^Claude /, "")]);
      const first = mainModels("claude", named);
      const order = ["opus", "sonnet", "fable", "haiku"];
      const rank = (id: string) => (order.findIndex((f) => id.includes(f)) + 9) % 9;
      const models = named.filter(([id]) => first.includes(id)).sort((x, y) => rank(x[0]) - rank(y[0]));
      const c = this.context;
      const model = this.chosen.model ?? this.model;
      drawOptions(this.opts, {
        agent,
        model,
        effort: this.chosen.effort ?? this.effort,
        models: agent === "codex" ? [] : models.length ? models : [["opus", "Opus"], ["sonnet", "Sonnet"], ["fable", "Fable"], ["haiku", "Haiku"]],
        more: agent === "codex" ? named : named.filter(([id]) => !first.includes(id)),
        // "opus" in the settings is the newest one.
        standard: standard && (first.find((id) => id.includes(`-${standard}-`)) ?? standard),
        context: c && { ...c, size: c.size ?? (model ? sizes[model] : null) ?? null },
        disabled: this.working() || this.dialog,
        setModel: (v) => {
          this.chosen.model = v;
          this.run(`/model ${v}`);
        },
        setEffort: (v) => {
          this.chosen.effort = v;
          this.run(`/effort ${v}`);
        },
        run: (cmd) => this.run(cmd),
      });
    };
    show(this.names, this.standard);
    if (this.listed) return;
    this.listed = true;
    cachedModels(agent ?? "claude").then((l) => {
      this.names = l;
      this.drawOpts();
    });
    invoke<string | null>("chat_default_model", { agent }).then((m) => {
      this.standard = m;
      this.drawOpts();
    }, () => {});
  }

  /// A command of the menus: what it asks shows here.
  async run(command: string) {
    const tm = host.term(this.id);
    if (!tm || menuIn(tm.term) || this.working()) {
      this.chosen = {};
      return this.drawOpts();
    }
    this.drawOpts();
    try {
      await invoke("chat_send", { id: this.id, text: command });
    } catch (e) {
      this.chosen = {};
      this.drawOpts();
      host.toast(e);
    }
    for (let i = 0; i < 6 && !this.dialog; i++) {
      await pause(200);
      this.draw();
    }
    if (!this.menu) this.input.focus();
  }

  end(force = false) {
    if (force) this.follow = true;
    if (this.follow) this.scroll.scrollTop = this.scroll.scrollHeight;
  }

  async send() {
    const text = this.input.value.trim();
    const tm = host.term(this.id);
    // Enter would answer a dialog: look at the console right now.
    if (this.empty() || !tm) return;
    if (menuIn(tm.term)) return this.draw();
    const pics = this.pics;
    this.pics = [];
    this.input.value = "";
    this.drawPics();
    this.grow();
    const command = !pics.length && text.startsWith("/") && !text.includes("\n");
    if (!command) {
      const e = this.message({ k: "user", text: [text, ...pics.map(() => t("[image]", "[imagen]"))].filter(Boolean).join("\n"), error: false });
      e.classList.add("pending");
      this.list.append(e);
      this.pending.push({ text, e });
    }
    this.end(true);
    try {
      await invoke("chat_send", { id: this.id, text, images: pics.map((p) => p.path) });
      // A command answers in the console, often with a menu.
      if (command) {
        for (let i = 0; i < 4 && !this.dialog; i++) {
          await pause(150);
          this.draw();
        }
        this.command = !this.dialog;
        if (this.command) this.setPeek(true);
      }
    } catch (e) {
      this.pending.pop()?.e.remove();
      this.input.value = text;
      this.pics = pics;
      this.drawPics();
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
      if (p.fresh) {
        this.context = null;
        this.drawOpts();
      }
      if (p.model && (p.model !== this.model || (p.effort ?? null) !== this.effort)) {
        this.model = p.model;
        this.effort = p.effort ?? null;
        this.chosen = {};
        this.drawOpts();
      }
      if (p.context) {
        const c = p.context;
        // What each part takes is only known when asked.
        this.context = { used: c.used, size: c.size ?? null, parts: c.parts?.length ? c.parts : undefined };
        const m = this.chosen.model ?? this.model;
        if (c.size && m) {
          sizes[m] = c.size;
          localStorage.setItem("ctxSizes", JSON.stringify(sizes));
        }
        this.drawOpts();
      }
      // It answered something else than "Set model to…": it was not changed.
      if ((this.chosen.model || this.chosen.effort) && p.items.some((i) => i.k === "note" && !/^Set /.test(i.text))) {
        this.chosen = {};
        this.drawOpts();
      }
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

  /// Something of it is coming or being asked.
  active() {
    return !this.loaded || !!this.busy || !!this.menu || this.pending.length > 0;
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
  let n = 0;
  setInterval(() => {
    if (!shown || document.hidden) return;
    // At rest, little can be new.
    if (shown.active() || ++n % 3 === 0) shown.read();
  }, 700);
}

/// A conversation whose question card and message box are used in another
/// page, while its chat is not shown.
export function chatParts(id: string): Chat {
  let c = chats.get(id);
  if (!c) chats.set(id, (c = new Chat(id)));
  return c;
}

/// Show tab `id` as a chat over its console (null: none).
export function showChat(id: string | null) {
  const a = area();
  // Hidden with the focus in it, the console would not take it.
  if (!id && a.contains(document.activeElement)) (document.activeElement as HTMLElement).blur();
  a.style.top = `${document.getElementById("term-host")!.offsetTop}px`;
  a.hidden = !id;
  if (!id || shown?.id !== id) closeOptions();
  if (!id) {
    shown = null;
    return;
  }
  const c = chatParts(id);
  if (c.card.parentElement !== c.foot) {
    c.foot.prepend(c.card, c.box);
    c.box.hidden = !!c.menu;
  }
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
  if (state === "waiting") {
    setTimeout(() => {
      c.draw();
      if (c.dialog || c.peek || host.state(id) !== "waiting") return;
      c.asked = true;
      c.setPeek(true);
    }, 500);
  } else if (state !== "waiting" && c.asked) {
    c.asked = false;
    if (!c.dialog) c.setPeek(false);
  }
  if (c === shown) c.read();
}
