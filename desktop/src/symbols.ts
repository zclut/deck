// The icons of the "Symbols" theme for VS Code, by Miguel Solorio (MIT,
// public/symbols/LICENSE.txt), for files and folders.

import map from "./symbols.json";
import { el } from "./ext";
import { getSetting } from "./settings";

const { ext, name, dir } = map as unknown as Record<"ext" | "name" | "dir", Record<string, string>>;
const has = (o: Record<string, string>, k: string) => (Object.prototype.hasOwnProperty.call(o, k) ? o[k] : undefined);

/// "symbols" unless the user went back to the simple ones.
export const symbolsOn = () => getSetting("fileIcons") !== "simple";

function img(id: string, cls: string): HTMLElement {
  const e = el("span", cls);
  const i = el("img") as HTMLImageElement;
  i.src = `/symbols/${id}.svg`;
  i.alt = "";
  i.draggable = false;
  e.append(i);
  return e;
}

export function symbolOf(file: string): string {
  const low = file.toLowerCase();
  const whole = has(name, low);
  if (whole) return whole;
  // The longest ending first: "test.ts" before "ts".
  for (let i = low.indexOf("."); i >= 0; i = low.indexOf(".", i + 1)) {
    const id = has(ext, low.slice(i + 1));
    if (id) return id;
  }
  return /^(dockerfile|containerfile)/.test(low) ? "docker" : /makefile$/.test(low) ? "gear" : "document";
}
export const fileSymbol = (file: string) => img(symbolOf(file), "fi sym");
export const folderSymbol = (folder: string) => img(has(dir, folder.toLowerCase()) ?? "folder", "fi sym");
