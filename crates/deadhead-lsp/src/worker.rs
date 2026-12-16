//! The analysis thread: an engine per workspace folder, fed batches of edits, publishing
//! what changed and answering diagram requests over what the engines hold.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender};
use deadhead_core::{
    AnalyzeRequest, ConfigChoice, ConfigSources, DigestCache, Focus, Granularity, GraphKind,
    GraphViewError, Repository,
};
use deadhead_engine::{Diagram, Engine, Environment, TrustHost};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lua::{Trust, TrustStore};
use lsp_server::{ErrorCode, Message, Notification, RequestId, Response};
use lsp_types::Uri;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::diagnostics::{FileDiagnostics, Scan, Shown, add_findings, add_warnings, settle};
use crate::message::Limits;
use crate::server::{Batch, Options, show};
use crate::uri::{path_to_uri, uri_to_path};

pub enum Job {
    Update(Batch),
    Graph { id: RequestId, params: Value },
}

/// One workspace folder: its root, the repo config its script warnings sit on, and its
/// engine with the last error it reported.
struct Space<'a> {
    root: PathBuf,
    config: PathBuf,
    engine: Engine<'a, Registry>,
    error: Option<String>,
}

/// What the client has been sent: the diagnostics per file, and the skipped scripts it was
/// told about, so a file or a script is sent again only when it changes.
#[derive(Default)]
struct Sent {
    diagnostics: FileDiagnostics,
    skipped: BTreeSet<String>,
    stores: usize,
}

/// What the analysis thread starts with: the workspace folders, the environment and the
/// client's options.
pub struct Setup {
    pub roots: Vec<PathBuf>,
    pub env: Environment,
    pub options: Options,
}

pub fn run(setup: &Setup, jobs: &Receiver<Job>, out: &Sender<Message>) {
    let Setup {
        roots,
        env,
        options,
    } = setup;
    let host = TrustHost::new(load_trust(env, out));
    let cache = if options.cache.unwrap_or(true) {
        env.digest_cache()
    } else {
        None
    };
    let repos: Vec<Option<GitRepository>> = roots
        .iter()
        .map(|r| GitRepository::discover(r).ok())
        .collect();
    let opening = Opening {
        env,
        host: &host,
        threads: options.threads,
        cache: cache.as_ref(),
    };
    let mut analysis = Analysis {
        spaces: opening.spaces(roots, &repos, out),
        sent: Sent::default(),
        shown: options.shown(),
        cache: cache.as_ref(),
        out,
    };
    while let Ok(first) = jobs.recv() {
        let (batch, graphs) = drain(first, jobs);
        if let Some(batch) = batch {
            if batch.trust {
                analysis.reload_trust(&host, env);
            }
            analysis.update(&batch);
        }
        for (id, params) in graphs {
            let _ = out.send(graph(&analysis.spaces, id, params).into());
        }
    }
}

/// What every workspace folder's engine is opened with.
struct Opening<'a> {
    env: &'a Environment,
    host: &'a TrustHost,
    threads: Option<usize>,
    cache: Option<&'a DigestCache>,
}

impl<'a> Opening<'a> {
    /// An engine per root, in root order; a root whose engine fails to open is reported
    /// and left out.
    fn spaces(
        &self,
        roots: &'a [PathBuf],
        repos: &'a [Option<GitRepository>],
        out: &Sender<Message>,
    ) -> Vec<Space<'a>> {
        let mut spaces = Vec::new();
        for (root, repo) in roots.iter().zip(repos) {
            let toplevel = repo.as_ref().map(|r| r.toplevel().to_owned());
            let request = AnalyzeRequest {
                config: ConfigChoice::Discover(ConfigSources {
                    global: self.env.global_config.clone(),
                    toplevel: toplevel.clone(),
                    explicit: None,
                }),
                repository: repo.as_ref().map(|r| r as &dyn Repository),
                scripts: Some(self.host),
                threads: self.threads,
                digest_cache: self.cache,
                ..AnalyzeRequest::new(vec![root.clone()])
            };
            match Engine::new(request, Registry::new()) {
                Ok(engine) => spaces.push(Space {
                    config: toplevel.as_ref().unwrap_or(root).join(".deadhead.toml"),
                    root: root.clone(),
                    engine,
                    error: None,
                }),
                Err(e) => show(out, 1, &format!("deadhead: {}: {e}", root.display())),
            }
        }
        spaces
    }
}

