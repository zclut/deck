// Every open agent in one page, the ones that need the user first. What an
// agent asks is answered here with the same card its chat has, and one that
// finished takes its next message.

import { invoke } from "@tauri-apps/api/core";
import { chatParts, type Chat } from "./chat";
import { el } from "./ext";
import { t } from "./i18n";
import { markdown, type PreviewHost } from "./preview";

export type InboxState = "waiting" | "done" | "working" | "idle";
export interface InboxAgent {
  id: string;
  title: string;
  place: string;
  kind: string;
  dir: string;
  /// "done": and not seen yet.
  state: InboxState;
}
export interface InboxHost {
  agents(): InboxAgent[];
  icon(kind: string): HTMLElement;
  /// Go to its tab.
  open(id: string): void;
  /// Read its console, to know what it asks.
  attach(id: string): void;
  /// Nothing else to do about what it finished.
  seen(ids: string[]): void;
  links: PreviewHost;
}

let host: InboxHost;
let page: HTMLElement | null = null;
const cards = new Map<string, Card>();

const SECTIONS: [InboxState, string][] = [
  ["waiting", t("Need you", "Te necesitan")],
  ["done", t("Finished", "Han terminado")],
  ["working", t("Working", "Trabajando")],
  ["idle", t("Nothing pending", "Sin nada pendiente")],
];

class Card {
  root = el("div", "ib-card");
  icon = el("span", "ib-icon");
  title = el("b", "grow");
  place = el("span", "ib-place");
  seen = el("button", "", t("Seen", "Visto"));
  open = el("button", "", t("Open", "Abrir"));
  said = el("div", "ib-said");
  note = el("div", "ib-note");
  answer = el("div", "ib-answer");
  state: InboxState | null = null;
  since = 0;
  /// It showed what it asks: once gone, it was answered.
  asked = false;
  chat: Chat | null = null;

  constructor(public id: string) {
    const head = el("div", "ib-head");
    const name = el("div", "ib-name");
    name.append(this.title, this.place);
    this.open.onclick = () => host.open(id);
    this.seen.onclick = () => host.seen([id]);
    head.append(this.icon, name, this.seen, this.open);
    this.root.append(head, this.said, this.note, this.answer);
  }

  update(a: InboxAgent) {
    const set = (e: HTMLElement, s: string) => e.textContent !== s && (e.textContent = s);
    set(this.title, a.title);
    set(this.place, a.place);
    if (this.icon.dataset.kind !== a.kind) {
      this.icon.dataset.kind = a.kind;
      this.icon.replaceChildren(host.icon(a.kind));
    }
    if (this.state !== a.state) {
      this.state = a.state;
      this.since = Date.now();
      this.asked = false;
      this.root.dataset.state = a.state;
      this.seen.hidden = a.state !== "done";
      this.said.hidden = true;
      if (a.state === "done") this.last(a);
    }
    const talk = a.state === "waiting" || a.state === "done";
    this.answer.hidden = !talk;
    this.note.hidden = true;
    if (!talk) return;
    host.attach(this.id);
    this.chat ??= chatParts(this.id);
    // Its chat takes them back when it is shown.
    if (this.chat.card.parentElement !== this.answer) this.answer.replaceChildren(this.chat.card, this.chat.box);
    this.chat.draw();
    if (this.chat.menu) this.asked = true;
    if (a.state !== "waiting") return void (this.chat.box.hidden = !!this.chat.menu);
    // Waiting without a list to answer: never a message box, its Enter
    // could answer something not shown.
    if (!this.chat.menu) this.chat.box.hidden = true;
    const late = Date.now() - this.since > 1500;
    set(this.note, this.chat.menu ? "" : this.asked
      ? t("Answered.", "Respondido.")
      : late ? t("What it asks can't be shown here: open it to answer.", "Lo que pregunta no se puede mostrar aquí: ábrelo para responder.") : t("Reading what it asks…", "Leyendo lo que pregunta…"));
    this.note.hidden = !this.note.textContent;
  }

  /// The last thing it said.
  async last(a: InboxAgent) {
    const p = await invoke<{ items: { k: string; text: string }[] } | null>("chat_read", { id: a.id, cursor: null, earlier: false }).catch(() => null);
    const texts = p?.items.filter((x) => x.k === "text" && x.text.trim()) ?? [];
    if (!texts.length || this.state !== "done") return;
    this.said.replaceChildren(markdown(texts[texts.length - 1].text, `${a.dir}/.`, host.links));
    this.said.hidden = false;
  }
}

export function initInbox(h: InboxHost) {
  host = h;
  // The consoles change without telling.
  setInterval(() => !document.hidden && drawInbox(), 500);
}

export function renderInbox(into: HTMLElement) {
  page = el("div", "ib-page");
  const head = el("div", "ib-top");
  const all = el("button", "ib-all", t("Mark all as seen", "Marcar todo como visto"));
  all.onclick = () => host.seen(host.agents().filter((a) => a.state === "done").map((a) => a.id));
  head.append(el("h1", "grow", t("Agents", "Agentes")), all);
  page.append(head);
  for (const [state, name] of SECTIONS) {
    const s = el("section", "ib-sec");
    s.dataset.state = state;
    const h2 = el("h2", "", name);
    h2.append(el("span", "ib-n"));
    s.append(h2, el("div", "ib-list"));
    page.append(s);
  }
  page.append(el("p", "ib-empty muted", t("No open agents. Open one with the + of a branch.", "No hay agentes abiertos. Abre uno con el + de una rama.")));
  into.replaceChildren(page);
  drawInbox();
}

/// Bring the page up to date without touching what did not change: an
/// answer may be half written.
export function drawInbox() {
  if (!page?.isConnected) return;
  const agents = host.agents();
  for (const id of cards.keys()) if (!agents.some((a) => a.id === id)) cards.delete(id);
  const focus = document.activeElement as HTMLElement | null;
  for (const [state] of SECTIONS) {
    const sec = page.querySelector<HTMLElement>(`.ib-sec[data-state="${state}"]`)!;
    const list = sec.querySelector<HTMLElement>(".ib-list")!;
    const mine = agents.filter((a) => a.state === state);
    sec.hidden = !mine.length;
    sec.querySelector(".ib-n")!.textContent = String(mine.length);
    mine.forEach((a, i) => {
      let c = cards.get(a.id);
      if (!c) cards.set(a.id, (c = new Card(a.id)));
      c.update(a);
      if (list.children[i] !== c.root) list.insertBefore(c.root, list.children[i] ?? null);
    });
    while (list.children.length > mine.length) list.lastElementChild!.remove();
  }
  if (focus?.isConnected && focus !== document.activeElement && page.contains(focus)) focus.focus();
  page.querySelector<HTMLElement>(".ib-empty")!.hidden = agents.length > 0;
  page.querySelector<HTMLElement>(".ib-all")!.hidden = agents.filter((a) => a.state === "done").length < 2;
}
