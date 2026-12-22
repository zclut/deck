// Diff for the diff editor: Myers' O(ND) algorithm on lines, then on
// words inside changed lines, and the rows VS Code's diff editor shows
// (side by side with fillers, or inline).

export type Op = "=" | "-" | "+";

/// Edit script turning `a` into `b`: one op per element ("=" keeps one of
/// each, "-" drops one of `a`, "+" takes one of `b`). Past `maxD` changes
/// the middle becomes one big replace.
export function diffOps<T>(a: T[], b: T[], maxD = 3000): Op[] {
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const ma = a.slice(pre, a.length - suf), mb = b.slice(pre, b.length - suf);
  const mid = myers(ma, mb, maxD) ?? [...ma.map((): Op => "-"), ...mb.map((): Op => "+")];
  return [...Array<Op>(pre).fill("="), ...mid, ...Array<Op>(suf).fill("=")];
}

function myers<T>(a: T[], b: T[], maxD: number): Op[] | null {
  const n = a.length, m = b.length, max = n + m;
  if (!n) return Array<Op>(m).fill("+");
  if (!m) return Array<Op>(n).fill("-");
  const off = max + 1;
  const v = new Int32Array(2 * max + 3);
  const trace: Int32Array[] = [];
  for (let d = 0; d <= max; d++) {
    if (d > maxD) return null;
    // v at the start of round d, k in [-d-1, d+1].
    trace.push(v.slice(off - d - 1, off + d + 2));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[off + k - 1] < v[off + k + 1]) ? v[off + k + 1] : v[off + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) {
        x++;
        y++;
      }
      v[off + k] = x;
      if (x >= n && y >= m) return backtrack(trace, n, m);
    }
  }
  return null;
}

function backtrack(trace: Int32Array[], n: number, m: number): Op[] {
  const out: Op[] = [];
  let x = n, y = m;
  for (let d = trace.length - 1; d >= 0; d--) {
    const t = trace[d];
    const at = (k: number) => t[k + d + 1];
    const k = x - y;
    const pk = k === -d || (k !== d && at(k - 1) < at(k + 1)) ? k + 1 : k - 1;
    const px = at(pk), py = px - pk;
    while (x > px && y > py) {
      out.push("=");
      x--;
      y--;
    }
    if (d > 0) out.push(x === px ? "+" : "-");
    x = px;
    y = py;
  }
  return out.reverse();
}

// ── lines and rows ──

export function splitLines(text: string): string[] {
  if (!text) return [];
  const lines = text.split(/\r?\n/);
  if (lines[lines.length - 1] === "") lines.pop();
  return lines;
}

/// A range of characters inside a line that changed.
export type Range = [number, number];

export interface Side {
  n: number; // line number, 1-based
  text: string;
  ranges?: Range[];
}

/// One row of the side-by-side view: a side missing is a filler.
export interface Row {
  kind: "eq" | "chg";
  left?: Side;
  right?: Side;
}

/// One line of the inline view.
export interface Line {
  kind: "eq" | "del" | "add";
  old?: number;
  new?: number;
  text: string;
  ranges?: Range[];
}

export interface DiffModel {
  rows: Row[];
  inline: Line[];
  added: number;
  removed: number;
  /// Index of the first row (side by side) / line (inline) of each change.
  hunks: number[];
  inlineHunks: number[];
}

const TOKEN = /[\p{L}\p{N}_]+|\s+|[^\p{L}\p{N}_\s]/gu;

/// Changed characters of a pair of lines, word by word.
export function wordRanges(a: string, b: string): [Range[], Range[]] {
  if (a.length > 2000 || b.length > 2000) return [[[0, a.length]], [[0, b.length]]];
  const ta = a.match(TOKEN) ?? [], tb = b.match(TOKEN) ?? [];
  const ops = diffOps(ta, tb, 400);
  const ra: Range[] = [], rb: Range[] = [];
  let ia = 0, ib = 0, pa = 0, pb = 0;
  const push = (list: Range[], s: number, e: number) => {
    const last = list[list.length - 1];
    if (last && last[1] === s) last[1] = e;
    else list.push([s, e]);
  };
  for (const op of ops) {
    if (op === "=") {
      pa += ta[ia++].length;
      pb += tb[ib++].length;
    } else if (op === "-") {
      push(ra, pa, pa + ta[ia].length);
      pa += ta[ia++].length;
    } else {
      push(rb, pb, pb + tb[ib].length);
      pb += tb[ib++].length;
    }
  }
  return [ra, rb];
}

