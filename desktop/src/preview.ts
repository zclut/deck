// Preview pages in the main area: images, GIFs, videos, audio and PDFs
// straight from disk (Tauri's asset protocol), and Markdown rendered like
// GitHub's. No app outside Deck opens.

import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { marked } from "marked";
import { el } from "./ext";
import { getSetting } from "./settings";
import { t } from "./i18n";

export type PreviewKind = "image" | "video" | "audio" | "pdf" | "markdown";

const KINDS: Record<string, PreviewKind> = {
  png: "image", jpg: "image", jpeg: "image", gif: "image", webp: "image", bmp: "image", svg: "image", ico: "image",
  avif: "image", heic: "image", tif: "image", tiff: "image",
  mp4: "video", mov: "video", m4v: "video", webm: "video",
  mp3: "audio", wav: "audio", m4a: "audio", aac: "audio", flac: "audio", ogg: "audio",
  pdf: "pdf",
  md: "markdown", markdown: "markdown", mdx: "markdown",
};

export const PREVIEW_EXTS = Object.keys(KINDS);

export function previewKind(path: string): PreviewKind | null {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  return path.includes(".") ? KINDS[ext] ?? null : null;
}

export interface PreviewHost {
  /// Open another file (a relative link in Markdown), by absolute path.
  open(abs: string): void;
  /// Open an http(s) link in the browser.
  external(url: string): void;
  toast(e: unknown): void;
}

const dirOf = (p: string) => p.slice(0, p.lastIndexOf("/"));
const baseOf = (p: string) => p.slice(p.lastIndexOf("/") + 1);

/// `ref` (relative to the file at `from`, or absolute) → absolute path.
function resolve(from: string, ref: string): string {
  if (ref.startsWith("/")) return ref;
  const parts = dirOf(from).split("/");
  for (const seg of ref.split("/")) {
    if (seg === "..") parts.pop();
    else if (seg && seg !== ".") parts.push(seg);
  }
  return parts.join("/");
}

const src = (abs: string) => convertFileSrc(abs);

/// How the Markdown page in view takes a new text of its file.
let shown: { abs: string; page: HTMLElement; update: () => void } | null = null;

/// The file may have changed on disk (an agent writing it): show it as it
/// is now. Unsaved edits are left alone.
export async function refreshPreview(abs: string) {
  const s = shown;
  if (!s || s.abs !== abs || !s.page.isConnected || previewDirty(abs)) return;
  const st = mdState(abs);
  const text = await invoke<string>("read_text", { path: abs }).catch(() => null);
  if (text == null || text === st.base || previewDirty(abs) || shown !== s) return;
  st.base = text;
  st.draft = null;
  s.update();
}

export async function renderPreview(host: HTMLElement, abs: string, h: PreviewHost) {
  const kind = previewKind(abs);
  const page = el("div", `pv pv-${kind}`);
  const bar = el("div", "pv-bar");
  bar.append(el("span", "pv-name", baseOf(abs)), el("span", "pv-dir", dirOf(abs).replace(/^\/Users\/[^/]+/, "~")));
  const body = el("div", "pv-body");
  page.append(bar, body);
  host.replaceChildren(page);

  const info = (text: string) => bar.insertBefore(el("span", "pv-info", text), bar.children[2] ?? null);
  const grow = el("span", "pv-grow");
  bar.append(grow);

  if (kind === "image") {
    const img = el("img");
    img.src = src(abs);
    img.alt = baseOf(abs);
    img.onload = () => info(`${img.naturalWidth} × ${img.naturalHeight}`);
    img.onerror = () => body.replaceChildren(el("div", "pv-err", t("Could not display the image.", "No se pudo mostrar la imagen.")));
    // Click: actual size ↔ fit.
    img.onclick = () => page.classList.toggle("pv-actual");
    img.title = t("Click: actual size / fit", "Clic: tamaño real / ajustar");
    body.append(img);
  } else if (kind === "video") {
    const v = el("video");
    v.src = src(abs);
    v.controls = true;
    v.autoplay = true;
    v.loop = true;
    v.muted = true; // autoplay needs it; the controls unmute
    v.playsInline = true;
    v.onloadedmetadata = () => info(`${v.videoWidth} × ${v.videoHeight} · ${Math.round(v.duration)} s`);
    v.onerror = () => body.replaceChildren(el("div", "pv-err", t("This video format can't be played here (try mp4, mov or webm).", "Este formato de vídeo no se puede reproducir aquí (prueba mp4, mov o webm).")));
    body.append(v);
  } else if (kind === "audio") {
    const a = el("audio");
    a.src = src(abs);
    a.controls = true;
    body.append(a);
  } else if (kind === "pdf") {
    const f = el("iframe");
    f.src = src(abs);
    body.append(f);
  } else if (kind === "markdown") {
    const st = mdState(abs);
    const seg = el("div", "segc pv-seg");
    const viewB = el("button", "", t("Preview", "Vista"));
    const codeB = el("button", "", t("Code", "Código"));
    viewB.type = codeB.type = "button";
    seg.append(viewB, codeB);
    const dirty = el("span", "pv-dirty", t("● unsaved", "● sin guardar"));
    const saveB = el("button", "", t("Save", "Guardar"));
    saveB.title = t("Save (⌘S)", "Guardar (⌘S)");
    const reloadBtn = el("button", "", "↻");
    reloadBtn.title = t("Reload the file (discards unsaved changes)", "Volver a leer el fichero (descarta lo no guardado)");
    bar.append(dirty, saveB, reloadBtn, seg);

    const sync = () => {
      const changed = st.draft != null && st.draft !== st.base;
      dirty.hidden = !changed;
      saveB.hidden = !changed;
      viewB.classList.toggle("on", st.mode === "view");
      codeB.classList.toggle("on", st.mode === "code");
      page.classList.toggle("pv-code", st.mode === "code");
    };
    const save = async () => {
      window.clearTimeout(st.timer);
      const text = st.draft;
      if (text == null || text === st.base) return;
      try {
        await invoke("write_text", { path: abs, text, base: st.base });
        st.base = text;
        // More may have been typed meanwhile.
        if (st.draft === text) st.draft = null;
        st.failed = false;
        sync();
      } catch (e) {
        // Saving by itself, once is enough.
        if (!st.failed || !getSetting("autosave")) h.toast(e);
        st.failed = true;
      }
    };
    const show = () => {
      const text = st.draft ?? st.base ?? "";
      if (st.mode === "view") {
        body.replaceChildren(markdown(text, abs, h));
      } else {
        const ta = el("textarea", "pv-src") as HTMLTextAreaElement;
        ta.spellcheck = false;
        ta.value = text;
        ta.oninput = () => {
          st.draft = ta.value;
          sync();
          window.clearTimeout(st.timer);
          if (getSetting("autosave")) st.timer = window.setTimeout(save, 1000);
        };
        ta.onkeydown = (e) => {
          if (e.key === "s" && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            e.stopPropagation();
            save();
          } else if (e.key === "Tab" && !e.metaKey && !e.ctrlKey && !e.altKey) {
            e.preventDefault();
            e.stopPropagation();
            document.execCommand("insertText", false, "  ");
          }
        };
        body.replaceChildren(ta);
        ta.focus();
        ta.setSelectionRange(0, 0);
      }
      sync();
    };
    viewB.onclick = () => {
      st.mode = "view";
      show();
    };
    codeB.onclick = () => {
      st.mode = "code";
      show();
    };
    saveB.onclick = save;
    reloadBtn.onclick = () => {
      st.base = null;
      st.draft = null;
      renderPreview(host, abs, h);
    };
    if (st.base == null) {
      try {
        st.base = await invoke<string>("read_text", { path: abs });
      } catch (e) {
        body.append(el("div", "pv-err", String(e)));
        return;
      }
    }
    show();
    shown = {
      abs,
      page,
      update: () => {
        const top = body.scrollTop, ta = body.querySelector("textarea");
        if (ta) {
          const [from, to, y] = [ta.selectionStart, ta.selectionEnd, ta.scrollTop];
          ta.value = st.base ?? "";
          ta.setSelectionRange(from, to);
          ta.scrollTop = y;
        } else show();
        body.scrollTop = top;
        sync();
      },
    };
  }
}

