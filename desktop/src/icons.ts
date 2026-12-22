// Small line icons in the style of VS Code's codicons (16×16, stroke).

const P: Record<string, string> = {
  check: '<path d="M3 8.5 6.5 12 13 4.5"/>',
  refresh: '<path d="M13 8a5 5 0 1 1-1.6-3.7"/><path d="M12 1.8v3h-3"/>',
  more: '<circle cx="3.5" cy="8" r=".9" fill="currentColor"/><circle cx="8" cy="8" r=".9" fill="currentColor"/><circle cx="12.5" cy="8" r=".9" fill="currentColor"/>',
  tree: '<path d="M2.5 3.5h5M5 6.5h8.5M5 9.5h8.5M5 12.5h8.5M3.5 3.5v9"/>',
  list: '<path d="M2.5 4h11M2.5 8h11M2.5 12h11"/>',
  discard: '<path d="M4 6.5h6a3 3 0 0 1 0 6H7"/><path d="M6.5 4 4 6.5 6.5 9"/>',
  add: '<path d="M8 3v10M3 8h10"/>',
  remove: '<path d="M3 8h10"/>',
  file: '<path d="M9.5 2H4v12h8V4.5z"/><path d="M9.5 2v2.5H12"/>',
  open: '<path d="M9.5 2H4v12h8V4.5z"/><path d="M9.5 2v2.5H12M6 9.5h4M8.3 7.5l1.9 2-1.9 2"/>',
  down: '<path d="m4 6 4 4 4-4"/>',
  right: '<path d="m6 4 4 4-4 4"/>',
  sparkle: '<path d="M7 2.5 8.2 6 11.5 7.2 8.2 8.4 7 12 5.8 8.4 2.5 7.2 5.8 6z"/><path d="M12 10.5v3M10.5 12h3"/>',
  sync: '<path d="M2.8 7a5.2 5.2 0 0 1 9.4-2.4"/><path d="M12.6 2.2v2.6H10"/><path d="M13.2 9a5.2 5.2 0 0 1-9.4 2.4"/><path d="M3.4 13.8v-2.6H6"/>',
  branch: '<circle cx="5" cy="3.5" r="1.5"/><circle cx="5" cy="12.5" r="1.5"/><circle cx="11" cy="5" r="1.5"/><path d="M5 5v6M11 6.5c0 3-6 2-6 4.5"/>',
  up: '<path d="M8 13V3M4 7l4-4 4 4"/>',
  arrowDown: '<path d="M8 3v10M4 9l4 4 4-4"/>',
  cloud: '<path d="M5 12.5H4a2.5 2.5 0 0 1-.3-5A4 4 0 0 1 11.5 6a3 3 0 0 1 .5 6h-1"/><path d="M8 13.5V8.5M6 10.5l2-2 2 2"/>',
  inline: '<path d="M2.5 3h11v10h-11zM2.5 8h11"/>',
  split: '<path d="M2.5 3h11v10h-11zM8 3v10"/>',
  fold: '<path d="M4 3l4 3 4-3M4 13l4-3 4 3"/>',
  folder: '<path d="M2 4.5h4l1.5 1.5H14v7H2z"/>',
  close: '<path d="m4 4 8 8M12 4l-8 8"/>',
};

export function svg(name: string, cls = ""): string {
  return `<svg class="cdi ${cls}" viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round">${P[name] ?? ""}</svg>`;
}

export function iconBtn(name: string, title: string, onclick: (e: MouseEvent) => void, cls = "scm-ib"): HTMLButtonElement {
  const b = document.createElement("button");
  b.className = cls;
  b.title = title;
  b.innerHTML = svg(name);
  b.onclick = (e) => {
    e.stopPropagation();
    onclick(e);
  };
  return b;
}
