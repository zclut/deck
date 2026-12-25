// Web links in the consoles: a click opens them in the browser. Two kinds:
// URLs in the text (this provider) and OSC 8 links, whose text can be
// anything ("the PR"), which xterm finds itself and hands to `linkHandler`.

import type { IBufferLine, ILink, ILinkProvider, Terminal } from "@xterm/xterm";

const URL_RE = /https?:\/\/[^\s"'<>`{}|\\^│]+/g;
/// Rows a URL can take.
const MAX_ROWS = 12;

/// The URL without what the sentence around it adds: "(see https://a.b/c)."
export function trimUrl(url: string): string {
  for (;;) {
    const last = url[url.length - 1];
    if (/[.,;:!?*_~]/.test(last)) url = url.slice(0, -1);
    else if (last === ")" && url.split("(").length < url.split(")").length) url = url.slice(0, -1);
    else if (last === "]" && url.split("[").length < url.split("]").length) url = url.slice(0, -1);
    else return url;
  }
}

/// A row's text with the column of each character (wide ones take two).
function read(line: IBufferLine): { text: string; cols: number[] } {
  let text = "";
  const cols: number[] = [];
  for (let x = 0; x < line.length; x++) {
    const c = line.getCell(x);
    if (!c || c.getWidth() === 0) continue;
    const s = c.getChars() || " ";
    for (let i = 0; i < s.length; i++) cols.push(x);
    text += s;
  }
  return { text, cols };
}

/// URLs in the console's text. A URL that fills its row goes on in the next
/// one: also when the row isn't marked as wrapped, because the daemon's
/// snapshot (a console opened again) loses that mark.
export function urlLinks(term: Terminal, open: (url: string) => void): ILinkProvider {
  return {
    provideLinks(y, done) {
      const buf = term.buffer.active;
      const joins = (n: number) => {
        const a = buf.getLine(n), b = buf.getLine(n + 1);
        if (!a || !b) return false;
        if (b.isWrapped) return true;
        const { text } = read(a);
        return /https?:\/\/\S*$|^\S+$/.test(text) && /^[^\s"'<>`{}|\\^│]/.test(read(b).text);
      };
      let first = y - 1;
      while (first > 0 && y - 1 - first < MAX_ROWS && joins(first - 1)) first--;
      let text = "";
      const at: { x: number; y: number }[] = [];
      for (let n = first; n < first + 2 * MAX_ROWS; n++) {
        const line = buf.getLine(n);
        if (!line) break;
        const r = read(line);
        text += r.text;
        for (const x of r.cols) at.push({ x: x + 1, y: n + 1 });
        if (!joins(n)) break;
      }
      const links: ILink[] = [];
      for (const m of text.matchAll(URL_RE)) {
        const url = trimUrl(m[0]);
        const start = at[m.index!], end = at[m.index! + url.length - 1];
        if (start.y > y || end.y < y) continue;
        links.push({ range: { start, end }, text: url, activate: (_e, uri) => open(uri) });
      }
      done(links.length ? links : undefined);
    },
  };
}
