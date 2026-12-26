// Settings → Editor: saving by itself, and colors in vim for more files.

import { invoke } from "@tauri-apps/api/core";
import { el } from "./ext";
import { t } from "./i18n";
import { getSetting, registerSettingsSection, setSetting } from "./settings";

interface Syntax {
  ext: string;
  lang: string;
}
interface Theme {
  id: string;
  name: string;
  colors: Record<string, string>;
}
let themes: { ours: Theme[]; vim: string[]; default: string } = { ours: [], vim: [], default: "own" };
const chosen = () => getSetting<string>("vimTheme") || themes.default;

export async function loadThemes() {
  themes = await invoke<typeof themes>("themes").catch(() => themes) ?? themes;
}
const theme = () => themes.ours.find((x) => x.id === chosen());
/// The background of vim's theme, when it is one of deck's.
export const vimBackground = () => theme()?.colors.bg ?? null;

/// A few lines of code in the colors of a theme.
function sample(c: Record<string, string>): HTMLElement {
  const pre = el("pre", "th-sample");
  pre.style.background = c.bg;
  pre.style.color = c.fg;
  const lines: [string, string][][] = [
    [["comment", "// Total of the cart"]],
    [["kw", "import"], ["fg", " { "], ["var", "Cart"], ["fg", " } "], ["kw", "from"], ["str", ' "./cart"'], ["fg", ";"]],
    [["kw", "export function"], ["fn", " total"], ["fg", "("], ["var", "cart"], ["fg", ": "], ["type", "Cart"], ["fg", ") {"]],
    [["kw", "  return"], ["var", " cart"], ["fg", ".lines."], ["fn", "length"], ["op", " * "], ["num", "21"], ["fg", ";"]],
    [["fg", "}"]],
  ];
  lines.forEach((l, i) => {
    const n = el("span", "", `${i + 1}  `);
    n.style.color = c.nr;
    pre.append(n, ...l.map(([k, s]) => {
      const e = el("span", "", s);
      e.style.color = c[k];
      return e;
    }), "\n");
  });
  return pre;
}

const list = () => getSetting<Syntax[]>("syntax") ?? [];
const clean = (s: string) => s.trim().replace(/^[*.]+/, "").toLowerCase();

