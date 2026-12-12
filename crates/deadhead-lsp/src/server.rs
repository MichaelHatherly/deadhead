//! The main loop: initialize, then client messages and watcher events gathered into
//! batches for the analysis thread.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, never, select, unbounded};
use deadhead_engine::Environment;
use lsp_server::{Connection, ErrorCode, Message, Notification, ProtocolError, Request, Response};
use lsp_types::{
    DidChangeTextDocumentParams, DidChangeWatchedFilesParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, InitializeParams, Uri,
};
use serde::Deserialize;
use serde_json::json;

use crate::debounce::Debounce;
use crate::diagnostics::Shown;
use crate::uri::uri_to_path;
use crate::worker::{self, Job};

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LspError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("bad initialize params: {0}")]
    Params(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("the analysis thread panicked")]
    Worker,
}

/// The client's `initializationOptions`, every one optional.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    /// Quiet time after the last edit before an update runs, 300 ms by default.
    pub debounce_ms: Option<u64>,
    /// Whether the server watches the workspace itself, on by default. A client that sends
    /// `workspace/didChangeWatchedFiles` for every file may turn it off.
    pub watch: Option<bool>,
    /// Whether scans read and write the on-disk digest cache, on by default.
    pub cache: Option<bool>,
    /// Analysis threads, one per core by default.
    pub threads: Option<usize>,
    /// Whether findings fired by their corpus percentile alone are published, off by
    /// default.
    pub percentile_only: Option<bool>,
    /// Whether findings a `deadhead-ignore` directive accepted are published, at hint
    /// severity, off by default.
    pub suppressed: Option<bool>,
}

impl Options {
    pub fn shown(&self) -> Shown {
        Shown {
            percentile_only: self.percentile_only.unwrap_or(false),
            suppressed: self.suppressed.unwrap_or(false),
        }
    }
}

const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(300);

/// Edits gathered for one update: paths changed on disk, unsaved text set (`Some`) or
/// dropped (`None`) per path, and whether the trust store changed.
#[derive(Debug, Default)]
pub struct Batch {
    pub changed: BTreeSet<PathBuf>,
    pub overlays: BTreeMap<PathBuf, Option<Arc<[u8]>>>,
    pub trust: bool,
}

impl Batch {
    pub fn merge(&mut self, newer: Batch) {
        self.changed.extend(newer.changed);
        self.overlays.extend(newer.overlays);
        self.trust |= newer.trust;
    }

    fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.overlays.is_empty() && !self.trust
    }
}

/// Serves over stdin and stdout until the client exits.
pub fn serve_stdio(env: &Environment) -> Result<(), LspError> {
    let (connection, io) = Connection::stdio();
    run(&connection, env)?;
    // The writer thread stops once every sender is gone.
    drop(connection);
    io.join()?;
    Ok(())
}

/// Serves `connection` until the client exits: answers initialize, runs a first update over
/// every workspace folder, then analyses each batch of edits.
pub fn run(connection: &Connection, env: &Environment) -> Result<(), LspError> {
    let (id, params) = connection.initialize_start()?;
    let params: InitializeParams = serde_json::from_value(params)?;
    let options: Options = match &params.initialization_options {
        Some(value) if !value.is_null() => serde_json::from_value(value.clone())?,
        _ => Options::default(),
    };
    let roots = workspace_roots(&params);
    let capabilities = json!({
        "capabilities": {
            "textDocumentSync": { "openClose": true, "change": 1, "save": { "includeText": false } },
        },
        "serverInfo": { "name": "deadhead", "version": env!("CARGO_PKG_VERSION") },
    });
    connection.initialize_finish(id, capabilities)?;

    let (jobs, queue) = unbounded();
    let setup = worker::Setup {
        roots: roots.clone(),
        env: env.clone(),
        options: options.clone(),
    };
    let worker = spawn_worker(setup, queue, connection.sender.clone())?;
    // Watching starts before the first update, so no edit made during it is missed.
    let (events, watched) = unbounded();
    let _watcher = if options.watch.unwrap_or(true) {
        watch(&roots, env, events, &connection.sender)
    } else {
        None
    };
    let _ = jobs.send(Job::Update(Batch::default()));
    let delay = options
        .debounce_ms
        .map_or(DEFAULT_DEBOUNCE, Duration::from_millis);
    let mut main = Main {
        connection,
        jobs: &jobs,
        trust_store: env.trust_store.as_deref(),
        pending: Batch::default(),
        debounce: Debounce::new(delay),
    };
    let result = main.serve(&watched);
    drop(jobs);
    worker.join().map_err(|_| LspError::Worker)?;
    result
}

/// Starts the analysis thread, taking jobs from `queue` and sending to `out`.
fn spawn_worker(
    setup: worker::Setup,
    queue: Receiver<Job>,
    out: Sender<Message>,
) -> std::io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("deadhead-analysis".to_owned())
        .spawn(move || worker::run(&setup, &queue, &out))
}

/// A watcher sending `events` for the roots, the trust store and the user-global config, or
/// `None` after telling the user it could not start.
fn watch(
    roots: &[PathBuf],
    env: &Environment,
    events: Sender<Vec<PathBuf>>,
    out: &Sender<Message>,
) -> Option<notify::RecommendedWatcher> {
    let files: Vec<PathBuf> = [&env.trust_store, &env.global_config]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    match crate::watch::start(roots, &files, events) {
        Ok(w) => Some(w),
        Err(e) => {
            show(out, 2, &format!("deadhead: not watching files: {e}"));
            None
        }
    }
}

