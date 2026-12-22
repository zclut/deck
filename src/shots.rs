//! Screenshots and the demo GIF for the README, drawn by deck's own UI from
//! made-up projects. Run with
//! `DECK_SHOTS=docs/frames cargo test shots -- --ignored` and then
//! `python3 docs/render.py docs/frames docs`.
//! Each frame is a JSON grid of cells (symbol, colors, modifiers).

use std::path::PathBuf;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Color, Modifier};
use serde_json::{Value, json};

use crate::app::App;
use crate::model::WsRef;
use crate::protocol::AgentState;
use crate::term::Terminals;

const W: u16 = 150;
const H: u16 = 40;

const CART: &str = "~/github/tienda/backend-wt/feat-shopping-cart";
const AUTH: &str = "~/github/tienda/backend-wt/fix-auth";

fn agent_session() -> String {
    let dim = "\x1b[2m";
    let r = "\x1b[0m";
    [
        format!("{dim}>{r} add a total to the cart endpoint, tax included"),
        String::new(),
        format!("\x1b[33m●{r} Read {dim}src/cart/mod.rs{r}"),
        format!("\x1b[33m●{r} Edit {dim}src/cart/mod.rs{r}  \x1b[32m+42{r} \x1b[31m-3{r}"),
        format!("  {dim}│{r} \x1b[32m+ pub fn total(&self, tax: Decimal) -> Decimal {{{r}"),
        format!("  {dim}│{r} \x1b[32m+     self.subtotal() * (Decimal::ONE + tax){r}"),
        format!("  {dim}│{r} \x1b[32m+ }}{r}"),
        format!("\x1b[33m●{r} Edit {dim}src/routes/cart.rs{r}  \x1b[32m+18{r}"),
        format!("\x1b[33m●{r} Bash {dim}cargo test cart{r}"),
        format!("  {dim}│{r} running 6 tests"),
        format!("  {dim}│{r} test cart::total_with_tax ... \x1b[32mok{r}"),
        format!("  {dim}│{r} test cart::empty_cart_is_zero ... \x1b[32mok{r}"),
        format!("  {dim}│{r} test routes::cart::get_total ... \x1b[32mok{r}"),
        format!("  {dim}│{r} test result: \x1b[32mok{r}. 6 passed; 0 failed"),
        String::new(),
        "The cart now returns `total` next to `subtotal`. Tax comes from".to_string(),
        "the store settings, so the endpoint needs no new parameters.".to_string(),
        String::new(),
        format!("\x1b[36m✻ Writing the migration…{r} {dim}(esc to interrupt){r}"),
    ]
    .join("\r\n")
}

fn waiting_session() -> String {
    let dim = "\x1b[2m";
    let r = "\x1b[0m";
    [
        format!("{dim}>{r} sessions expire too early, find out why"),
        String::new(),
        format!("\x1b[33m●{r} Grep {dim}\"expires_at\" in src/{r}"),
        format!("\x1b[33m●{r} Read {dim}src/auth/session.rs{r}"),
        String::new(),
        "`expires_at` is set in seconds but compared in milliseconds.".to_string(),
        String::new(),
        format!("\x1b[33m╭──────────────────────────────────────────────╮{r}"),
        format!("\x1b[33m│{r} Edit src/auth/session.rs?                    \x1b[33m│{r}"),
        format!("\x1b[33m│{r}   \x1b[1m1. Yes{r}                                     \x1b[33m│{r}"),
        format!("\x1b[33m│{r}   2. Yes, and don't ask again                \x1b[33m│{r}"),
        format!("\x1b[33m│{r}   3. No, tell me what to do differently      \x1b[33m│{r}"),
        format!("\x1b[33m╰──────────────────────────────────────────────╯{r}"),
    ]
    .join("\r\n")
}

