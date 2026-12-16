//! One engine over one root, owned by an analysis thread of its own because it borrows the
//! script host, the repository and the digest cache, all created there. A frontend that
//! answers from other threads, the MCP server, hands it work as a [`Job`] and reads the
//! reply from a channel. What it asks of it, which findings sit under some
//! paths, which finding an identifier names and which graph to draw, lives here.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use deadhead_core::{
    Analysis, AnalyzeError, AnalyzeRequest, BandPair, Config, ConfigChoice, ConfigSources,
    CorpusWalk, DEFAULT_CUT, DigestCache, Finding, Findings, Focus, GrammarSource, Granularity,
    GraphKind, IgnoreSet, IgnoredPaths, LeftOut, Location, MIN_PASS_READINGS, MIN_RANK_SAMPLES,
    Repository, ScriptStage, SkippedFile, SourceLimits, Withheld, cognitive_complexity_lines,
    deepest_nesting_line, directive_example, left_out, metric_doc, rank_floor, relative_slashed,
    resolve_profiles,
};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lua::{Trust, TrustStore};
use serde::Serialize;

use crate::{Diagram, Engine, Environment, TrustHost};

/// Work for the analysis thread, run against its [`Space`].
pub type Job = Box<dyn for<'a> FnOnce(&mut Space<'a>) + Send>;

/// The root and the engine over it, with the trust policy it scans under.
pub struct Space<'a> {
    pub root: PathBuf,
    pub engine: Engine<'a, Registry>,
    pub registry: Registry,
    env: &'a Environment,
    host: &'a TrustHost,
    cache: Option<&'a DigestCache>,
    /// The trust store's bytes when the policy was last loaded, so a `deadhead trust` run
    /// while the engine is kept takes effect on the next update.
    store: Option<Vec<u8>>,
    /// Digests written to the cache so far, so the cache is trimmed only after a write.
    stores: usize,
    /// Why the trust store could not be read, which leaves no repository script running.
    pub trust_error: Option<String>,
}

/// The findings an identifier names, with what their metric measures, the `(warn, high)`
/// limits the resolved config judges it against, why a reading of theirs carries no
/// percentile, when one does not, a `deadhead-ignore` directive accepting them, written in
/// the file's line comment, and for a metric with a line reading, where in each unit it
/// comes from.
#[derive(Clone, Debug, Serialize)]
pub struct Explained {
    pub metric: String,
    pub description: Option<String>,
    pub limits: Option<BandPair>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unranked: Option<Unranked>,
    pub directive: String,
    pub findings: Vec<Finding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
}

/// Where inside one unit its `nesting_depth` or `cognitive_complexity` reading comes from,
/// read from the scan's digest when `explain` asks, by the walk the metric itself runs.
#[derive(Clone, Debug, Serialize)]
pub struct Evidence {
    pub unit: String,
    /// The unit's first line, the line its finding reports.
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deepest: Option<Deepest>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub costliest: Vec<LineCost>,
}

/// The line of the innermost construct where a unit's nesting peaks, and that depth.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Deepest {
    pub line: usize,
    pub depth: usize,
}

/// One line's share of a cognitive complexity reading.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct LineCost {
    pub line: usize,
    pub cost: usize,
}

/// Why a scalar reading carries no percentile, as the scan recorded it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Unranked {
    /// `low` of the `readings` of the metric in `language` are 0 or 1, so a reading of 1
    /// already ranks at or above `cut`, and a rank would fire on every unit holding one.
    /// `language` is `None` for a corpus pass, which ranks every language together.
    Tied {
        #[serde(skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        readings: usize,
        low: usize,
        cut: f64,
    },
    /// `firing` of the `readings` of the metric in `language` rank at or above `cut`, so
    /// many that the cut leaves out under half the readings it is set to, and a rank would
    /// name a crowd rather than outliers. `language` is `None` for a corpus pass.
    Crowded {
        #[serde(skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        readings: usize,
        firing: usize,
        cut: f64,
    },
    /// The metric has only `readings` per-unit readings in `language`, under the `floor` a
    /// rank needs, so a rank would name the highest few whatever their value.
    Thin {
        language: String,
        readings: usize,
        floor: usize,
    },
    /// The pass ranks a reading only once it has scored `floor` entries of `counting`, and
    /// the corpus gave it fewer.
    Floor { floor: usize, counting: String },
    /// The metric carries no percentile at all and is read on its band alone.
    Never,
}

