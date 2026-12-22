// What the desktop GIF shows, step by step (see desktop-demo.mjs).
export default async ({ click, type, snap, still, js, sleep }) => {
  await js(`document.querySelector('#activity [title^="Source Control"]')?.click()`);
  await sleep(500);
  await snap(1600);
  await click("#tree *", "fix/auth", 1900);
  await click("#tree *", "feat/shopping-cart", 900);
  await click("#changes-pane .scm-row", "mod.rssrc/cart", 2300, 700);
  await still("desktop-diff");
  await click("#changes-pane textarea", "", 300);
  await type("feat: cart total with tax");
  await snap(900);
  await click("#changes-pane *", "History", 1300, 600);
  await click(".scm-commit", "add items", 1900, 600);
  await click("#activity button", "Explorer", 800);
  await click("#explorer *", "README.md", 2300, 700);
  await click("#nav-auto", "", 2400);
  await still("desktop-automations");
};
