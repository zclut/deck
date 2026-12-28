// Consoles drawn with the graphics card, as VS Code and Orca do: much less
// work than a page element for each piece of text.

import { WebglAddon } from "@xterm/addon-webgl";
import type { Terminal } from "@xterm/xterm";

/// Times it failed. The card can also drop everything once in a while (the
/// computer slept): after a few, no more tries until the app starts again.
let failed = 0;
const TRIES = 3;

const ruler = document.createElement("canvas").getContext("2d");

/// The card draws letters in whole pixels of the screen and cuts what is
/// left, so they get closer together: round to the nearest instead. Again
/// with another text size or screen.
export function spaceLetters(term: Terminal) {
  if (!ruler) return;
  ruler.font = `${term.options.fontSize}px ${term.options.fontFamily}`;
  const width = ruler.measureText("W").width * devicePixelRatio;
  const add = Math.round(width) - Math.floor(width);
  if (term.options.letterSpacing !== add) term.options.letterSpacing = add;
}

/// Draws `term` (already in the page) with the card until the returned
/// function is called; if it can't, as always. `lost`: it stopped being
/// able to, and is drawn as always from now on.
export function drawWithGpu(term: Terminal, lost: () => void): (() => void) | null {
  if (failed >= TRIES) return null;
  let gpu: WebglAddon | null = new WebglAddon();
  const stop = () => {
    const g = gpu;
    gpu = null;
    try {
      g?.dispose();
      term.options.letterSpacing = 0;
    } catch {
      /* already gone */
    }
  };
  try {
    gpu.onContextLoss(() => {
      failed++;
      stop();
      lost();
    });
    spaceLetters(term);
    term.loadAddon(gpu);
  } catch {
    failed = TRIES;
    stop();
    return null;
  }
  return stop;
}