/// What a graph request names, as the frontends receive it: strings, parsed here so an
/// unknown value is an error that lists the choices.
#[derive(Clone, Debug, Default)]
pub struct GraphArgs {
    pub kind: String,
    pub paths: Option<Vec<String>>,
    pub base: Option<String>,
    pub granularity: Option<String>,
}

impl Space<'_> {
    /// Reads every file under the root again, reusing each digest whose bytes did not
    /// change, for a frontend with no file watcher.
    pub fn refresh(&mut self) -> Result<&Analysis, AnalyzeError> {
        let paths = self.engine.paths();
        self.update(&paths)
    }

    /// Rescans after the files at `changed` were edited, added or removed, after reloading
    /// trust if the store changed, then publishes to the digest cache what the rescan wrote and
    /// trims it after a write.
    pub fn update(&mut self, changed: &[PathBuf]) -> Result<&Analysis, AnalyzeError> {
        let store = self.store_bytes();
        if store != self.store {
            let (trust, error) = load_trust(self.env);
            self.host.reload(trust);
            self.trust_error = error;
            self.engine.set_scripts(Some(self.host));
            self.store = store;
        }
        let analysis = self.engine.update(changed);
        if let Some(cache) = self.cache {
            let _ = cache.take_notes();
            let _ = cache.publish();
            let stores = cache.stats().stores;
            if stores > self.stores {
                let _ = cache.evict();
            }
            self.stores = stores;
        }
        analysis
    }

    /// Whether an update has run, so the engine holds findings to read.
    pub fn analysed(&self) -> bool {
        self.engine.config().is_some()
    }

    /// `paths` resolved against the root, each an existing file or directory under it.
    pub fn scopes(&self, paths: &[String]) -> Result<Vec<PathBuf>, String> {
        let root = &self.root;
        if paths.is_empty() {
            return Err(
                "`paths` is empty: name files or directories under the root, or [\".\"] for \
                 all of it"
                    .to_owned(),
            );
        }
        paths
            .iter()
            .map(|p| {
                let resolved = dunce::canonicalize(root.join(p)).map_err(|_| {
                    format!(
                        "no file or directory `{p}` under the root {}",
                        root.display()
                    )
                })?;
                if resolved.starts_with(root) {
                    Ok(resolved)
                } else {
                    Err(format!("`{p}` is outside the root {}", root.display()))
                }
            })
            .collect()
    }

    /// Per one of `paths`, why the last update read no file under it, or `None` when it read
    /// or listed one: the walk from the root never reached the path, `ignore` or a
    /// `.gitignore` left out every file under it, or no language claims what it holds. An agent would otherwise read the empty answer as clean code.
    pub fn unread(&self, paths: &[String]) -> Result<Vec<Option<String>>, String> {
        let scopes = self.scopes(paths)?;
        let read = self.engine.paths();
        let config = self.engine.config();
        let ignore = config
            .and_then(|c| IgnoreSet::new(c.ignore()).ok())
            .unwrap_or_default();
        let scans_ignored = config.is_some_and(|c| c.source_limits().scan_gitignored);
        let git = self
            .engine
            .repository()
            .filter(|_| !scans_ignored)
            .and_then(|r| r.ignored_paths().ok());
        let notes = paths.iter().zip(&scopes).map(|(path, scope)| {
            if self.holds_read_file(&read, scope) {
                return None;
            }
            let why = self.why_unread(scope, &ignore, git.as_deref());
            Some(format!("`{path}` holds no file the scan read: {why}."))
        });
        Ok(notes.collect())
    }

    /// Whether the last update read, skipped or left out a file under `scope`, given the
    /// paths it `read`.
    fn holds_read_file(&self, read: &[PathBuf], scope: &Path) -> bool {
        let analysis = self.engine.analysis();
        let under = |p: &Path| p.starts_with(scope);
        read.iter().any(|p| under(p))
            || analysis.skipped.iter().any(|p| under(p))
            || analysis
                .findings
                .skipped_files()
                .iter()
                .any(|s| under(&s.path))
    }

    /// Why the last update read no file under `scope`.
    fn why_unread(
        &self,
        scope: &Path,
        ignore: &IgnoreSet,
        git: Option<&dyn IgnoredPaths>,
    ) -> String {
        let shown = |p: &Path| self.relative_path(p).display().to_string();
        match left_out(&self.root, scope, ignore, git) {
            Some(LeftOut::NestedRepository { dir }) => format!(
                "it is inside `{}`, another repository, which the walk leaves out",
                shown(&dir)
            ),
            Some(LeftOut::Hidden { dir }) => format!(
                "it is inside `{}`, a hidden directory, which the walk leaves out",
                shown(&dir)
            ),
            Some(LeftOut::Ignored { path }) => format!("`ignore` matches `{}`", shown(&path)),
            Some(LeftOut::GitIgnored { path }) => format!("git ignores `{}`", shown(&path)),
            None if scope.is_dir() && self.listed_but_for_ignore(scope) => {
                "the `ignore` patterns and `.gitignore` files left nothing to read".to_owned()
            }
            None if scope.is_dir() => "it holds no file a language claims".to_owned(),
            None => "no language claims it".to_owned(),
        }
    }

    /// Whether a walk of `dir` would list a file if no `ignore` pattern or `.gitignore`
    /// applied. The walk reached `dir` and listed nothing, so a file listed here is one they
    /// dropped.
    fn listed_but_for_ignore(&self, dir: &Path) -> bool {
        let limits = SourceLimits::default();
        CorpusWalk::new(&IgnoreSet::default(), &limits, &self.registry)
            .collect(&[dir])
            .is_ok_and(|c| {
                !(c.files.is_empty() && c.skipped.is_empty() && c.skipped_files.is_empty())
            })
    }

    /// The findings with a site under one of `scopes`, and the files left out under them,
    /// named relative to the root.
    pub fn scoped(&self, findings: &Findings, scopes: &[PathBuf]) -> Findings {
        let under = |p: &Path| scopes.iter().any(|s| p.starts_with(s));
        let within = |f: &&Finding| f.locations.iter().any(|l| under(Path::new(&l.file)));
        let items = findings
            .iter()
            .filter(within)
            .map(|f| self.relative(f))
            .collect();
        let skipped = findings
            .skipped_files()
            .iter()
            .filter(|s| under(&s.path))
            .map(|s| {
                let mut reason = s.reason.clone();
                if let Some(attributes) = reason.attributes_mut() {
                    *attributes = self.relative_path(attributes);
                }
                SkippedFile {
                    path: self.relative_path(&s.path),
                    reason,
                }
            })
            .collect();
        let unjudged = findings
            .unjudged_parameters()
            .iter()
            .filter(|l| under(Path::new(&l.file)))
            .map(|l| self.relative_location(l))
            .collect();
        findings
            .with_items(items)
            .with_skipped_files(skipped)
            .with_unjudged_parameters(unjudged)
    }

    /// `p` named relative to the root when under it.
    fn relative_path(&self, p: &Path) -> PathBuf {
        PathBuf::from(relative_slashed(p, &self.root))
    }

    /// `f` with every location under the root named relative to it.
    pub fn relative(&self, f: &Finding) -> Finding {
        let mut f = f.clone();
        for l in &mut f.locations {
            *l = self.relative_location(l);
        }
        f
    }

    /// `l` named relative to the root when under it.
    fn relative_location(&self, l: &Location) -> Location {
        let mut l = l.clone();
        l.file = relative_slashed(Path::new(&l.file), &self.root);
        l
    }

    /// The findings of the last update that `id`, `path:line:metric`, names: those of that
    /// metric with any site at that line. An error says what was wrong with the identifier,
    /// or lists the identifiers found at that path.
    pub fn explain(&self, id: &str) -> Result<Explained, String> {
        let Some((path, line, metric)) = parse_id(id) else {
            return Err(format!(
                "`{id}` is not a finding identifier: expected path:line:metric, such as \
                 src/lib.rs:42:cyclomatic, as `check` lists each finding"
            ));
        };
        let target = self.root.join(path);
        let at = |l: &Location| Path::new(&l.file) == target;
        let findings = &self.engine.analysis().findings;
        let matched: Vec<Finding> = findings
            .iter()
            .filter(|f| f.metric == metric && f.locations.iter().any(|l| at(l) && l.line == line))
            .map(|f| self.relative(f))
            .collect();
        if matched.is_empty() {
            return Err(self.not_found(path, line, metric));
        }
        let config = self.engine.config();
        let unranked = matched
            .iter()
            .any(|f| f.value.is_some() && f.percentile.is_none())
            .then(|| self.unranked(metric, &target));
        let directive = self.directive(metric, &target)?;
        let evidence = self.evidence(metric, &target, line, &matched);
        Ok(Explained {
            evidence,
            directive,
            metric: metric.to_owned(),
            description: config.and_then(|c| metric_doc(c, metric)),
            limits: config.and_then(|c| self.limits(c, metric, &target)),
            unranked,
            findings: matched,
        })
    }

    /// The band `metric` is judged against in the file at `path`, read in its language and
    /// dialect.
    fn limits(&self, config: &Config, metric: &str, path: &Path) -> Option<BandPair> {
        match self.engine.digest(path) {
            Some(d) => config.band_in(metric, d.language(), d.dialect()),
            None => config.band(metric),
        }
    }

    /// Why no finding of the last update matches `path:line:metric`: the identifiers found
    /// at `path`, or that the scan named no finding there.
    fn not_found(&self, path: &str, line: usize, metric: &str) -> String {
        let target = self.root.join(path);
        let mut here: Vec<String> = self
            .engine
            .analysis()
            .findings
            .iter()
            .flat_map(|f| {
                let sites = f.locations.iter().filter(|l| Path::new(&l.file) == target);
                sites.map(|l| format!("{path}:{}:{}", l.line, f.metric))
            })
            .collect();
        here.sort();
        here.dedup();
        if here.is_empty() {
            format!(
                "no finding names {path} in the last scan. Call `check` to list the \
                 current findings and pass one of their path:line:metric identifiers."
            )
        } else {
            format!(
                "no {metric} finding at {path}:{line}. Findings at {path} in the last \
                 scan: {}",
                here.join(", ")
            )
        }
    }

    /// A directive accepting a `metric` finding in `target`, in the line comment of the
    /// language the resolved config gives the file.
    fn directive(&self, metric: &str, target: &Path) -> Result<String, String> {
        let Some(config) = self.engine.config() else {
            return Ok(directive_example(metric, None));
        };
        let profiles = resolve_profiles(config, &self.registry).map_err(|e| e.to_string())?;
        let line_comment = profiles.for_path(target).and_then(|p| p.line_comment());
        Ok(directive_example(metric, line_comment))
    }

    /// The line evidence for each of `findings` whose metric reads one, from the unit at
    /// `line` of `path` with the finding's name and reading.
    fn evidence(
        &self,
        metric: &str,
        path: &Path,
        line: usize,
        findings: &[Finding],
    ) -> Vec<Evidence> {
        if !matches!(metric, "nesting_depth" | "cognitive_complexity") {
            return Vec::new();
        }
        let Some(digest) = self.engine.digest(path) else {
            return Vec::new();
        };
        let view = digest.view();
        let units = view.units();
        findings
            .iter()
            .filter_map(|f| {
                let name = f.locations.iter().find(|l| l.line == line)?.unit.as_str();
                let value = usize::try_from(f.value?).ok()?;
                let mut candidates = units
                    .iter()
                    .filter(|u| u.firstline() == line && view.unit_name(u) == name);
                let (deepest, costliest) = if metric == "nesting_depth" {
                    let (line, depth) = candidates
                        .find_map(|u| deepest_nesting_line(&view, u).filter(|d| d.1 == value))?;
                    (Some(Deepest { line, depth }), Vec::new())
                } else {
                    let lines = candidates.find_map(|u| {
                        let lines = cognitive_complexity_lines(&view, u);
                        (lines.iter().map(|l| l.1).sum::<usize>() == value).then_some(lines)
                    })?;
                    let costs = lines
                        .into_iter()
                        .map(|(line, cost)| LineCost { line, cost });
                    (None, costs.collect())
                };
                Some(Evidence {
                    unit: name.to_owned(),
                    line,
                    deepest,
                    costliest,
                })
            })
            .collect()
    }

    /// The percentile cut the scan ranked at.
    fn cut(&self) -> f64 {
        self.engine.config().map_or(DEFAULT_CUT, Config::cut)
    }

    /// Why a `metric` reading at `path` carries no percentile: its per-unit readings in the
    /// file's language, or its pass's readings, were too few, tied at 0 or 1 or crowded at
    /// the cut, or it is never ranked.
    fn unranked(&self, metric: &str, path: &Path) -> Unranked {
        let language = self.engine.language(path);
        let withheld = self.engine.analysis().withheld.iter().find(|w| {
            w.metric == metric && (w.language.is_none() || w.language.as_deref() == language)
        });
        if let Some(w) = withheld {
            return match (w.cause, &w.language) {
                (Withheld::Thin, None) => self.floor(metric),
                (Withheld::Thin, Some(language)) => Unranked::Thin {
                    language: language.clone(),
                    readings: w.readings,
                    floor: MIN_RANK_SAMPLES,
                },
                (Withheld::Tied { low }, _) => Unranked::Tied {
                    language: w.language.clone(),
                    readings: w.readings,
                    low,
                    cut: self.cut(),
                },
                (Withheld::Crowded { firing }, _) => Unranked::Crowded {
                    language: w.language.clone(),
                    readings: w.readings,
                    firing,
                    cut: self.cut(),
                },
            };
        }
        self.floor(metric)
    }

    /// The floor `metric`'s pass ranks at, or [`Unranked::Never`] for a metric with none.
    fn floor(&self, metric: &str) -> Unranked {
        let scripted = self.engine.config().and_then(|c| {
            c.scripts()
                .iter()
                .find(|s| s.declares_scalar(metric, ScriptStage::Corpus))
        });
        let floor = match scripted {
            Some(_) => Some((MIN_PASS_READINGS, "readings")),
            None => rank_floor(metric),
        };
        floor.map_or(Unranked::Never, |(floor, counting)| Unranked::Floor {
            floor,
            counting: counting.to_owned(),
        })
    }

    /// The graph `args` names as mermaid text, over the files as the engine holds them, with
    /// the root's prefix stripped from every path.
    pub fn graph(&self, args: GraphArgs) -> Result<String, String> {
        let kind = GraphKind::from_view(&args.kind, args.base).map_err(|e| e.to_string())?;
        let granularity = args
            .granularity
            .as_deref()
            .map_or(Ok(Granularity::File), Granularity::from_name)
            .map_err(|e| e.to_string())?;
        let roots = match &args.paths {
            Some(paths) => Some(self.scopes(paths)?),
            None => None,
        };
        let diagram = Diagram {
            kind,
            granularity,
            focus: Focus::Auto,
            context: 1,
        };
        let text = self
            .engine
            .mermaid(&diagram, roots.as_deref())
            .map_err(|e| format!("deadhead: {e}"))?;
        let prefix = format!("{}/", self.root.display());
        Ok(text.replace(&prefix, ""))
    }

    fn store_bytes(&self) -> Option<Vec<u8>> {
        self.env.trust_store.as_ref().and_then(|p| fs::read(p).ok())
    }
}

