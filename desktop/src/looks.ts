// When to look again at what is on disk. The system tells when something
// changes (`watch`), so there is no need to keep asking: only from time to
// time, in case some change was not told.

/// The system tells the changes; without it, everything is looked at often.
let told = false;
const all: (() => void)[] = [];

export function setTold(on: boolean) {
  if (told === on) return;
  told = on;
  all.forEach((plan) => plan());
}

/// Runs `look` when `soon` is called, at least `gap` ms after the last time
/// (longer if it is slow: a big repository), and every `rest` ms anyway.
/// Never while the window can't be seen: what is due waits for it.
export function looker(look: () => Promise<unknown> | void, gap: number, rest: number): () => void {
  let last = Date.now();
  let took = 0;
  let timer = 0;
  let running = false;
  let due = false;
  const plan = () => {
    clearTimeout(timer);
    if (document.hidden || running) return;
    const wait = due || !told ? Math.max(gap, took * 5) : rest;
    timer = window.setTimeout(go, Math.max(0, last + wait - Date.now()));
  };
  const go = async () => {
    due = false;
    running = true;
    const from = Date.now();
    try {
      await look();
    } catch {
      /* the next look will tell */
    } finally {
      last = Date.now();
      took = last - from;
      running = false;
      plan();
    }
  };
  document.addEventListener("visibilitychange", plan);
  all.push(plan);
  plan();
  return () => {
    due = true;
    plan();
  };
}