export function initEditor(toast: (e: unknown) => void) {
  registerSettingsSection({
    id: "editor",
    title: "Editor",
    render: (host) => {
      const box = el("div", "sw-list");
      const b = el("button", "sw-row");
      b.setAttribute("role", "switch");
      const txt = el("span", "grow");
      txt.append(
        el("span", "", t("Save automatically", "Guardar automáticamente")),
        el("small", "", t("A second after you stop typing, in vim, Neovim and Markdown. Not if something else changed the file.", "Un segundo después de dejar de escribir, en vim, Neovim y Markdown. No si otro programa ha cambiado el fichero.")),
      );
      b.append(txt, el("i", "sw"));
      const draw = () => b.setAttribute("aria-checked", String(!!getSetting("autosave")));
      b.onclick = () => {
        setSetting("autosave", getSetting("autosave") ? undefined : true).catch(toast);
        draw();
      };
      draw();
      box.append(b);

      const rows = el("div", "syn-list");
      const langs = el("datalist");
      langs.id = "syn-langs";
      let known: string[] = [];
      const load = () => invoke<string[]>("syntax_list").then((l) => {
        known = l;
        langs.replaceChildren(...l.map((x) => {
          const o = el("option");
          o.value = x;
          return o;
        }));
      }, toast);
      const save = (l: Syntax[]) => {
        setSetting("syntax", l.length ? l : undefined).catch(toast);
        drawRows();
      };
      const drawRows = () => {
        rows.replaceChildren(...list().map((x) => {
          const r = el("div", "syn-row");
          const del = el("button", "", "✕");
          del.title = t("Remove", "Quitar");
          del.onclick = () => save(list().filter((y) => y.ext !== x.ext));
          r.append(el("span", "mono", x.ext), el("span", "muted", "→"), el("span", "grow", x.lang), del);
          return r;
        }));
        rows.hidden = !list().length;
      };
      const field = (ph: string) => {
        const i = el("input");
        i.placeholder = ph;
        i.spellcheck = false;
        i.setAttribute("aria-label", ph);
        return i;
      };
      const ext = field(t("Ending or name (foo, Buildfile)", "Extensión o nombre (foo, Buildfile)"));
      const lang = field(t("Color it as (python, html…)", "Colorear como (python, html…)"));
      lang.setAttribute("list", langs.id);
      const add = el("button", "primary", t("Add", "Añadir"));
      const go = () => {
        const [e, l] = [clean(ext.value), lang.value.trim()];
        if (!e || /\s/.test(e)) return ext.focus();
        if (!known.includes(l)) {
          lang.focus();
          return l ? toast(t(`vim has no colors for “${l}”: pick one of the list or add its file`, `vim no tiene colores para «${l}»: elige uno de la lista o añade su fichero`)) : undefined;
        }
        ext.value = lang.value = "";
        save([...list().filter((y) => y.ext !== e), { ext: e, lang: l }]);
        ext.focus();
      };
      add.onclick = () => go();
      ext.onkeydown = lang.onkeydown = (e) => {
        if (e.key === "Enter") go();
      };
      const form = el("div", "syn-form");
      form.append(ext, lang, add, langs);
      const file = el("button", "", t("Add a syntax file (.vim)…", "Añadir un fichero de sintaxis (.vim)…"));
      file.onclick = async () => {
        try {
          const got = await invoke<string | null>("syntax_add", { prompt: t("Syntax file for vim (name.vim)", "Fichero de sintaxis para vim (nombre.vim)") });
          if (!got) return;
          await load();
          lang.value = got;
          if (!ext.value) ext.value = got;
          ext.focus();
        } catch (e) {
          toast(e);
        }
      };
      const foot = el("div", "sw-foot");
      foot.append(el("span", "muted grow", t("For a language vim doesn't know. vim runs that file: only add ones you trust.", "Para un lenguaje que vim no conoce. vim ejecuta ese fichero: añade solo los que sean de fiar.")), file);
      drawRows();
      load();

      // ── theme and icons ──
      const pick = el("select") as HTMLSelectElement;
      const look = el("div");
      const drawLook = () => {
        const c = theme()?.colors;
        look.replaceChildren(...(c ? [sample(c)] : []));
      };
      const fill = () => {
        const opt = (v: string, n: string) => {
          const o = el("option", "", n) as HTMLOptionElement;
          o.value = v;
          return o;
        };
        pick.replaceChildren(
          opt("own", t("Your vim's own", "El de tu vim")),
          ...themes.ours.map((x) => opt(x.id, x.name)),
          ...themes.vim.map((x) => opt(x, `vim: ${x}`)),
        );
        pick.value = chosen();
        drawLook();
      };
      pick.onchange = () => {
        setSetting("vimTheme", pick.value).catch(toast);
        drawLook();
      };
      fill();
      if (!themes.ours.length) loadThemes().then(fill);
      const icons = el("div", "sw-list");
      const ic = el("button", "sw-row");
      ic.setAttribute("role", "switch");
      const it = el("span", "grow");
      it.append(el("span", "", t("Symbols icons", "Iconos Symbols")), el("small", "", t("By Miguel Solorio, as in VS Code. Off: simple letters.", "De Miguel Solorio, como en VS Code. Apagado: letras sencillas.")));
      ic.append(it, el("i", "sw"));
      const drawIc = () => ic.setAttribute("aria-checked", String(getSetting("fileIcons") !== "simple"));
      ic.onclick = () => {
        setSetting("fileIcons", getSetting("fileIcons") === "simple" ? undefined : "simple").catch(toast);
        drawIc();
      };
      drawIc();
      icons.append(ic);

      host.replaceChildren(
        box,
        el("h3", "syn-title", t("Theme in vim", "Tema en vim")),
        pick, look,
        el("p", "muted", t("It also changes the files already open, if they were opened with this version.", "También cambia los ficheros ya abiertos, si se abrieron con esta versión.")),
        el("h3", "syn-title", t("File icons", "Iconos de ficheros")),
        icons,
        el("h3", "syn-title", t("Syntax colors in vim", "Colores de sintaxis en vim")),
        el("p", "muted", t(
          "Deck adds Svelte, MDX, Prisma, Elixir and WGSL to the ones vim has. For other files, choose which language they are colored as. It applies to files opened from now on.",
          "Deck añade Svelte, MDX, Prisma, Elixir y WGSL a los que trae vim. Para otros ficheros, elige como qué lenguaje se colorean. Se aplica a los ficheros que abras a partir de ahora.",
        )),
        rows, form, foot,
      );
    },
  });
}