/// `path:line:metric` split at its last two colons, so a path may hold colons.
fn parse_id(id: &str) -> Option<(&str, usize, &str)> {
    let mut parts = id.rsplitn(3, ':');
    let metric = parts.next()?;
    let line = parts.next()?.parse().ok()?;
    let path = parts.next()?;
    (!path.is_empty() && !metric.is_empty()).then_some((path, line, metric))
}

/// The trust policy the environment names, and the error that left it with an empty store.
fn load_trust(env: &Environment) -> (Trust, Option<String>) {
    match env.trust() {
        Ok(trust) => (trust, None),
        Err(e) => (env.trust_with(TrustStore::default()), Some(e.to_string())),
    }
}

/// Starts the analysis thread over the canonical directory `root`, its engine running on
/// `threads` workers or the global pool, and returns where to send it jobs. The thread
/// stops when every sender is gone; its handle lets a caller wait for that. A panic while
/// the thread starts is resumed here.
pub fn spawn(
    root: PathBuf,
    env: Environment,
    threads: Option<usize>,
) -> Result<(Sender<Job>, JoinHandle<()>), AnalyzeError> {
    let (jobs, inbox) = mpsc::channel::<Job>();
    let (ready, started) = mpsc::channel();
    let analysis = AnalysisThread { root, env, threads };
    let thread = thread::spawn(move || analysis.serve(&ready, &inbox));
    match started.recv() {
        Ok(Ok(())) => Ok((jobs, thread)),
        Ok(Err(e)) => Err(e),
        // The thread answers on every path but a panic, which is passed on to the caller.
        Err(_) => match thread.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(()) => unreachable!("the analysis thread answers before it returns"),
        },
    }
}

