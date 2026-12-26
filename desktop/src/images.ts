// Images on the clipboard: they are kept in a file, and the agent is given
// its path.

import { invoke } from "@tauri-apps/api/core";

/// The images of a paste, which is then taken care of. None when it is text
/// (a spreadsheet's cells come as both).
export function pastedImages(e: ClipboardEvent): File[] {
  const files = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith("image/"));
  const text = e.clipboardData?.getData("text/plain").trim() ?? "";
  // A file copied in Finder brings its name.
  if (!files.length || (text && !files.some((f) => text.includes(f.name)))) return [];
  e.preventDefault();
  e.stopPropagation();
  return files;
}

export async function keepImage(f: File): Promise<{ path: string; url: string }> {
  const url = await new Promise<string>((ok, no) => {
    const r = new FileReader();
    r.onload = () => ok(r.result as string);
    r.onerror = () => no(r.error);
    r.readAsDataURL(f);
  });
  return { path: await invoke<string>("image_save", { data: url.slice(url.indexOf(",") + 1) }), url };
}
