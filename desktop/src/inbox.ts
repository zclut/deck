// Every open agent in one page, by group of projects, the ones that need
// the user first. What an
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
  project: string;
  /// The project's colour.
  color?: string | null;
  branch: string;
  /// Its group of projects ("": none).
  group: string;
  kind: string;
  dir: string;
  /// "done": and not seen yet.
  state: InboxState;
}
export interface InboxHost {
  agents(): InboxAgent[];
  /// The groups in order, with the name each one shows.
  groups(): { key: string; name: string }[];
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
let timer = 0;
let page: HTMLElement | null = null;
const cards = new Map<string, Card>();

/// In the order they are listed: what one of them is called, and the filter.
const STATES: [InboxState, string, string][] = [
  ["waiting", t("Needs you", "Te necesita"), t("Need you", "Te necesitan")],
  ["done", t("Finished", "Ha terminado"), t("Finished", "Han terminado")],
  ["working", t("Working", "Trabajando"), t("Working", "Trabajando")],
  ["idle", t("Idle", "Inactivo"), t("Idle", "Inactivos")],
];
let filter: InboxState | "" = "";

class Card {
  root = el("div", "ib-card");
  icon = el("span", "ib-icon");
  title = el("b", "grow");
  place = el("span", "ib-place");
  project = el("span", "ib-project");
  branch = el("span", "ib-branch");
  pill = el("span", "ib-pill");
  seen = el("button", "", t("Seen", "Visto"));
  open = el("button", "ib-open");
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
    this.place.append(this.project, this.branch);
    this.open.innerHTML = `<svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M6 3.5 10.5 8 6 12.5"/></svg>`;
    this.open.title = t("Open", "Abrir");
    this.open.setAttribute("aria-label", this.open.title);
    // The whole line opens it.
    head.onclick = () => host.open(id);
    this.seen.onclick = (e) => {
      e.stopPropagation();
      host.seen([id]);
    };
    head.append(this.icon, name, this.pill, this.seen, this.open);
    this.root.append(head, this.said, this.note, this.answer);
  }

  update(a: InboxAgent) {
    const set = (e: HTMLElement, s: string) => e.textContent !== s && (e.textContent = s);
    set(this.title, a.title);
    set(this.project, a.project);
    this.project.style.color = a.color ?? "";
    set(this.branch, a.branch);
    this.place.title = `${a.project} · ${a.branch}`;
    if (this.icon.dataset.kind !== a.kind) {
      this.icon.dataset.kind = a.kind;
      this.icon.replaceChildren(host.icon(a.kind));
    }
    if (this.state !== a.state) {
      this.state = a.state;
      this.since = Date.now();
      this.asked = false;
      this.root.dataset.state = a.state;
      this.pill.textContent = STATES.find((x) => x[0] === a.state)![1];
      this.seen.hidden = a.state !== "done";
      this.said.hidden = true;
      if (a.state === "done") this.last(a);
    }
    const talk = a.state === "waiting" || a.state === "done";
    this.answer.hidden = !talk;
    this.note.hidden = true;
    if (!talk) return;
    host.attach(this.id);
    this.chat = chatParts(this.id);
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
}

export function renderInbox(into: HTMLElement) {
  page = el("div", "ib-page");
  const head = el("div", "ib-top");
  const all = el("button", "ib-all", t("Mark all as seen", "Marcar todo como visto"));
  all.onclick = () => host.seen(host.agents().filter((a) => a.state === "done").map((a) => a.id));
  head.append(el("h1", "grow", t("Agents", "Agentes")), all);
  const bar = el("div", "ib-filter");
  for (const [state, name] of [["", t("All", "Todos")], ...STATES.map((x) => [x[0], x[2]])] as [InboxState | "", string][]) {
    const b = el("button", "", name);
    b.dataset.filter = state;
    b.append(el("span", "ib-n"));
    b.onclick = () => {
      filter = state;
      drawInbox();
    };
    bar.append(b);
  }
  page.append(head, bar, el("div", "ib-groups"), el("p", "ib-empty muted"));
  into.replaceChildren(page);
  // The consoles change without telling: look while the page is shown.
  clearInterval(timer);
  timer = window.setInterval(() => {
    if (!page?.isConnected) clearInterval(timer);
    else if (!document.hidden) drawInbox();
  }, 500);
  drawInbox();
}

/// Bring the page up to date without touching what did not change: an
/// answer may be half written.
export function drawInbox() {
  // Hidden it stays in the document: it would take from a chat its box.
  if (!page?.isConnected || !page.offsetParent) return;
  const agents = host.agents();
  for (const id of cards.keys()) if (!agents.some((a) => a.id === id)) cards.delete(id);
  const focus = document.activeElement as HTMLElement | null;
  const count = (state: string) => agents.filter((a) => !state || a.state === state).length;
  page.querySelectorAll<HTMLElement>(".ib-filter button").forEach((b) => {
    const state = b.dataset.filter!;
    b.querySelector(".ib-n")!.textContent = String(count(state));
    b.classList.toggle("on", state === filter);
    b.setAttribute("aria-pressed", String(state === filter));
  });
  const root = page.querySelector<HTMLElement>(".ib-groups")!;
  const groups = host.groups().filter((g) => agents.some((a) => a.group === g.key && (!filter || a.state === filter)));
  const rank = (a: InboxAgent) => STATES.findIndex((x) => x[0] === a.state);
  groups.forEach((g, n) => {
    let sec = ([...root.children] as HTMLElement[]).find((e) => e.dataset.group === g.key);
    if (!sec) {
      sec = el("section", "ib-sec");
      sec.dataset.group = g.key;
      const h2 = el("h2");
      h2.append(el("span", "ib-gname"), el("span", "ib-n"));
      sec.append(h2, el("div", "ib-list"));
    }
    if (root.children[n] !== sec) root.insertBefore(sec, root.children[n] ?? null);
    const list = sec.querySelector<HTMLElement>(".ib-list")!;
    const mine = agents.filter((a) => a.group === g.key && (!filter || a.state === filter)).sort((a, b) => rank(a) - rank(b));
    const name = sec.querySelector(".ib-gname")!;
    if (name.textContent !== g.name) name.textContent = g.name;
    sec.querySelector(".ib-n")!.textContent = String(mine.length);
    mine.forEach((a, i) => {
      let c = cards.get(a.id);
      if (!c) cards.set(a.id, (c = new Card(a.id)));
      c.update(a);
      if (list.children[i] !== c.root) list.insertBefore(c.root, list.children[i] ?? null);
    });
    while (list.children.length > mine.length) list.lastElementChild!.remove();
  });
  while (root.children.length > groups.length) root.lastElementChild!.remove();
  if (focus?.isConnected && focus !== document.activeElement && page.contains(focus)) focus.focus();
  const empty = page.querySelector<HTMLElement>(".ib-empty")!;
  empty.hidden = groups.length > 0;
  empty.textContent = agents.length ? t("None right now.", "Ninguno ahora mismo.") : t("No open agents. Open one with the + of a branch.", "No hay agentes abiertos. Abre uno con el + de una rama.");
  page.querySelector<HTMLElement>(".ib-filter")!.hidden = !agents.length;
  page.querySelector<HTMLElement>(".ib-all")!.hidden = agents.filter((a) => a.state === "done").length < 2;
}