/// What the analysis thread builds its [`Space`] from: the canonical root, the environment
/// it scans in, and the worker count its engine runs on, `None` for the global pool.
struct AnalysisThread {
    root: PathBuf,
    env: Environment,
    threads: Option<usize>,
}

impl AnalysisThread {
    fn serve(&self, ready: &Sender<Result<(), AnalyzeError>>, inbox: &Receiver<Job>) {
        let (root, env, threads) = (self.root.as_path(), &self.env, self.threads);
        let (trust, trust_error) = load_trust(env);
        let host = TrustHost::new(trust);
        let cache = env.digest_cache();
        let repo = GitRepository::discover(root).ok();
        let toplevel = repo.as_ref().map_or(root, GitRepository::toplevel);
        let request = AnalyzeRequest {
            config: ConfigChoice::Discover(ConfigSources {
                global: env.global_config.clone(),
                toplevel: Some(toplevel.to_owned()),
                explicit: None,
            }),
            repository: repo.as_ref().map(|r| r as &dyn Repository),
            scripts: Some(&host),
            digest_cache: cache.as_ref(),
            threads,
            ..AnalyzeRequest::new(vec![root.to_owned()])
        };
        let engine = match Engine::new(request, Registry::new()) {
            Ok(engine) => engine,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let mut space = Space {
            root: root.to_owned(),
            engine,
            registry: Registry::new(),
            env,
            host: &host,
            cache: cache.as_ref(),
            store: env.trust_store.as_ref().and_then(|p| fs::read(p).ok()),
            stores: 0,
            trust_error,
        };
        let _ = ready.send(Ok(()));
        while let Ok(job) = inbox.recv() {
            job(&mut space);
        }
    }
}
