// The right panel's activity bar: one icon per view, like VS Code's. A view
// is a pane (an element in index.html, or one made by its module) plus an
// icon; `registerSideView` adds one (e.g. Bots, Tareas).

import { formatCombo, keysFor } from "./keymap";

export interface SideViewDef {
  id: string;
  title: string;
  /// Inline SVG (24×24 viewBox, stroke="currentColor").
  icon: string;
  /// Id of the pane element shown for this view.
  pane: string;
  /// Keymap action that opens it (for the tooltip).
  action?: string;
  /// Id to give the count badge (its text is set by whoever owns the view).
  badge?: string;
  /// Called when the view is shown.
  onShow?: () => void;
}

const svg = (body: string) =>
  `<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;

export const ICON = {
  files: svg('<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/><path d="M9 13h6M9 17h4"/>'),
  image: svg('<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><circle cx="9" cy="10" r="1.6"/><path d="m4 18 5.5-5 4 3.5 2.5-2 4.5 4"/>'),
  search: svg('<circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5.5 5.5"/>'),
  git: svg('<circle cx="6" cy="5" r="2.2"/><circle cx="6" cy="19" r="2.2"/><circle cx="18" cy="8" r="2.2"/><path d="M6 7.2v9.6"/><path d="M18 10.2c0 4-4.5 4-9.8 6.6"/>'),
  bot: svg('<rect x="4" y="8" width="16" height="11" rx="3"/><path d="M12 8V4.5"/><circle cx="12" cy="3.5" r="1"/><circle cx="9" cy="13.5" r="1.1"/><circle cx="15" cy="13.5" r="1.1"/><path d="M2 12.5v3M22 12.5v3"/>'),
  clock: svg('<circle cx="12" cy="12" r="8.5"/><path d="M12 7v5l3.5 2"/>'),
  gear: svg('<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>'),
};

const views: SideViewDef[] = [];

export function registerSideView(v: SideViewDef) {
  const i = views.findIndex((x) => x.id === v.id);
  if (i >= 0) views[i] = v;
  else views.push(v);
}

export function sideViews(): SideViewDef[] {
  return views;
}

/// Draw the bar's buttons into `bar`. `pick` runs on click; `active` is lit
/// (none when the panel is hidden).
export function renderActivityBar(bar: HTMLElement, active: string | null, pick: (id: string) => void) {
  // Keep badge elements (their owners hold their text) across redraws.
  const badges = new Map<string, Element>();
  bar.querySelectorAll(".act-badge[id]").forEach((b) => badges.set(b.id, b));
  bar.replaceChildren();
  for (const v of views) {
    const b = document.createElement("button");
    b.className = "act" + (v.id === active ? " on" : "");
    b.dataset.view = v.id;
    const keys = v.action ? keysFor(v.action) : [];
    b.title = keys.length ? `${v.title} (${formatCombo(keys[0])})` : v.title;
    b.setAttribute("aria-label", v.title);
    b.innerHTML = v.icon;
    if (v.badge) {
      const badge = badges.get(v.badge) ?? Object.assign(document.createElement("span"), { id: v.badge });
      badge.className = "act-badge";
      b.append(badge);
    }
    b.onclick = () => pick(v.id);
    bar.append(b);
  }
}
