// Preview pages in the main area: images, GIFs, videos, audio and PDFs
// straight from disk (Tauri's asset protocol), and Markdown rendered like
// GitHub's. No app outside Deck opens.

import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { marked } from "marked";
import { el } from "./ext";

export type PreviewKind = "image" | "video" | "audio" | "pdf" | "markdown";

const KINDS: Record<string, PreviewKind> = {
  png: "image", jpg: "image", jpeg: "image", gif: "image", webp: "image", bmp: "image", svg: "image", ico: "image",
  avif: "image", heic: "image", tif: "image", tiff: "image",
  mp4: "video", mov: "video", m4v: "video", webm: "video",
  mp3: "audio", wav: "audio", m4a: "audio", aac: "audio", flac: "audio", ogg: "audio",
  pdf: "pdf",
  md: "markdown", markdown: "markdown", mdx: "markdown",
};

export function previewKind(path: string): PreviewKind | null {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  return path.includes(".") ? KINDS[ext] ?? null : null;
}

export interface PreviewHost {
  /// Open another file (a relative link in Markdown), by absolute path.
  open(abs: string): void;
  /// Edit the file in the editor tab.
  edit(abs: string): void;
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
    img.onerror = () => body.replaceChildren(el("div", "pv-err", "No se pudo mostrar la imagen."));
    // Click: actual size ↔ fit.
    img.onclick = () => page.classList.toggle("pv-actual");
    img.title = "Clic: tamaño real / ajustar";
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
    v.onerror = () => body.replaceChildren(el("div", "pv-err", "Este formato de vídeo no se puede reproducir aquí (prueba mp4, mov o webm)."));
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
    const edit = el("button", "", "Editar");
    edit.onclick = () => h.edit(abs);
    const reloadBtn = el("button", "", "↻");
    reloadBtn.title = "Volver a leer el fichero";
    reloadBtn.onclick = () => renderPreview(host, abs, h);
    bar.append(reloadBtn, edit);
    try {
      const text = await invoke<string>("read_text", { path: abs });
      body.append(markdown(text, abs, h));
    } catch (e) {
      body.append(el("div", "pv-err", String(e)));
    }
  }
}

function markdown(text: string, file: string, h: PreviewHost): HTMLElement {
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
