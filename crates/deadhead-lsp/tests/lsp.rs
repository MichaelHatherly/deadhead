//! The server driven through an in-process connection pair. Updates are observed through
//! the `deadhead/updated` notification the server sends after each one, never by sleeping:
//! with a zero debounce every event is one update, and with a long one nothing runs until a
//! request flushes the pending edits.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use deadhead_lsp::{Environment, LspError, path_to_uri, run};
use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Uri};
use serde_json::{Value, json};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_mins(2);

const PLAIN: &str = "function f(x)\n    x + 1\nend\n";
const EMPTY: &str = "function g()\nend\n";
const EMPTY_H: &str = "\nfunction h()\nend\n";

/// A function long and branchy enough to clear the clone floor.
const BRANCHY: &str = "function walk(xs, limit)
    total = 0
    for x in xs
        if x > limit
            total += x * 2
        elseif x < 0
            total -= x
        else
            total += 1
        end
    end
    while total > 100
        total = total ÷ 2
    end
    return total
end
";

const TODO_LUA: &str = r#"
local M = { layout = 3 }
function M.measure(t)
  local out = {}
  for n in t:nodes("comment") do
    if t:text(n):find("TODO") then out[#out + 1] = n end
  end
  return out
end
return M
"#;

struct World {
    tmp: TempDir,
}

impl World {
    fn new(files: &[(&str, &str)]) -> Self {
        let tmp = TempDir::new().unwrap();
        let world = Self { tmp };
        fs::create_dir_all(world.root().join("src")).unwrap();
        for (rel, text) in files {
            world.write(rel, text);
        }
        world
    }

    /// The canonical root, as the server spells every path.
    fn root(&self) -> PathBuf {
        dunce::canonicalize(self.tmp.path()).unwrap()
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root().join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        deadhead_testkit::write(&self.path(rel), text);
    }

    fn env(&self) -> Environment {
        Environment {
            global_config: None,
            trust_store: Some(self.path("trust.toml")),
            opt_in: None,
            cache_dir: None,
        }
    }
}

fn uri(path: &Path) -> Uri {
    path_to_uri(path)
}

struct Client {
    conn: Connection,
    server: Option<JoinHandle<Result<(), LspError>>>,
    next_id: i32,
    diagnostics: HashMap<String, Vec<Diagnostic>>,
    publishes: Vec<String>,
    messages: Vec<(i64, String)>,
}

impl Client {
    fn start(world: &World, options: &Value) -> Self {
        let (server, conn) = Connection::memory();
        let env = world.env();
        let server = std::thread::spawn(move || run(&server, &env));
        let mut client = Self {
            conn,
            server: Some(server),
            next_id: 0,
            diagnostics: HashMap::new(),
            publishes: Vec::new(),
            messages: Vec::new(),
        };
        let root = world.root();
        let init = client.request(
            "initialize",
            json!({
                "capabilities": {},
                "workspaceFolders": [{ "uri": uri(&root), "name": "w" }],
                "initializationOptions": options,
            }),
        );
        let result = init.response_result.unwrap();
        let sync = &result["capabilities"]["textDocumentSync"];
        assert_eq!(sync["change"], 1, "full text sync");
        client.notify("initialized", json!({}));
        client
    }

    fn notify(&self, method: &str, params: Value) {
        let n = Notification::new(method.to_owned(), params);
        self.conn.sender.send(n.into()).unwrap();
    }

    /// Sends a request and reads until its response, taking in every notification on
    /// the way.
    fn request(&mut self, method: &str, params: Value) -> Response {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        let req = Request::new(id.clone(), method.to_owned(), params);
        self.conn.sender.send(req.into()).unwrap();
        loop {
            match self.recv() {
                Message::Response(r) if r.id == id => return r,
                Message::Notification(n) => {
                    self.take(&n);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn recv(&self) -> Message {
        self.conn
            .receiver
            .recv_timeout(WAIT)
            .expect("the server answers in time")
    }

    /// Whether `n` was an update finishing.
    fn take(&mut self, n: &Notification) -> bool {
        match n.method.as_str() {
            "textDocument/publishDiagnostics" => {
                let uri = n.params["uri"].as_str().unwrap().to_owned();
                let ds: Vec<Diagnostic> =
                    serde_json::from_value(n.params["diagnostics"].clone()).unwrap();
                self.publishes.push(uri.clone());
                self.diagnostics.insert(uri, ds);
                false
            }
            "window/showMessage" => {
                let typ = n.params["type"].as_i64().unwrap();
                let text = n.params["message"].as_str().unwrap().to_owned();
                self.messages.push((typ, text));
                false
            }
            "deadhead/updated" => true,
            _ => false,
        }
    }

    /// Reads until the next update has finished and published.
    fn updated(&mut self) {
        loop {
            match self.recv() {
                Message::Notification(n) => {
                    if self.take(&n) {
                        return;
                    }
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    /// How many diagnostics last published for `path` carry `code`.
    fn count(&self, path: &Path, code: &str) -> usize {
        let code = Some(NumberOrString::String(code.to_owned()));
        self.on(path).iter().filter(|d| d.code == code).count()
    }

    fn on(&self, path: &Path) -> &[Diagnostic] {
        self.diagnostics
            .get(uri(path).as_str())
            .map_or(&[], Vec::as_slice)
    }

    fn open(&self, path: &Path, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": {
                "uri": uri(path), "languageId": "julia", "version": 1, "text": text,
            }}),
        );
    }

    fn change(&self, path: &Path, version: i32, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri(path), "version": version },
                "contentChanges": [{ "text": text }],
            }),
        );
    }

    /// Sends `method`, a notification whose params name the document at `path` alone.
    fn notify_document(&self, method: &str, path: &Path) {
        self.notify(method, json!({ "textDocument": { "uri": uri(path) } }));
    }

    /// Tells the server, as a client's own watcher does, that files changed on disk.
    fn watched(&self, changes: &[(&Path, u8)]) {
        let changes: Vec<Value> = changes
            .iter()
            .map(|(p, typ)| json!({ "uri": uri(p), "type": typ }))
            .collect();
        self.notify(
            "workspace/didChangeWatchedFiles",
            json!({ "changes": changes }),
        );
    }

    fn shutdown(mut self) {
        let r = self.request("shutdown", Value::Null);
        assert!(r.response_result.is_ok());
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap().unwrap();
    }
}

fn quick() -> Value {
    json!({ "debounceMs": 0, "watch": false, "cache": false })
}

#[test]
fn the_first_update_publishes_every_file_with_findings() {
    let world = World::new(&[("src/a.jl", PLAIN), ("src/b.jl", EMPTY)]);
    let mut client = Client::start(&world, &quick());
    client.updated();
    let b = world.path("src/b.jl");
    assert_eq!(client.count(&b, "empty_body"), 1);
    let d = client
        .on(&b)
        .iter()
        .find(|d| d.message.contains("empty_body"))
        .unwrap();
    assert_eq!(d.severity, Some(DiagnosticSeverity::ERROR));
    assert_eq!(d.range.start.line, 0);
    assert_eq!(d.source.as_deref(), Some("deadhead"));
    assert_eq!(client.count(&world.path("src/a.jl"), "empty_body"), 0);
    client.shutdown();
}

// The buffer drives analysis while it is open: an unsaved edit adds and then removes a
// finding, the file on disk unchanged throughout, and closing it falls back to the disk.
#[test]
fn an_open_buffer_is_analysed_in_place_of_the_file() {
    let world = World::new(&[("src/a.jl", PLAIN), ("src/b.jl", EMPTY)]);
    let a = world.path("src/a.jl");
    let mut client = Client::start(&world, &quick());
    client.updated();

    client.open(&a, PLAIN);
    client.updated();
    assert_eq!(client.count(&a, "empty_body"), 0);

    client.change(&a, 2, &(PLAIN.to_owned() + EMPTY_H));
    client.updated();
    assert_eq!(client.count(&a, "empty_body"), 1);
    let d = client
        .on(&a)
        .iter()
        .find(|d| d.message.contains("empty_body"))
        .unwrap();
    assert_eq!(d.range.start.line, 4);
    assert_eq!(fs::read_to_string(&a).unwrap(), PLAIN);

    client.change(&a, 3, PLAIN);
    client.updated();
    assert_eq!(
        client.count(&a, "empty_body"),
        0,
        "cleared when the finding goes"
    );

    client.change(&a, 4, &(PLAIN.to_owned() + EMPTY_H));
    client.updated();
    world.write("src/a.jl", &(PLAIN.to_owned() + EMPTY_H));
    client.notify_document("textDocument/didSave", &a);
    client.updated();
    assert_eq!(client.count(&a, "empty_body"), 1);

    world.write("src/a.jl", PLAIN);
    client.notify_document("textDocument/didClose", &a);
    client.updated();
    assert_eq!(
        client.count(&a, "empty_body"),
        0,
        "the disk again once closed"
    );
    client.shutdown();
}

// A file created on disk is analysed and one deleted has its diagnostics cleared; a copy in
// a new file moves findings onto the file it copied, which the event never named.
#[test]
fn files_created_and_deleted_on_disk_publish_and_clear() {
    let world = World::new(&[("src/a.jl", BRANCHY), ("src/b.jl", EMPTY)]);
    let (a, b, c) = (
        world.path("src/a.jl"),
        world.path("src/b.jl"),
        world.path("src/c.jl"),
    );
    let mut client = Client::start(&world, &quick());
    client.updated();
    assert_eq!(client.count(&a, "duplicate"), 0);

    world.write("src/c.jl", BRANCHY);
    client.watched(&[(&c, 1)]);
    client.updated();
    assert_eq!(client.count(&c, "duplicate"), 1);
    assert_eq!(client.count(&a, "duplicate"), 1, "{:?}", client.on(&a));
    let dup = client
        .on(&a)
        .iter()
        .find(|d| d.code == Some(NumberOrString::String("duplicate".into())))
        .unwrap();
    let related = dup.related_information.as_ref().unwrap();
    assert_eq!(related[0].location.uri, uri(&c));

    fs::remove_file(&b).unwrap();
    client.watched(&[(&b, 3)]);
    client.publishes.clear();
    client.updated();
    assert_eq!(client.on(&b), []);
    assert!(client.publishes.contains(&uri(&b).as_str().to_owned()));
    assert!(
        !client.publishes.contains(&uri(&c).as_str().to_owned()),
        "a file whose diagnostics did not change is not published again"
    );
    client.shutdown();
}

/// A function `depth` blocks deep, each opened by `opener`, so two of them with different
/// openers share no block a clone pass could pair.
fn nested(name: &str, opener: &str, depth: usize) -> String {
    let indent = |d: usize| "    ".repeat(d + 1);
    let mut text = format!("function {name}(x)\n");
    for d in 0..depth {
        let _ = writeln!(text, "{}{opener} x > {d}", indent(d));
    }
    let _ = writeln!(text, "{}return 1", indent(depth));
    for d in (0..depth).rev() {
        let _ = writeln!(text, "{}end", indent(d));
    }
    text + "    return 0\nend\n"
}

// An edit that moves every rank in the corpus leaves a file nobody touched alone: its
// band-fired finding reads the same, so it is not published again for a client to report
// as new.
#[test]
fn a_rank_moved_by_another_file_does_not_republish_an_untouched_one() {
    let world = World::new(&[("src/a.jl", &nested("deep", "if", 4)), ("src/b.jl", PLAIN)]);
    let (a, b) = (world.path("src/a.jl"), world.path("src/b.jl"));
    let mut client = Client::start(&world, &quick());
    client.updated();
    assert_eq!(client.count(&a, "nesting_depth"), 1, "{:?}", client.on(&a));

    client.publishes.clear();
    world.write("src/b.jl", &nested("deeper", "while", 5));
    client.watched(&[(&b, 2)]);
    client.updated();
    assert_eq!(client.count(&b, "nesting_depth"), 1, "{:?}", client.on(&b));
    assert!(
        !client.publishes.contains(&uri(&a).as_str().to_owned()),
        "{:?}",
        client.on(&a)
    );
    client.shutdown();
}

#[test]
fn a_config_edit_reconfigures_the_scan() {
    let world = World::new(&[("src/a.jl", PLAIN), ("src/b.jl", EMPTY)]);
    let b = world.path("src/b.jl");
    let mut client = Client::start(&world, &quick());
    client.updated();
    assert_eq!(client.count(&b, "empty_body"), 1);

    world.write(".deadhead.toml", "[rules]\nempty_body = false\n");
    client.watched(&[(&world.path(".deadhead.toml"), 1)]);
    client.updated();
    assert_eq!(client.count(&b, "empty_body"), 0);
    client.shutdown();
}

/// `name`, a function of eight lines in a TypeScript file.
fn eight_lines(name: &str) -> String {
    format!(
        "export function {name}(a: number, b: number) {{\n  const c = a + b;\n  const d = c * 2;\n  \
         const e = d - a;\n  const f = e + b;\n  const g = f * c;\n  return g;\n}}\n"
    )
}

// The engine knows the dialect each file parsed as, so a `.tsx` unit's message states the
// limit its `[bands.tsx]` table sets and a `.ts` unit's the corpus-wide one.
#[test]
fn a_message_states_the_limit_of_its_files_dialect() {
    let world = World::new(&[
        ("src/logic.ts", &eight_lines("logic")),
        ("src/panel.tsx", &eight_lines("Panel")),
        (
            ".deadhead.toml",
            "[bands]\nfunction_length = [2, 4]\n[bands.tsx]\nfunction_length = [3, 6]\n",
        ),
    ]);
    let mut client = Client::start(&world, &quick());
    client.updated();
    let message = |rel: &str| {
        let path = world.path(rel);
        let on = client.on(&path);
        let d = on.iter().find(|d| d.message.contains("function_length"));
        d.map(|d| d.message.clone())
    };
    assert_eq!(
        [message("src/logic.ts"), message("src/panel.tsx")],
        [
            Some("logic: function_length 8 (high ≥ 4)".to_owned()),
            Some("Panel: function_length 8 (high ≥ 6)".to_owned()),
        ]
    );
    client.shutdown();
}

// An untrusted repository script is skipped, and the user is told twice over: a message,
// once, and a diagnostic on the config line declaring it, each naming the trust command
// once. Trusting it reloads the policy.
#[test]
fn an_untrusted_script_is_reported_until_the_store_trusts_it() {
    let world = World::new(&[("src/a.jl", "# TODO: tidy\nx = 1\n")]);
    world.write("lint/todo.lua", TODO_LUA);
    let config = "[bands]\n\n[scripts.todo_left]\nscript = \"lint/todo.lua\"\n";
    world.write(".deadhead.toml", config);
    let toml = world.path(".deadhead.toml");
    let mut client = Client::start(&world, &quick());
    client.updated();
    let warned: Vec<_> = client.messages.iter().filter(|(t, _)| *t == 2).collect();
    assert_eq!(warned.len(), 1, "{:?}", client.messages);
    assert!(warned[0].1.contains("todo_left"), "{}", warned[0].1);
    assert_eq!(
        warned[0].1.matches("deadhead trust").count(),
        1,
        "{}",
        warned[0].1
    );
    let on_config = client.on(&toml);
    assert_eq!(on_config.len(), 1);
    assert_eq!(on_config[0].range.start.line, 3);
    let hint = &on_config[0].message;
    assert_eq!(hint.matches("deadhead trust").count(), 1, "{hint}");
    assert_eq!(client.count(&world.path("src/a.jl"), "todo_left"), 0);

    client.watched(&[(&world.path("src/a.jl"), 2)]);
    client.updated();
    assert_eq!(client.messages.len(), 1, "told once, not every update");

    let mut store = deadhead_lua::TrustStore::load(&world.path("trust.toml")).unwrap();
    let loaded = deadhead_core::discover_config(
        &[world.path("src")],
        &deadhead_core::ConfigSources {
            global: None,
            toplevel: Some(world.root()),
            explicit: None,
        },
    )
    .unwrap();
    store.trust(loaded.config.scripts()).unwrap();
    store.save(&world.path("trust.toml")).unwrap();
    client.watched(&[(&world.path("trust.toml"), 2)]);
    client.updated();
    assert_eq!(client.on(&toml), []);
    assert_eq!(client.count(&world.path("src/a.jl"), "todo_left"), 1);
    client.shutdown();
}

// With a long debounce nothing runs on its own; a request flushes the pending edits into
// one update, the last text winning, before it is answered.
#[test]
fn a_graph_request_flushes_pending_edits_into_one_update() {
    let world = World::new(&[("src/a.jl", PLAIN), ("src/b.jl", EMPTY)]);
    let a = world.path("src/a.jl");
    let mut client = Client::start(
        &world,
        &json!({ "debounceMs": 600_000, "watch": false, "cache": false }),
    );
    client.updated();
    client.open(&a, PLAIN);
    for n in 2..6_u8 {
        let text = PLAIN.to_owned() + &EMPTY_H.repeat(usize::from(n));
        client.change(&a, i32::from(n), &text);
    }
    client.next_id += 1;
    let id = RequestId::from(client.next_id);
    let params = json!({ "view": "coupling", "granularity": "unit", "focus": "all" });
    let req = Request::new(id.clone(), "deadhead/graph".to_owned(), params);
    client.conn.sender.send(req.into()).unwrap();
    let mut updates = 0;
    let response = loop {
        match client.recv() {
            Message::Response(r) if r.id == id => break r,
            Message::Notification(n) => updates += usize::from(client.take(&n)),
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(updates, 1);
    assert_eq!(client.count(&a, "empty_body"), 5);
    let text = response.response_result.unwrap();
    let text = text.as_str().unwrap();
    assert!(text.starts_with("flowchart"), "{text}");
    assert!(
        text.contains("[\"h"),
        "the drawing reads the buffer: {text}"
    );

    let bad = client.request("deadhead/graph", json!({ "view": "nonsense" }));
    assert!(bad.response_result.is_err());
    let change = client.request("deadhead/graph", json!({ "view": "change" }));
    assert!(
        change.response_result.is_err(),
        "the change view needs a base"
    );
    client.shutdown();
}

// The server's own watcher, the one path that cannot avoid waiting: the test reads
// notifications until the created file's diagnostic arrives or the wait runs out.
#[test]
fn the_watcher_sees_a_file_written_on_disk() {
    let world = World::new(&[("src/a.jl", PLAIN)]);
    let mut client = Client::start(&world, &json!({ "debounceMs": 50, "cache": false }));
    client.updated();
    let b = world.path("src/b.jl");
    world.write("src/b.jl", EMPTY);
    while client.count(&b, "empty_body") == 0 {
        client.updated();
    }
    client.shutdown();
}