/// `first` and every job already queued behind it: the updates merged into one batch, the
/// graph requests in arrival order.
fn drain(first: Job, jobs: &Receiver<Job>) -> (Option<Batch>, Vec<(RequestId, Value)>) {
    let mut batch: Option<Batch> = None;
    let mut graphs = Vec::new();
    for job in std::iter::once(first).chain(jobs.try_iter()) {
        match job {
            Job::Update(b) => batch.get_or_insert_with(Batch::default).merge(b),
            Job::Graph { id, params } => graphs.push((id, params)),
        }
    }
    (batch, graphs)
}

/// The trust policy the environment names; on a store that cannot be read, the user is
/// told and no repository script runs.
fn load_trust(env: &Environment, out: &Sender<Message>) -> Trust {
    env.trust().unwrap_or_else(|e| {
        show(out, 1, &format!("deadhead: {e}"));
        env.trust_with(TrustStore::default())
    })
}

/// The analysis thread between jobs: every folder's engine, what the client has been sent,
/// and what it is sent next.
struct Analysis<'a> {
    spaces: Vec<Space<'a>>,
    sent: Sent,
    shown: Shown,
    cache: Option<&'a DigestCache>,
    out: &'a Sender<Message>,
}

impl<'a> Analysis<'a> {
    /// Reloads the trust policy into `host` and hands it to every engine again.
    fn reload_trust(&mut self, host: &'a TrustHost, env: &Environment) {
        host.reload(load_trust(env, self.out));
        for space in &mut self.spaces {
            space.engine.set_scripts(Some(host));
        }
    }

    fn update(&mut self, batch: &Batch) {
        let start = Instant::now();
        for space in &mut self.spaces {
            space.apply(batch, self.out);
        }
        if let Some(cache) = self.cache {
            let _ = cache.take_notes();
            let _ = cache.publish();
            let stores = cache.stats().stores;
            if stores > self.sent.stores {
                let _ = cache.evict();
            }
            self.sent.stores = stores;
        }
        let (next, skipped) = diagnose(&self.spaces, self.shown);
        publish(&self.sent.diagnostics, &next, self.out);
        self.sent.diagnostics = next;
        for s in skipped.difference(&self.sent.skipped) {
            let message =
                format!("deadhead: {s}. The server reloads trust when the store changes.");
            show(self.out, 2, &message);
        }
        self.sent.skipped = skipped;
        let stats = self.spaces.iter().map(|s| s.engine.stats());
        let (scans, digests) = stats.fold((0, 0), |(s, d), st| (s + st.scans, d + st.digests));
        let millis = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let n = Notification::new(
            "deadhead/updated".to_owned(),
            json!({ "millis": millis, "scans": scans, "digests": digests }),
        );
        let _ = self.out.send(n.into());
    }
}

impl Space<'_> {
    /// Feeds the engine the batch's overlays and changed paths under this folder's root,
    /// telling the user about an error only when it differs from the last one.
    fn apply(&mut self, batch: &Batch, out: &Sender<Message>) {
        for (path, text) in &batch.overlays {
            if path.starts_with(&self.root) {
                self.engine.set_overlay(path.clone(), text.clone());
            }
        }
        let changed: Vec<PathBuf> = batch
            .changed
            .iter()
            .filter(|p| p.starts_with(&self.root))
            .cloned()
            .collect();
        match self.engine.update(&changed) {
            Ok(_) => self.error = None,
            Err(e) => {
                let text = format!("deadhead: {e}");
                if self.error.as_ref() != Some(&text) {
                    show(out, 1, &text);
                }
                self.error = Some(text);
            }
        }
    }
}

