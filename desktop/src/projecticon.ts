// A project's icon in the sidebar: one of these drawings or any emoji, in
// the project's color. Saved in state.toml by name (or the emoji itself).

const P: Record<string, string> = {
  folder: '<path d="M3 6.5h6l2 2.5h10v10H3z"/>',
  code: '<path d="m8 7-5 5 5 5M16 7l5 5-5 5"/>',
  terminal: '<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="m7 9.5 3 2.5-3 2.5M12.5 15H17"/>',
  globe: '<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c5 5 5 12 0 17M12 3.5c-5 5-5 12 0 17"/>',
  server: '<rect x="3.5" y="4" width="17" height="7" rx="1.8"/><rect x="3.5" y="13" width="17" height="7" rx="1.8"/><path d="M7 7.5h.01M7 16.5h.01"/>',
  database: '<ellipse cx="12" cy="6" rx="7.5" ry="2.8"/><path d="M4.5 6v12c0 1.6 3.4 2.8 7.5 2.8s7.5-1.2 7.5-2.8V6M4.5 12c0 1.6 3.4 2.8 7.5 2.8s7.5-1.2 7.5-2.8"/>',
  phone: '<rect x="7" y="2.8" width="10" height="18.4" rx="2.2"/><path d="M11 18h2"/>',
  box: '<path d="m12 3 8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9"/>',
  layers: '<path d="m12 3.5 9 4.7-9 4.7-9-4.7zM3 12.5l9 4.7 9-4.7M3 16.5l9 4.7 9-4.7"/>',
  rocket: '<path d="M9 15 6.5 12.500C8 7 12 3.500 20 4c.5 8-3 12-8.500 13.500zM9 15l2.500 2.500M6.500 12.500H3.500L6 9h2.500M11.500 17.500v3L15 18v-2.500"/><circle cx="14.500" cy="9.500" r="1.500"/>',
  bolt: '<path d="M13 3 5 13.500h6L10.500 21 19 10.500h-6z"/>',
  star: '<path d="m12 3.500 2.600 5.500 6 .8-4.400 4.200 1.100 6-5.300-2.900L6.700 20l1.100-6L3.400 9.800l6-.8z"/>',
  heart: '<path d="M12 20S3.500 15 3.500 9A4.500 4.500 0 0 1 12 7a4.500 4.500 0 0 1 8.500 2c0 6-8.500 11-8.500 11z"/>',
  flask: '<path d="M9 3.500h6M10 3.500v6L4.500 19a1.500 1.500 0 0 0 1.300 2h12.400a1.500 1.500 0 0 0 1.300-2L14 9.500v-6M7.500 15h9"/>',
  book: '<path d="M5 4.500h11a3 3 0 0 1 3 3v13H8a3 3 0 0 1-3-3zM5 17.500a3 3 0 0 1 3-3h11"/>',
  cart: '<path d="M3 4.500h2.500L8 15.500h10l2.500-8H6.300"/><circle cx="9.500" cy="19.500" r="1.300"/><circle cx="16.500" cy="19.500" r="1.300"/>',
  chart: '<path d="M4 4v16h16M8.500 16v-4M13 16V8M17.500 16v-6"/>',
  chat: '<path d="M4 5h16v11.500h-8.500L7 20.500v-4H4z"/>',
  lock: '<rect x="5" y="10.500" width="14" height="10" rx="2"/><path d="M8 10.500V8a4 4 0 0 1 8 0v2.500"/>',
  gear: '<circle cx="12" cy="12" r="3.200"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.600 5.600l2.200 2.200M16.200 16.200l2.200 2.200M5.600 18.400l2.200-2.200M16.200 7.800l2.200-2.200"/>',
  bot: '<rect x="4" y="8" width="16" height="11.500" rx="3"/><path d="M12 8V4.500M9 13.500h.01M15 13.500h.01"/>',
  game: '<rect x="2.500" y="7" width="19" height="11" rx="5.500"/><path d="M8 10.500v4M6 12.500h4M15.500 11.500h.01M17.500 13.500h.01"/>',
  music: '<circle cx="7.500" cy="17.500" r="2.500"/><circle cx="17" cy="15.500" r="2.500"/><path d="M10 17.500V6l9.500-2v11.500"/>',
  leaf: '<path d="M5 19C4 10 9 4.500 20 4.500 20 15 14.500 20 7 17.500M5 20.500c1.500-5 4.500-8 9-10"/>',
};

export const ICON_NAMES = Object.keys(P);

/// [color, English, Spanish]: readable on the sidebar's dark background.
export const PROJECT_COLORS: [string, string, string][] = [
  ["#f0716a", "Red", "Rojo"],
  ["#ec9070", "Orange", "Naranja"],
  ["#e8b84a", "Yellow", "Amarillo"],
  ["#4fc38a", "Green", "Verde"],
  ["#4fc1d6", "Cyan", "Cian"],
  ["#5b9bff", "Blue", "Azul"],
  ["#b48cff", "Purple", "Morado"],
  ["#f08bc0", "Pink", "Rosa"],
];

/// The icon to draw; with only a color, a dot.
export function projectIcon(icon: string | null | undefined, color: string | null | undefined): HTMLElement {
  const e = document.createElement("span");
  e.className = "pj-ico";
  if (color) e.style.color = color;
  if (icon && ICON_NAMES.includes(icon))
    e.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[icon]}</svg>`;
  else if (icon) e.textContent = icon;
  else e.append(Object.assign(document.createElement("span"), { className: "pj-dot" }));
  return e;
}