fn watch_output() -> String {
    let r = "\x1b[0m";
    [
        "[Running 'cargo check']".to_string(),
        format!("\x1b[1;32m    Checking{r} shop-backend v0.4.0"),
        format!("\x1b[1;33mwarning{r}\x1b[1m: unused import: `Decimal`{r}"),
        format!(" \x1b[1;34m-->{r} src/routes/cart.rs:3:5"),
        format!("\x1b[1;32m    Finished{r} `dev` profile in 1.84s"),
        "[Finished running. Exit status: 0]".to_string(),
    ]
    .join("\r\n")
}

fn shell_session() -> String {
    "\x1b[34m~/github/tienda/backend-wt/feat-shopping-cart\x1b[0m \x1b[35mfeat/shopping-cart\x1b[0m\r\n\x1b[32m❯\x1b[0m ".into()
}

fn color(c: Color) -> Value {
    match c {
        Color::Reset => Value::Null,
        Color::Indexed(i) => json!(i),
        Color::Rgb(r, g, b) => json!([r, g, b]),
        named => json!(format!("{named:?}")),
    }
}

struct Recorder {
    terms: Terminals,
    frames: Vec<Value>,
}

impl Recorder {
    fn snap(&mut self, app: &App, ms: u32) {
        let mut t = Terminal::new(TestBackend::new(W, H)).unwrap();
        t.draw(|f| {
            crate::ui::draw(f, app, &self.terms);
        })
        .unwrap();
        let cursor: Option<Value> = None;
        let buf = t.backend().buffer().clone();
        let rows: Vec<Value> = (0..H)
            .map(|y| {
                (0..W)
                    .map(|x| {
                        let c = &buf[(x, y)];
                        let m = c.modifier;
                        json!([
                            c.symbol(),
                            color(c.fg),
                            color(c.bg),
                            m.contains(Modifier::BOLD),
                            m.contains(Modifier::DIM),
                            m.contains(Modifier::ITALIC),
                            m.contains(Modifier::REVERSED),
                            m.contains(Modifier::UNDERLINED),
                        ])
                    })
                    .collect()
            })
            .collect();
        self.frames.push(json!({ "ms": ms, "rows": rows, "cursor": cursor }));
    }

    fn save(&mut self, dir: &std::path::Path, name: &str) {
        let v = json!({ "cols": W, "rows": H, "frames": std::mem::take(&mut self.frames) });
        std::fs::write(dir.join(format!("{name}.json")), v.to_string()).unwrap();
    }
}

fn key(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE), false);
    app.effects.clear();
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// The made-up world: projects with running agents and output.
fn world() -> (App, Terminals) {
    let mut projects = crate::fake::projects();
    projects[1].name = "shop".into();
    let templates = crate::agents::templates_from("/bin", |p| p.ends_with("claude") || p.ends_with("codex"));
    // Workspace folders must exist, or the sidebar flags them as missing.
    let root = std::env::temp_dir().join("deck-shots");
    for f in projects.iter().flat_map(|p| &p.folders) {
        for w in &f.workspaces {
            std::fs::create_dir_all(root.join(&w.path)).unwrap();
        }
    }
    std::env::set_current_dir(&root).unwrap();
    let mut app = App::new(projects, side_panel(), templates);
    app.commit_models = crate::config::commit_models(&crate::config::Config::default(), |b| b == "claude");
    let mut terms = Terminals::default();
    let outputs = [
        (format!("{CART}#claude"), agent_session()),
        (format!("{CART}#shell"), shell_session()),
        (format!("{CART}#cargo watch"), watch_output()),
        (format!("{AUTH}#claude"), waiting_session()),
        ("~/github/tienda/frontend#pnpm dev".to_string(), "\x1b[32m  VITE v6.2.0\x1b[0m  ready in 412 ms\r\n\r\n  ➜  Local:   http://localhost:5173/".to_string()),
        ("~/github/deck#claude".to_string(), "\x1b[2m>\x1b[0m".to_string()),
    ];
    for (id, out) in outputs {
        app.on_attached(&id);
        terms.snapshot(id, 33, 74, out.as_bytes());
    }
    app.on_agent(&format!("{CART}#claude"), AgentState::Working, None, true);
    app.on_agent(&format!("{AUTH}#claude"), AgentState::Waiting, None, true);
    app.on_agent("~/github/deck#claude", AgentState::Done, None, true);
    for t in [format!("{AUTH}#claude"), "~/github/deck#claude".to_string()] {
        if let Some(t) = app.tab_mut(&t) {
            t.unseen = true;
        }
    }
    app.select_ws(WsRef { project: 1, folder: 0, workspace: 1 });
    app.layout.side_visible = true;
    key(&mut app, KeyCode::Char('g'));
    key(&mut app, KeyCode::Tab); // focus back on the sidebar
    app.effects.clear();
    (app, terms)
}

