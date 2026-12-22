// Interface language, like the TUI's: every text is written twice, English
// and Spanish, where it is used: `t("Cancel", "Cancelar")`. The choice is
// `language` in deck's config.toml ("auto", "en", "es"), shared with the
// TUI; a copy in localStorage lets the first paint use it.

import { invoke } from "@tauri-apps/api/core";

export type Lang = "en" | "es";

const sys = (): Lang => (navigator.language.toLowerCase().startsWith("es") ? "es" : "en");
let lang: Lang = localStorage.getItem("lang") === "en" ? "en" : localStorage.getItem("lang") === "es" ? "es" : sys();
document.documentElement.lang = lang;

export const currentLang = () => lang;
export const t = (en: string, es: string) => (lang === "es" ? es : en);

/// Ask the backend which language applies; reload the page if it isn't the
/// one this page was drawn in.
export async function syncLang() {
  try {
    const r = await invoke<{ setting: string; lang: Lang }>("language_get");
    if (r && r.lang !== lang) {
      localStorage.setItem("lang", r.lang);
      location.reload();
    }
  } catch {
    /* no backend (tests): keep the guess */
  }
}

/// Texts of index.html: an element with `data-en` gets that text in English
/// (its own text is the Spanish); `data-en-title` and `data-en-ph` do the
/// same for its title and placeholder.
export function translateStatic(root: ParentNode = document) {
  if (lang === "es") return;
  root.querySelectorAll<HTMLElement>("[data-en]").forEach((e) => (e.textContent = e.dataset.en!));
  root.querySelectorAll<HTMLElement>("[data-en-title]").forEach((e) => (e.title = e.dataset.enTitle!));
  root.querySelectorAll<HTMLInputElement>("[data-en-ph]").forEach((e) => (e.placeholder = e.dataset.enPh!));
}

export async function setLanguage(value: "auto" | "en" | "es") {
  const got = await invoke<Lang>("language_set", { value });
  localStorage.setItem("lang", got);
  if (got !== lang) location.reload();
}
