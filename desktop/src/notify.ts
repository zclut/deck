// Notifications of what the agents do while nobody looks (Settings →
// Notifications).

import { invoke } from "@tauri-apps/api/core";
import { el } from "./ext";
import { t } from "./i18n";
import { getSetting, registerSettingsSection, setSetting } from "./settings";

export interface NotifyPrefs {
  done: boolean;
  waiting: boolean;
  sound: boolean;
}

const prefs = (): NotifyPrefs => ({ done: true, waiting: true, sound: true, ...getSetting<Partial<NotifyPrefs>>("notifications") });

/// An agent changed its state. `looking`: its tab is on screen and in use.
export function agentNews(id: string, before: string | null, now: string, looking: boolean, about: { title: string; place: string; agent: string }) {
  if (looking || before === now) return;
  const p = prefs();
  const what =
    now === "done" && p.done
      ? t(`${about.agent} has finished`, `${about.agent} ha terminado`)
      : now === "waiting" && p.waiting
        ? t(`${about.agent} needs you`, `${about.agent} te necesita`)
        : null;
  if (what) invoke("notify_show", { id, title: what, body: [about.title, about.place].filter(Boolean).join("\n"), sound: p.sound }).catch(() => {});
}

export function initNotify(toast: (e: unknown) => void) {
  registerSettingsSection({
    id: "notifications",
    title: t("Notifications", "Notificaciones"),
    render: (host) => {
      host.replaceChildren(el("p", "muted", t(
        "They only show when you aren't looking at that agent's tab. Click one to open it.",
        "Solo salen cuando no estás mirando la tab de ese agente. Pulsa una para abrirla.",
      )));
      const list = el("div", "sw-list");
      const rows: [keyof NotifyPrefs, string, string][] = [
        ["done", t("When an agent finishes", "Cuando termina un agente"), t("Claude and Codex", "Claude y Codex")],
        ["waiting", t("When it needs you", "Cuando te necesita"), t("A permission or a question. Only Claude tells it", "Un permiso o una pregunta. Solo lo avisa Claude")],
        ["sound", t("With sound", "Con sonido"), ""],
      ];
      for (const [key, name, hint] of rows) {
        const b = el("button", "sw-row");
        b.setAttribute("role", "switch");
        const txt = el("span", "grow");
        txt.append(el("span", "", name));
        if (hint) txt.append(el("small", "", hint));
        b.append(txt, el("i", "sw"));
        const draw = () => b.setAttribute("aria-checked", String(prefs()[key]));
        b.onclick = () => {
          setSetting("notifications", { ...prefs(), [key]: !prefs()[key] }).catch(toast);
          draw();
        };
        draw();
        list.append(b);
      }
      const foot = el("div", "sw-foot");
      const state = el("span", "muted grow");
      const open = el("button", "", t("Open macOS settings", "Abrir ajustes de macOS"));
      open.hidden = true;
      open.onclick = () => invoke("notify_settings").catch(toast);
      const test = el("button", "primary", t("Try it", "Probar"));
      const check = () => invoke<string>("notify_status").then((s) => {
        open.hidden = s !== "denied" && s !== "mirrored";
        state.textContent = {
          allowed: t("Allowed in macOS.", "Permitidas en macOS."),
          mirrored: t(
            "Your screen is mirrored or shared, and macOS shows no banners meanwhile. Turn on “Allow notifications when mirroring or sharing the display”. Until then, Deck plays the sound itself.",
            "Tienes la pantalla duplicada o compartida, y macOS no muestra avisos mientras tanto. Activa «Permitir notificaciones al duplicar o compartir la pantalla». Hasta entonces, el sonido lo pone Deck.",
          ),
          denied: t("macOS has them blocked for Deck.", "macOS las tiene bloqueadas para Deck."),
          unknown: t("macOS will ask for permission the first time.", "macOS pedirá permiso la primera vez."),
        }[s] ?? t("Not available in this copy of Deck.", "No disponibles en esta copia de Deck.");
      }, () => {});
      test.onclick = async () => {
        await invoke("notify_show", { id: "test", title: "Deck", body: t("This is how they look.", "Así se ven."), sound: prefs().sound }).catch(toast);
        // The permission prompt may be on screen for a while.
        for (const ms of [1500, 4000, 10000]) setTimeout(() => host.isConnected && check(), ms);
      };
      check();
      foot.append(state, open, test);
      host.append(list, foot);
    },
  });
}