/// The fake changes, with line counts.
fn side_panel() -> crate::side::SidePanel {
    use crate::side::{ChangeSection, apply_numstat, parse_numstat, parse_status};
    let mut status = parse_status(
        "## dev...origin/dev [ahead 3]\0M  src/routes/mod.rs\0 M Cargo.toml\0 D src/old_rl.rs\0?? src/cart/mod.rs\0?? migrations/0007_cart.sql\0",
    );
    apply_numstat(&mut status, ChangeSection::Staged, &parse_numstat("12\t3\tsrc/routes/mod.rs\0"));
    apply_numstat(&mut status, ChangeSection::Unstaged, &parse_numstat("2\t1\tCargo.toml\0" ));
    apply_numstat(&mut status, ChangeSection::Untracked, &parse_numstat(concat!("41\t0\tsrc/cart/mod.rs\0", "18\t0\tmigrations/0007_cart.sql\0")));
    let mut s = crate::side::SidePanel::default();
    let root = std::path::Path::new("/nonexistent/deck-fake");
    s.set_root(root);
    s.set_git(root, Ok(status));
    s
}

fn files() -> Vec<PathBuf> {
    ["Cargo.toml", "src/main.rs", "src/cart/mod.rs", "src/routes/cart.rs", "src/routes/mod.rs", "src/auth/session.rs", "migrations/0007_cart.sql", ".env"]
        .map(PathBuf::from)
        .to_vec()
}

#[test]
#[ignore]
fn shots() {
    let Some(dir) = std::env::var_os("DECK_SHOTS").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).unwrap();

    // Still: the main view.
    let (mut app, terms) = world();
    let mut rec = Recorder { terms, frames: vec![] };
    rec.snap(&app, 0);
    rec.save(&dir, "hero");

    // Still: the palette.
    app.open_palette(files(), vec![]);
    typ(&mut app, "shopping");
    rec.snap(&app, 0);
    rec.save(&dir, "palette");

    // Still: writing a commit in the changes panel.
    let (mut app, terms) = world();
    rec.terms = terms;
    key(&mut app, KeyCode::Char('C'));
    typ(&mut app, "feat: cart total with tax");
    rec.snap(&app, 0);
    rec.save(&dir, "commit");

    // The demo GIF.
    let (mut app, terms) = world();
    rec.terms = terms;
    rec.snap(&app, 1800);
    key(&mut app, KeyCode::Down); // fix/auth: the agent waits for you
    rec.snap(&app, 900);
    key(&mut app, KeyCode::Enter);
    rec.snap(&app, 2200);
    key(&mut app, KeyCode::Esc);
    rec.snap(&app, 500);
    key(&mut app, KeyCode::Up);
    rec.snap(&app, 700);
    key(&mut app, KeyCode::Right);
    rec.snap(&app, 600);
    key(&mut app, KeyCode::Right);
    rec.snap(&app, 1300);
    app.open_palette(files(), vec![]);
    rec.snap(&app, 400);
    for c in "shopping".chars() {
        key(&mut app, KeyCode::Char(c));
        if c != 'p' {
            rec.snap(&app, 150);
        }
    }
    rec.snap(&app, 1300);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('C'));
    rec.snap(&app, 500);
    let msg = "feat: cart total with tax";
    for (i, c) in msg.chars().enumerate() {
        key(&mut app, KeyCode::Char(c));
        if i % 3 == 2 || i + 1 == msg.len() {
            rec.snap(&app, 90);
        }
    }
    rec.snap(&app, 2500);
    rec.save(&dir, "demo");
}
