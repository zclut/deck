// The question an agent is asking in its console (a permission, a menu, its
// own questions), read from the screen: what is there is what gets answered.

import type { Terminal } from "@xterm/xterm";

export interface Option {
  n: number;
  label: string;
  desc: string;
  /// null: not a box to tick.
  checked: boolean | null;
  /// Choosing it means writing an answer.
  free: boolean;
}
export interface Menu {
  title: string;
  options: Option[];
  /// With boxes: the row that goes on ("Next", "Submit").
  next: string | null;
  /// Where the console's cursor is.
  at: number | "next" | null;
  /// It is being written in: the arrows move the text cursor there.
  writing: boolean;
  /// Same menu, same key.
  key: string;
}

const RULE = /^\s*[─━▔═]{8,}\s*$/;
const OPTION = /^(\s*)([❯›])?(\s*)(\d)\.\s+(?:\[(.)\]\s*)?(\S.*)$/;
const NEXT = /^\s*([❯›])?\s*(Next|Submit)\s*$/;
const FOOT = /\besc to (cancel|exit|go back)\b|\benter to (confirm|select|submit|continue)\b/i;

function screen(term: Terminal): string[] {
  const b = term.buffer.active;
  const rows: string[] = [];
  for (let y = b.baseY + term.rows - 1; y >= b.baseY; y--) {
    const s = b.getLine(y)?.translateToString(true).replace(/[│┃|]/g, " ").trimEnd() ?? "";
    if (s || rows.length) rows.unshift(s);
  }
  return rows;
}

/// null: nothing is being asked. "other": something is, but it is not a
/// list that can be shown elsewhere.
export function menuIn(term: Terminal): Menu | "other" | null {
  return parseMenu(screen(term));
}

export function parseMenu(rows: string[]): Menu | "other" | null {
  const foot = rows.slice(-4).some((s) => FOOT.test(s));
  // The last list numbered 1, 2, 3…
  let list: { y: number; m: RegExpExecArray }[] = [];
  let last: typeof list = [];
  rows.forEach((s, y) => {
    const m = OPTION.exec(s);
    if (!m) return;
    const n = Number(m[4]);
    if (n === 1) list = [{ y, m }];
    else if (list.length && n === list.length + 1) list.push({ y, m });
    else return;
    if (list.length > 1) last = list;
  });
  const cursor = last.find((o) => o.m[2]);
  if (!last.length || (!foot && !cursor)) return foot ? "other" : null;
  const end = last[last.length - 1].y;
  // An empty prompt after it: that was a message, not a menu.
  if (!foot && rows.slice(end + 1).some((s) => /^\s*[❯›](\s*$|\s+\D)/.test(s))) return null;
  // Far from the end, it is only text with a list.
  if (rows.length - end > 12) return foot ? "other" : null;

  let next: string | null = null;
  let at = (cursor ? Number(cursor.m[4]) : null) as Menu["at"];
  const options = last.map(({ y, m }, i): Option => {
    // Some menus have the description in a column of its own.
    const [label, ...more] = m[6].trim().split(/\s{2,}/);
    const desc = [more.join(" ")];
    const until = i + 1 < last.length ? last[i + 1].y : rows.length;
    for (let k = y + 1; k < until; k++) {
      const row = rows[k];
      const go = NEXT.exec(row);
      if (go) {
        next = go[2];
        if (go[1]) at = "next";
        break;
      }
      if (!row.trim() || FOOT.test(row) || row.search(/\S/) <= s0(m)) break;
      desc.push(row.trim());
    }
    return {
      n: Number(m[4]),
      label,
      desc: desc.filter(Boolean).join(" "),
      checked: m[5] === undefined ? null : m[5].trim() !== "",
      free: /^type something/i.test(label),
    };
  });

  const title: string[] = [];
  for (let y = last[0].y - 1; y >= 0 && title.length < 40; y--) {
    if (RULE.test(rows[y]) || /^\s?[•❯›⏺]\s/.test(rows[y])) break;
    if (!/^\s*╌+\s*$/.test(rows[y])) title.unshift(rows[y].trimEnd());
  }
  const pad = Math.min(...title.filter((s) => s.trim()).map((s) => s.search(/\S/)));
  const text = title.map((s) => s.slice(Number.isFinite(pad) ? pad : 0)).join("\n").replace(/\n{2,}/g, "\n").trim();
  // A message being written that has a list, not a menu.
  if (!foot && !text) return null;
  return {
    title: text,
    options,
    next,
    at,
    writing: options.some((o) => o.checked !== null) && rows.slice(-4).some((s) => /enter to confirm/i.test(s)) && at !== "next",
    key: JSON.stringify([text, options.map((o) => [o.label, o.checked]), next]),
  };
}

/// The column of an option's number.
function s0(m: RegExpExecArray): number {
  return m[1].length + (m[2] ? 1 : 0) + m[3].length;
}
