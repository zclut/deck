// A made-up backend for the desktop page, injected by desktop-demo.mjs
// before the page loads: no daemon, no real projects or accounts.
(() => {
  localStorage.setItem("lang", "en");
  const R = "/home/ana/shop";
  const CART = `${R}/backend-wt/feat-shopping-cart`;
  const AUTH = `${R}/backend-wt/fix-auth`;
  if (!localStorage.getItem("ws")) localStorage.setItem("ws", CART);

  const tab = (ws, name, kind, agent = null) => ({ id: `${ws}#${name}`, name, kind, status: "running", code: null, agent });
  const ws = (path, branch, tabs, worktree = false) => ({ name: branch, branch, path, worktree, missing: false, activeTab: 0, tabs });
  const tree = {
    active: 0,
    templates: [{ label: "claude", kind: "claude" }, { label: "codex", kind: "codex" }, { label: "shell", kind: "shell" }],
    projects: [
      { name: "shop", collapsed: false, folders: [
        { name: "backend", path: `${R}/backend`, workspaces: [
          ws(`${R}/backend`, "dev", [tab(`${R}/backend`, "shell", "shell")]),
          ws(CART, "feat/shopping-cart", [tab(CART, "claude", "claude", "working"), tab(CART, "cargo watch", "command"), tab(CART, "shell", "shell")], true),
          ws(AUTH, "fix/auth", [tab(AUTH, "claude", "claude", "waiting")], true),
        ] },
        { name: "frontend", path: `${R}/frontend`, workspaces: [
          ws(`${R}/frontend`, "main", [tab(`${R}/frontend`, "codex", "codex", "done"), tab(`${R}/frontend`, "pnpm dev", "command")]),
        ] },
      ] },
      { name: "blog", collapsed: false, folders: [{ name: "blog", path: "/home/ana/blog", workspaces: [ws("/home/ana/blog", "main", [])] }] },
    ],
  };

  const d = "\x1b[2m", o = "\x1b[38;5;173m", g = "\x1b[32m", y = "\x1b[33m", c = "\x1b[36m", b = "\x1b[1m", r = "\x1b[0m";
  const SCREENS = {
    [`${CART}#claude`]: [
      `${d}>${r} add a total to the cart endpoint, tax included`, "",
      `${o}●${r} Read ${d}src/cart/mod.rs${r}`,
      `${o}●${r} Edit ${d}src/cart/mod.rs${r}  ${g}+42${r} \x1b[31m-3${r}`,
      `  ${d}│${r} ${g}+ pub fn total(&self, tax: Decimal) -> Decimal {${r}`,
      `  ${d}│${r} ${g}+     self.subtotal() * (Decimal::ONE + tax)${r}`,
      `  ${d}│${r} ${g}+ }${r}`,
      `${o}●${r} Bash ${d}cargo test cart${r}`,
      `  ${d}│${r} test cart::total_with_tax ... ${g}ok${r}`,
      `  ${d}│${r} test routes::cart::get_total ... ${g}ok${r}`,
      `  ${d}│${r} test result: ${g}ok${r}. 6 passed; 0 failed`, "",
      "The cart now returns `total` next to `subtotal`.", "",
      `${c}✻ Writing the migration…${r} ${d}(esc to interrupt)${r}`,
    ],
    [`${AUTH}#claude`]: [
      `${d}>${r} sessions expire too early, find out why`, "",
      `${o}●${r} Read ${d}src/auth/session.rs${r}`, "",
      "`expires_at` is set in seconds but compared in milliseconds.", "",
      `${y}╭────────────────────────────────────────────╮${r}`,
      `${y}│${r} Edit src/auth/session.rs?                  ${y}│${r}`,
      `${y}│${r}   ${b}1. Yes${r}                                   ${y}│${r}`,
      `${y}│${r}   2. Yes, and don't ask again              ${y}│${r}`,
      `${y}│${r}   3. No, tell me what to do differently    ${y}│${r}`,
      `${y}╰────────────────────────────────────────────╯${r}`,
    ],
  };

  const change = (section, path, mark, added, removed) => ({ section, path, orig: null, mark, added, removed });
  const changes = [
    change("staged", "src/routes/mod.rs", "M", 12, 3),
    change("unstaged", "src/cart/mod.rs", "M", 9, 1),
    change("unstaged", "Cargo.toml", "M", 2, 1),
    change("untracked", "migrations/0007_cart.sql", "U", 18, 0),
  ];
  const now = Math.floor(Date.now() / 1000);
  const commit = (i, subject, author, date, refs = []) => ({
    hash: i.repeat(40), short: i.repeat(7), author, email: `${author}@example.com`, time: now - 7200, date, refs, parents: 1, subject, body: "",
  });
  const commits = [
    commit("a", "feat: add items to the cart", "ana", "3 hours ago", ["HEAD -> feat/shopping-cart"]),
    commit("b", "fix: rate limit per user", "luis", "yesterday", ["dev", "tag: v0.4.0"]),
    commit("c", "refactor: split the routes", "luis", "2 days ago"),
    commit("d", "chore: bump axum", "ana", "4 days ago"),
    commit("e", "docs: how to run the tests", "luis", "last week"),
  ];
  const before = `use rust_decimal::Decimal;

pub struct Cart {
    pub items: Vec<Item>,
}

impl Cart {
    pub fn subtotal(&self) -> Decimal {
        self.items.iter().map(|i| i.price).sum()
    }
}
`;
  const after = `use rust_decimal::Decimal;

pub struct Cart {
    pub items: Vec<Item>,
}

impl Cart {
    pub fn subtotal(&self) -> Decimal {
        self.items.iter().map(|i| i.price * i.quantity).sum()
    }

    /// What the customer pays, tax included.
    pub fn total(&self, tax: Decimal) -> Decimal {
        self.subtotal() * (Decimal::ONE + tax)
    }
}
`;
  const side = (text, title) => ({ exists: true, text, binary: false, big: false, title });
  const README = `# shop-backend

The store's API, in Rust.

## Cart

- \`GET /cart\` returns the **subtotal** and the **total** with tax
- \`POST /cart/items\` adds a product

| Route | Auth | Since |
| --- | --- | --- |
| \`/cart\` | yes | 0.4 |
| \`/products\` | no | 0.1 |

\`\`\`rust
let total = cart.total(store.tax);
\`\`\`

> Prices are stored in cents.
`;
  const agent = (id, name, icon, color) => ({
    id, name, command: id, args: "", icon, color, prompt: "arg", prompt_flag: "", type_delay_ms: 0, env: {}, note: "", found: true, resolved: `/usr/local/bin/${id}`, kind: id,
  });
  const bot = (id, name, agent, prompt) => ({ id, name, agent, prompt, args: "", workspace: null });
  const task = (id, name, when, action, enabled, next) => ({
    id, name, enabled, when, action, workspace: CART, reuse_tab: true, catch_up: false, last_run: now - 3600, next_run: enabled ? now + next : null,
    history: [{ at: now - 3600, manual: false, tab: null, code: 0, error: null }],
  });

  const answers = {
    language_get: () => ({ setting: "en", lang: "en" }),
    tree: () => tree,
    get_settings: () => ({}),
    integrations_list: () => [agent("claude", "Claude Code", "✻", "#d97757"), agent("codex", "Codex", "✻", "#b0b0b0")],
    integrations_presets: () => [],
    bots_list: () => [bot("review", "Reviewer", "claude", "Review this branch"), bot("tests", "Test writer", "codex", "Add the missing tests")],
    schedules_list: () => [
      task("a", "Morning review", { kind: "weekdays", at: "09:00" }, { kind: "bot", bot: "review" }, true, 40000),
      task("b", "Run the tests", { kind: "every", minutes: 120 }, { kind: "command", command: "cargo test" }, true, 3600),
      task("c", "Update dependencies", { kind: "cron", expr: "0 8 * * 1" }, { kind: "command", command: "cargo update" }, false, 0),
    ],
    plan_usage: () => [
      { provider: "claude", error: null, windows: [{ label: "5h", used: 38, resetsAt: now + 8000 }, { label: "7d", used: 61, resetsAt: now + 260000 }] },
      { provider: "codex", error: null, windows: [{ label: "5h", used: 12, resetsAt: now + 12000 }] },
    ],
    list_files: () => [".env", ".gitignore", "Cargo.toml", "README.md", "migrations/0007_cart.sql", "src/main.rs", "src/cart/mod.rs", "src/routes/cart.rs", "src/routes/mod.rs", "src/auth/session.rs"],
    fs_empty_dirs: () => [],
    fs_left_out: ({ open }) => ({ ignored: [".env", "target/"], closed: [], kids: open.includes("target") ? { target: ["debug/", "CACHEDIR.TAG"] } : {} }),
    commands_list: () => ({ commands: [], warning: null }),
    scm_status: ({ path }) => {
      const branch = tree.projects.flatMap((p) => p.folders.flatMap((f) => f.workspaces)).find((w) => w.path === path)?.branch ?? "main";
      const mine = path === CART;
      return { branch, upstream: `origin/${branch}`, ahead: mine ? 1 : 0, behind: 0, changes: mine ? changes : [change("unstaged", "src/auth/session.rs", "M", 1, 1)], hasHead: true, lastMessage: "", remotes: ["origin"], merging: false };
    },
    scm_models: () => ["haiku"],
    scm_log: () => commits,
    scm_commit_files: () => [change("", "src/cart/mod.rs", "M", 42, 3), change("", "src/routes/cart.rs", "M", 18, 0)],
    scm_diff: () => ({ left: side(before, "Index"), right: side(after, "Working Tree") }),
    scm_branches: () => [],
    read_text: () => README,
    agent_models: () => [],
  };

  const callbacks = new Map(), events = new Map();
  let next = 1;
  const emit = (event, payload) => (events.get(event) ?? []).forEach((id) => callbacks.get(id)?.({ event, id, payload }));
  const b64 = (s) => btoa(String.fromCharCode(...new TextEncoder().encode(s)));
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
    transformCallback(f) {
      callbacks.set(next, f);
      return next++;
    },
    convertFileSrc: (p) => p,
    async invoke(cmd, args) {
      if (cmd === "plugin:event|listen") {
        events.set(args.event, [...(events.get(args.event) ?? []), args.handler]);
        return next++;
      }
      if (cmd === "open_tab") {
        const lines = SCREENS[args.id] ?? [`${c}~/shop${r} ${g}❯${r} `];
        setTimeout(() => emit("snapshot", { id: args.id, rows: args.rows, cols: args.cols, data: b64("\x1b[?25l" + lines.join("\r\n")) }), 0);
        return null;
      }
      return answers[cmd] ? structuredClone(answers[cmd](args)) : null;
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
})();