struct Main<'a> {
    connection: &'a Connection,
    jobs: &'a Sender<Job>,
    trust_store: Option<&'a Path>,
    pending: Batch,
    debounce: Debounce,
}

impl Main<'_> {
    fn serve(&mut self, watched: &Receiver<Vec<PathBuf>>) -> Result<(), LspError> {
        loop {
            let timer = self
                .debounce
                .deadline()
                .map_or_else(never, crossbeam_channel::at);
            select! {
                recv(self.connection.receiver) -> msg => match msg {
                    Err(_) => return Ok(()),
                    Ok(Message::Request(req)) => {
                        if self.connection.handle_shutdown(&req)? {
                            return Ok(());
                        }
                        self.request(req);
                    }
                    Ok(Message::Notification(n)) if n.method == "exit" => return Ok(()),
                    Ok(Message::Notification(n)) => self.notification(n),
                    Ok(Message::Response(_)) => {}
                },
                recv(watched) -> paths => {
                    if let Ok(paths) = paths {
                        self.changed(paths);
                    }
                }
                recv(timer) -> _ => {}
            }
            if self.debounce.take_due(Instant::now()) {
                self.dispatch();
            }
        }
    }

    fn dispatch(&mut self) {
        if !self.pending.is_empty() {
            let _ = self
                .jobs
                .send(Job::Update(std::mem::take(&mut self.pending)));
        }
    }

    fn request(&mut self, req: Request) {
        if req.method == "deadhead/graph" {
            // A diagram must see every edit made before it was asked for.
            self.debounce.flush();
            self.dispatch();
            let _ = self.jobs.send(Job::Graph {
                id: req.id,
                params: req.params,
            });
            return;
        }
        let reply = Response::new_err(
            req.id,
            ErrorCode::MethodNotFound as i32,
            format!("deadhead does not handle {}", req.method),
        );
        let _ = self.connection.sender.send(reply.into());
    }

    fn notification(&mut self, n: Notification) {
        match n.method.as_str() {
            "textDocument/didOpen" => self.did_open(n),
            "textDocument/didChange" => self.did_change(n),
            "textDocument/didClose" => self.did_close(n),
            "textDocument/didSave" => self.did_save(n),
            "workspace/didChangeWatchedFiles" => self.did_change_watched_files(n),
            _ => {}
        }
    }

    fn did_open(&mut self, n: Notification) {
        if let Ok(p) = n.extract::<DidOpenTextDocumentParams>("textDocument/didOpen") {
            let text = Arc::from(p.text_document.text.into_bytes());
            self.overlay(&p.text_document.uri, Some(text));
        }
    }

    fn did_change(&mut self, n: Notification) {
        if let Ok(mut p) = n.extract::<DidChangeTextDocumentParams>("textDocument/didChange")
            && let Some(change) = p.content_changes.pop()
        {
            let text = Arc::from(change.text.into_bytes());
            self.overlay(&p.text_document.uri, Some(text));
        }
    }

    fn did_close(&mut self, n: Notification) {
        if let Ok(p) = n.extract::<DidCloseTextDocumentParams>("textDocument/didClose") {
            self.overlay(&p.text_document.uri, None);
        }
    }

    fn did_save(&mut self, n: Notification) {
        if let Ok(p) = n.extract::<DidSaveTextDocumentParams>("textDocument/didSave") {
            self.changed(uri_to_path(&p.text_document.uri).into_iter().collect());
        }
    }

    fn did_change_watched_files(&mut self, n: Notification) {
        if let Ok(p) = n.extract::<DidChangeWatchedFilesParams>("workspace/didChangeWatchedFiles") {
            let paths = p.changes.iter().filter_map(|c| uri_to_path(&c.uri));
            self.changed(paths.collect());
        }
    }

    fn overlay(&mut self, uri: &Uri, text: Option<Arc<[u8]>>) {
        if let Some(path) = uri_to_path(uri) {
            self.pending.overlays.insert(canonical(&path), text);
            self.debounce.touch(Instant::now());
        }
    }

    fn changed(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let path = canonical(&path);
            if self.trust_store.is_some_and(|t| canonical(t) == path) {
                self.pending.trust = true;
            } else {
                self.pending.changed.insert(path);
            }
        }
        self.debounce.touch(Instant::now());
    }
}

/// The workspace folders, else the deprecated root URI, each spelled canonically as the
/// scan collects paths under it.
fn workspace_roots(params: &InitializeParams) -> Vec<PathBuf> {
    #[allow(deprecated)]
    let roots: Vec<PathBuf> = match (&params.workspace_folders, &params.root_uri) {
        (Some(folders), _) if !folders.is_empty() => {
            folders.iter().filter_map(|f| uri_to_path(&f.uri)).collect()
        }
        (_, Some(uri)) => uri_to_path(uri).into_iter().collect(),
        _ => Vec::new(),
    };
    roots.iter().map(|r| canonical(r)).collect()
}

/// `path` with its links and `..` resolved, or for a path that no longer exists its parent
/// resolved, so a client's spelling and a watcher's meet the scan's.
fn canonical(path: &Path) -> PathBuf {
    if let Ok(p) = dunce::canonicalize(path) {
        return p;
    }
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => {
            dunce::canonicalize(dir).map_or_else(|_| path.to_owned(), |d| d.join(name))
        }
        _ => path.to_owned(),
    }
}

/// Sends `window/showMessage` of LSP message type `typ` (1 error, 2 warning, 3 info).
pub fn show(out: &Sender<Message>, typ: u8, message: &str) {
    let n = Notification::new(
        "window/showMessage".to_owned(),
        json!({ "type": typ, "message": message }),
    );
    let _ = out.send(n.into());
}
