// Our own dropdown for every <select>: WKWebView's native popup does not
// open in the app's window and looks out of place. The real <select> stays
// (hidden) in the page, so code keeps reading `value` and listening for
// `change`; this only draws a button and a list in its place.

import { t } from "./i18n";

const done = new WeakSet<HTMLSelectElement>();
let openPop: { pop: HTMLElement; close: () => void } | null = null;

function label(sel: HTMLSelectElement): string {
  return sel.selectedOptions[0]?.textContent?.trim() ?? "";
}

function enhance(sel: HTMLSelectElement) {
  if (done.has(sel) || sel.dataset.native != null) return;
  done.add(sel);
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "dd " + sel.className;
  const text = document.createElement("span");
  text.className = "dd-text";
  btn.append(text);
  const refresh = () => {
    text.textContent = label(sel) || "—";
    btn.disabled = sel.disabled;
  };
  sel.hidden = true;
  sel.after(btn);
  refresh();

  // Code that sets `value` (no event) must update the button too.
  const proto = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!;
  Object.defineProperty(sel, "value", {
    configurable: true,
    get: () => proto.get!.call(sel),
    set: (v) => {
      proto.set!.call(sel, v);
      refresh();
    },
  });
  const pi = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "selectedIndex")!;
  Object.defineProperty(sel, "selectedIndex", {
    configurable: true,
    get: () => pi.get!.call(sel),
    set: (v) => {
      pi.set!.call(sel, v);
      refresh();
    },
  });
  new MutationObserver(refresh).observe(sel, { childList: true, subtree: true, attributes: true });
  sel.addEventListener("change", refresh);

  btn.onclick = (e) => {
    e.stopPropagation();
    if (openPop) {
      const same = openPop.pop.dataset.for === sel.dataset.ddId;
      openPop.close();
      if (same) return;
    }
    show(sel, btn, refresh);
  };
  btn.onkeydown = (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === " " || e.key === "Enter") {
      e.preventDefault();
      if (!openPop) show(sel, btn, refresh);
    }
  };
}

let ids = 0;
function show(sel: HTMLSelectElement, btn: HTMLElement, refresh: () => void) {
  sel.dataset.ddId ||= String(++ids);
  const pop = document.createElement("div");
  pop.className = "dd-pop";
  pop.dataset.for = sel.dataset.ddId;
  const items: { el: HTMLElement; opt: HTMLOptionElement }[] = [];
  let cur = 0;
  // Options marked data-more hide behind a "Ver más" row, unless one is chosen.
  const moreOpts = [...sel.querySelectorAll<HTMLOptionElement>("option[data-more]")];
  const expanded = moreOpts.some((o) => o.selected);
  const later: HTMLElement[] = [];
  for (const node of [...sel.children]) {
    const add = (opt: HTMLOptionElement) => {
      const it = document.createElement("div");
      it.className = "dd-item" + (opt.selected ? " on" : "") + (opt.disabled ? " off" : "");
      it.textContent = opt.textContent;
      it.onmousedown = (e) => e.preventDefault();
      it.onclick = () => {
        if (opt.disabled) return;
        pick(opt);
      };
      const k = items.length;
      it.onmouseenter = () => {
        cur = k;
        mark();
      };
      items.push({ el: it, opt });
      if (opt.dataset.more != null && !expanded) {
        it.hidden = true;
        later.push(it);
      } else pop.append(it);
    };
    if (node instanceof HTMLOptGroupElement) {
      const h = document.createElement("div");
      h.className = "dd-group";
      h.textContent = node.label;
      pop.append(h);
      for (const o of node.querySelectorAll("option")) add(o);
    } else if (node instanceof HTMLOptionElement) add(node);
  }
  if (later.length) {
    const sep = document.createElement("div");
    sep.className = "dd-group";
    sep.textContent = t("More", "Más");
    sep.hidden = true;
    const moreRow = document.createElement("div");
    moreRow.className = "dd-more";
    moreRow.textContent = t(`Show more (${later.length})`, `Ver más (${later.length})`);
    moreRow.onmousedown = (e) => e.preventDefault();
    moreRow.onclick = (e) => {
      e.stopPropagation();
      sep.hidden = false;
      later.forEach((i) => (i.hidden = false));
      moreRow.remove();
      pop.style.maxHeight = "320px";
      sep.scrollIntoView({ block: "nearest" });
    };
    pop.append(sep, ...later, moreRow);
  }
  cur = Math.max(0, items.findIndex((i) => i.opt.selected));
  const mark = () => {
    items.forEach((i, k) => i.el.classList.toggle("sel", k === cur));
    items[cur]?.el.scrollIntoView({ block: "nearest" });
  };
  const pick = (opt: HTMLOptionElement) => {
    const changed = !opt.selected;
    opt.selected = true;
    refresh();
    close();
    if (changed) {
      sel.dispatchEvent(new Event("input", { bubbles: true }));
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    }
    btn.focus();
  };
  const keys = (e: KeyboardEvent) => {
    if (e.key === "Escape") close();
    else if (e.key === "ArrowDown") {
      let k = cur + 1;
      while (k < items.length && items[k].el.hidden) k++;
      if (k < items.length) cur = k;
    } else if (e.key === "ArrowUp") {
      let k = cur - 1;
      while (k >= 0 && items[k].el.hidden) k--;
      if (k >= 0) cur = k;
    }
    else if (e.key === "Enter" || e.key === " ") return (e.preventDefault(), e.stopPropagation(), items[cur] && pick(items[cur].opt));
    else return;
    e.preventDefault();
    e.stopPropagation();
    mark();
  };
  const outside = (e: MouseEvent) => {
    if (!pop.contains(e.target as Node) && e.target !== btn && !btn.contains(e.target as Node)) close();
  };
  const close = () => {
    pop.remove();
    window.removeEventListener("keydown", keys, true);
    window.removeEventListener("mousedown", outside, true);
    window.removeEventListener("resize", close);
    if (openPop?.pop === pop) openPop = null;
  };
  document.body.append(pop);
  const r = btn.getBoundingClientRect();
  pop.style.minWidth = `${r.width}px`;
  const below = window.innerHeight - r.bottom - 8;
  const h = Math.min(pop.scrollHeight, 320);
  pop.style.left = `${Math.min(r.left, window.innerWidth - pop.offsetWidth - 8)}px`;
  if (below >= h || below >= r.top) pop.style.top = `${r.bottom + 4}px`;
  else pop.style.top = `${Math.max(8, r.top - h - 4)}px`;
  pop.style.maxHeight = `${Math.max(120, Math.min(320, below >= h || below >= r.top ? below : r.top - 12))}px`;
  mark();
  window.addEventListener("keydown", keys, true);
  window.addEventListener("mousedown", outside, true);
  window.addEventListener("resize", close);
  openPop = { pop, close };
}

/// Replace every <select> in the page, now and later.
export function installDropdowns() {
  document.querySelectorAll("select").forEach(enhance);
  new MutationObserver((list) => {
    for (const m of list)
      for (const n of m.addedNodes) {
        if (n instanceof HTMLSelectElement) enhance(n);
        else if (n instanceof HTMLElement) n.querySelectorAll("select").forEach(enhance);
      }
  }).observe(document.body, { childList: true, subtree: true });
}
