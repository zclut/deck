// The status bar at the bottom, like VS Code's: the active workspace's
// branch and agents on the left, plan usage (Claude, Codex) on the right.

import { invoke } from "@tauri-apps/api/core";
import { t } from "./i18n";

interface Usage { provider: "claude" | "codex"; error: string | null; windows: { label: string; used: number; resetsAt: number | null }[] }

const h = (tag: string, cls = "", text = "") => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
};

export interface StatusInfo {
  project: string | null;
  branch: string | null;
  ahead: number;
  behind: number;
  working: number;
  waiting: number;
}

/// The left side: where the user is. Its project and its branch are buttons.
export function renderStatus(s: StatusInfo, onProject: () => void, onBranch: () => void) {
  const box = document.getElementById("status-left");
  if (!box) return;
  box.replaceChildren();
  if (s.project) {
    const p = h("button", "sb-item");
    p.append(h("span", "proj", s.project));
    p.title = t("Active project (show it in the list)", "Proyecto activo (mostrarlo en la lista)");
    p.onclick = onProject;
    box.append(p);
  }
  if (s.branch) {
    const b = h("button", "sb-item");
    const ab = [s.ahead ? `↑${s.ahead}` : "", s.behind ? `↓${s.behind}` : ""].join(" ").trim();
    b.append(h("span", "br", "⎇"), h("span", "", s.branch), ...(ab ? [h("span", "muted", ab)] : []));
    b.title = t("Active workspace’s branch (source control)", "Rama del workspace activo (control de código fuente)");
    b.onclick = onBranch;
    box.append(b);
  }
  const ag = h("span", "sb-item");
  ag.title = t("Agents working / waiting for a reply", "Agentes trabajando / esperando respuesta");
  ag.append(h("span", "dot working"), h("span", "", String(s.working)), h("span", "dot waiting"), h("span", "", String(s.waiting)));
  box.append(ag);
}

function pct(n: number) {
  return n >= 90 ? "err" : n >= 70 ? "warn" : "ok";
}
function until(at: number | null) {
  if (!at) return "";
  const s = Math.max(0, at - Date.now() / 1000);
  const d = Math.floor(s / 86400), hh = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  return d ? `${d}d${hh}h` : hh ? `${hh}h${String(m).padStart(2, "0")}m` : `${m}m`;
}

/// Plan usage, on the right.
export async function loadUsage() {
  const list = await invoke<Usage[]>("plan_usage").catch(() => [] as Usage[]);
  const box = document.getElementById("usage");
  if (!box) return;
  box.replaceChildren();
  for (const u of list) {
    if (u.error || !u.windows.length) continue;
    const p = h("span", "p");
    p.append(h("span", u.provider, "✻"));
    for (const w of u.windows) {
      const passed = w.resetsAt != null && w.resetsAt * 1000 < Date.now();
      const used = passed ? 0 : Math.round(w.used);
      p.append(h("span", "", w.label), h("span", pct(used), `${used}%`), h("span", "muted", until(w.resetsAt)));
    }
    p.title = u.provider === "claude" ? t("Claude plan usage", "Uso del plan de Claude") : t("Codex plan usage", "Uso del plan de Codex");
    box.append(p);
  }
}