/// Per Markdown file: the mode shown, the text read from disk and any
/// unsaved edit (kept while its tab is open).
interface MdState {
  mode: "view" | "code";
  base: string | null;
  draft: string | null;
  /// Saving by itself, a moment after the last key.
  timer?: number;
  failed?: boolean;
}
const mdStates = new Map<string, MdState>();
function mdState(abs: string): MdState {
  let s = mdStates.get(abs);
  if (!s) mdStates.set(abs, (s = { mode: "view", base: null, draft: null }));
  return s;
}
/// Whether `abs` has edits not saved.
export function previewDirty(abs: string): boolean {
  const s = mdStates.get(abs);
  return !!s && s.draft != null && s.draft !== s.base;
}
/// Forget a closed preview's state.
export function forgetPreview(abs: string) {
  window.clearTimeout(mdStates.get(abs)?.timer);
  mdStates.delete(abs);
}

export function markdown(text: string, file: string, h: PreviewHost): HTMLElement {
  const art = el("article", "md");
  const html = marked.parse(text, { gfm: true, async: false }) as string;
  const doc = new DOMParser().parseFromString(html, "text/html");
  // Nothing active from the file: no scripts, frames, forms or handlers.
  doc.querySelectorAll("script, iframe, object, embed, form, style, link, meta, base").forEach((n) => n.remove());
  for (const n of doc.body.querySelectorAll("*")) {
    for (const a of [...n.attributes]) {
      if (a.name.startsWith("on") || /^\s*javascript:/i.test(a.value)) n.removeAttribute(a.name);
    }
  }
  // Local images from disk.
  for (const img of doc.querySelectorAll("img")) {
    const s = img.getAttribute("src") ?? "";
    if (s && !/^(https?:|data:)/i.test(s)) img.src = src(resolve(file, decodeURI(s.split("#")[0])));
    img.loading = "lazy";
  }
  // Task lists keep their state read-only.
  doc.querySelectorAll("input[type=checkbox]").forEach((c) => c.setAttribute("disabled", ""));
  art.append(...[...doc.body.childNodes]);
  // Links: anchors scroll, web links go to the browser, files open here.
  art.addEventListener("click", (e) => {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    const href = a.getAttribute("href") ?? "";
    e.preventDefault();
    if (href.startsWith("#")) {
      const id = decodeURIComponent(href.slice(1));
      art.querySelector(`[id="${CSS.escape(id)}"]`)?.scrollIntoView({ behavior: "smooth" });
    } else if (/^(https?:|mailto:)/i.test(href)) h.external(href);
    else if (href) h.open(resolve(file, decodeURI(href.split("#")[0])));
  });
  // Headings get ids for #anchors, like GitHub's.
  for (const hd of art.querySelectorAll("h1, h2, h3, h4, h5, h6")) {
    if (!hd.id) hd.id = (hd.textContent ?? "").trim().toLowerCase().replace(/[^\p{L}\p{N} -]/gu, "").replace(/ /g, "-");
  }
  return art;
}