export function buildModel(leftText: string, rightText: string): DiffModel {
  const a = splitLines(leftText), b = splitLines(rightText);
  // Compare lines as numbers: one id per distinct text.
  const ids = new Map<string, number>();
  const id = (s: string) => {
    let v = ids.get(s);
    if (v === undefined) ids.set(s, (v = ids.size));
    return v;
  };
  const ops = diffOps(a.map(id), b.map(id));
  const model: DiffModel = { rows: [], inline: [], added: 0, removed: 0, hunks: [], inlineHunks: [] };
  let ia = 0, ib = 0, i = 0;
  while (i < ops.length) {
    if (ops[i] === "=") {
      model.rows.push({ kind: "eq", left: { n: ia + 1, text: a[ia] }, right: { n: ib + 1, text: b[ib] } });
      model.inline.push({ kind: "eq", old: ia + 1, new: ib + 1, text: a[ia] });
      ia++;
      ib++;
      i++;
      continue;
    }
    const dels: number[] = [], adds: number[] = [];
    while (i < ops.length && ops[i] !== "=") {
      if (ops[i] === "-") dels.push(ia++);
      else adds.push(ib++);
      i++;
    }
    model.removed += dels.length;
    model.added += adds.length;
    const pairs = Math.min(dels.length, adds.length);
    const lr: Range[][] = [], rr: Range[][] = [];
    for (let p = 0; p < pairs; p++) {
      const [x, y] = wordRanges(a[dels[p]], b[adds[p]]);
      // Lines with nothing in common: the whole line is the change.
      const common = a[dels[p]].length - x.reduce((s, r) => s + r[1] - r[0], 0);
      lr.push(common > 0 ? x : []);
      rr.push(common > 0 ? y : []);
    }
    model.hunks.push(model.rows.length);
    model.inlineHunks.push(model.inline.length);
    for (let p = 0; p < Math.max(dels.length, adds.length); p++) {
      const l = dels[p], r = adds[p];
      model.rows.push({
        kind: "chg",
        left: l === undefined ? undefined : { n: l + 1, text: a[l], ranges: lr[p] },
        right: r === undefined ? undefined : { n: r + 1, text: b[r], ranges: rr[p] },
      });
    }
    dels.forEach((l, p) => model.inline.push({ kind: "del", old: l + 1, text: a[l], ranges: lr[p] }));
    adds.forEach((r, p) => model.inline.push({ kind: "add", new: r + 1, text: b[r], ranges: rr[p] }));
  }
  return model;
}

/// Unchanged runs longer than this (plus context) fold when hiding
/// unchanged regions.
export const CONTEXT = 3;

/// Which items to show: indexes, and folds standing for hidden runs.
export type Shown = { i: number } | { fold: [number, number] };

export function fold(kinds: string[], hide: boolean, opened: Set<number>): Shown[] {
  const out: Shown[] = [];
  let i = 0;
  while (i < kinds.length) {
    if (!hide || kinds[i] !== "eq") {
      out.push({ i: i++ });
      continue;
    }
    let j = i;
    while (j < kinds.length && kinds[j] === "eq") j++;
    const start = i === 0 ? 0 : i + CONTEXT;
    const end = j === kinds.length ? j : j - CONTEXT;
    if (end - start > 2 && !opened.has(start)) {
      for (let k = i; k < start; k++) out.push({ i: k });
      out.push({ fold: [start, end] });
      for (let k = end; k < j; k++) out.push({ i: k });
    } else for (let k = i; k < j; k++) out.push({ i: k });
    i = j;
  }
  return out;
}