/// Every folder's diagnostics, settled, and the names of the scripts its scans skipped.
fn diagnose(spaces: &[Space<'_>], shown: Shown) -> (FileDiagnostics, BTreeSet<String>) {
    let mut next = FileDiagnostics::new();
    let read = |p: &Path| fs::read_to_string(p).ok();
    let mut skipped = BTreeSet::new();
    for space in spaces {
        let analysis = space.engine.analysis();
        let source = |p: &Path| space.engine.source(p);
        let config = space.engine.config().cloned().unwrap_or_default();
        let scan = Scan {
            root: &space.root,
            limits: Limits {
                config: &config,
                files: &space.engine,
            },
            source: &source,
        };
        add_findings(&analysis.findings, &scan, shown, &mut next);
        add_warnings(&analysis.warnings, &space.config, &read, &mut next);
        let names = analysis.findings.skipped_scripts().iter();
        skipped.extend(names.map(ToString::to_string));
    }
    settle(&mut next);
    (next, skipped)
}

/// Publishes each file whose diagnostics differ from `before`, an empty list for a file
/// that had some and has none now.
fn publish(before: &FileDiagnostics, next: &FileDiagnostics, out: &Sender<Message>) {
    let gone = before.keys().filter(|p| !next.contains_key(*p));
    let empty = Vec::new();
    let changed = next
        .iter()
        .filter(|(p, ds)| before.get(*p) != Some(ds))
        .chain(gone.map(|p| (p, &empty)));
    for (path, diagnostics) in changed {
        let n = Notification::new(
            "textDocument/publishDiagnostics".to_owned(),
            json!({ "uri": path_to_uri(path), "diagnostics": diagnostics }),
        );
        let _ = out.send(n.into());
    }
}

/// `deadhead/graph` parameters, named and defaulted as `deadhead graph`'s flags are.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GraphParams {
    view: String,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    granularity: Option<String>,
    #[serde(default)]
    focus: FocusParam,
    #[serde(default = "one")]
    context: usize,
    /// The workspace folder to draw, the first by default.
    #[serde(default)]
    root: Option<Uri>,
}

// deadhead-ignore: unreferenced -- serde names it in a string attribute
fn one() -> usize {
    1
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FocusParam {
    #[default]
    Auto,
    All,
    Findings,
}

fn graph(spaces: &[Space<'_>], id: RequestId, params: Value) -> Response {
    let invalid =
        |id, message: String| Response::new_err(id, ErrorCode::InvalidParams as i32, message);
    let params: GraphParams = match serde_json::from_value(params) {
        Ok(p) => p,
        Err(e) => return invalid(id, format!("deadhead/graph: {e}")),
    };
    let root = params.root.as_ref().and_then(uri_to_path);
    let diagram = match diagram(params) {
        Ok(d) => d,
        Err(e) => return invalid(id, e.to_string()),
    };
    let space = match &root {
        Some(root) => spaces.iter().find(|s| root.starts_with(&s.root)),
        None => spaces.first(),
    };
    let Some(space) = space else {
        return invalid(id, "no workspace folder to draw".to_owned());
    };
    match space.engine.mermaid(&diagram, None) {
        Ok(text) => Response::new_ok(id, text),
        Err(e) => Response::new_err(id, ErrorCode::RequestFailed as i32, e.to_string()),
    }
}

/// The diagram the parameters ask for, or why their view, base or granularity names none.
fn diagram(params: GraphParams) -> Result<Diagram, GraphViewError> {
    let kind = GraphKind::from_view(&params.view, params.base)?;
    let granularity = params
        .granularity
        .as_deref()
        .map_or(Ok(Granularity::File), Granularity::from_name)?;
    let focus = match params.focus {
        FocusParam::Auto => Focus::Auto,
        FocusParam::All => Focus::All,
        FocusParam::Findings => Focus::Findings,
    };
    Ok(Diagram {
        kind,
        granularity,
        focus,
        context: params.context,
    })
}
