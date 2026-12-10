use crate::support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use deadhead_core::{
    AnalyzeError, AnalyzeRequest, AnalyzeWarning, Band, BaseCorpus, ChangedRanges, Config,
    ConfigChoice, ConfigSources, CorpusCx, Finding, Hosted, IgnoredPaths, MIN_RANK_SAMPLES,
    MatchTest, Measure, Overrides, PassReading, PassSite, Predicate, PredicateArg, Repository,
    RepositoryError, Rule, RuleCx, RuleError, RuleKind, ScriptHost, ScriptPass, ScriptSpec,
    UnitScope, analyze, builtin_rules,
};
use deadhead_lua::LuaHost;
use support::grammars::TestGrammars;
use tempfile::TempDir;

fn write(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(path, text).unwrap();
}

/// A request over `roots` under the built-in defaults, reading no config file.
fn request(roots: &[&Path]) -> AnalyzeRequest<'static> {
    AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(roots.iter().map(|r| r.to_path_buf()).collect())
        }
    }
}

fn run(req: &AnalyzeRequest<'_>) -> Vec<Finding> {
    analyze(req, &TestGrammars::new())
        .unwrap()
        .findings
        .items()
        .to_vec()
}

fn has(findings: &[Finding], metric: &str, unit: &str) -> bool {
    findings
        .iter()
        .any(|f| f.metric == metric && f.locations[0].unit == unit)
}

const BUSY: &str = "function busy(a, b, c, d, e, f)\n    1\nend\n";

/// A function nesting six `if` blocks, so its nesting depth trips the high band.
fn deepfn(name: &str) -> String {
    let mut body = format!("return {name}0");
    for i in (1..=6).rev() {
        body = format!("if {name}0 > {i}\n{body}\nend");
    }
    format!("function {name}({name}0)\n{body}\nend\n")
}

/// A flat function `i` statements long, so a run of them spreads out enough to rank.
fn spread(i: usize) -> String {
    format!("function f{i}()\n{}end\n", "    1\n".repeat(i))
}

#[test]
fn analyze_auto_builds_a_baseline_for_a_folder() {
    let dir = TempDir::new().unwrap();
    for i in 1..MIN_RANK_SAMPLES {
        write(&dir.path().join(format!("flat{i}.jl")), &spread(i));
    }
    write(
        &dir.path().join("odd.jl"),
        "function g(x)\n    if x > 0\n        1\n    end\nend\n",
    );
    let found = run(&request(&[dir.path()]));
    assert!(found.iter().any(|f| f.percentile.is_some()));
}

#[test]
fn analyze_auto_builds_a_baseline_for_a_single_file() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("g.jl");
    let flat: String = (1..MIN_RANK_SAMPLES).map(spread).collect();
    write(
        &file,
        &format!("{flat}function g(x)\n    if x > 0\n        1\n    end\nend\n"),
    );
    assert!(
        run(&request(&[&file]))
            .iter()
            .any(|f| f.percentile.is_some())
    );
}

#[test]
fn analyze_skips_profileless_files() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("readme.md"), "# heading\n");
    let analysis = analyze(&request(&[dir.path()]), &TestGrammars::new()).unwrap();
    assert!(analysis.findings.is_empty());
    assert_eq!(analysis.skipped, [] as [std::path::PathBuf; 0]);
}

// Several roots fold into one corpus: every root's files are scored, and against one
// baseline.
#[test]
fn analyze_scans_multiple_roots_as_one_corpus() {
    let (one, two) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(&one.path().join("a.jl"), BUSY);
    write(&two.path().join("b.jl"), &deepfn("deep"));
    let found = run(&request(&[one.path(), two.path()]));
    assert!(has(&found, "parameter_count", "busy"));
    assert!(has(&found, "nesting_depth", "deep"));
    let mut files: Vec<_> = found.iter().map(|f| f.locations[0].file.clone()).collect();
    files.dedup();
    assert_eq!(files.len(), 2, "{files:?}");
}

#[test]
fn analyze_reports_every_file_it_parses() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("c.jl"), BUSY);
    write(
        &dir.path().join("d.py"),
        "def wide(a, b, c, d, e, f):\n    return a\n",
    );
    let found = run(&request(&[dir.path()]));
    assert!(has(&found, "parameter_count", "busy"));
    assert!(has(&found, "parameter_count", "wide"));
    let file = &found
        .iter()
        .find(|f| f.locations[0].unit == "busy")
        .unwrap()
        .locations[0]
        .file;
    assert_eq!(Path::new(file), dir.path().join("c.jl"));
}

// Dendro.jl reads source in any encoding; a Latin-1 file is analysed like any other.
#[test]
fn analyze_reads_a_file_that_is_not_utf8() {
    let dir = TempDir::new().unwrap();
    let mut bytes = b"# caf\xe9\n".to_vec();
    bytes.extend_from_slice(BUSY.as_bytes());
    fs::write(dir.path().join("latin1.jl"), bytes).unwrap();
    let found = run(&request(&[dir.path()]));
    let busy = found
        .iter()
        .find(|f| f.metric == "parameter_count")
        .unwrap();
    assert_eq!(busy.locations[0].line, 2);
}

// Tree-sitter reads the port's source as bytes with a length, so an embedded NUL, which
// Dendro.jl cannot hand its parser, is parsed like any other byte.
#[test]
fn analyze_reads_a_file_holding_a_nul_byte() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("good.jl"), BUSY);
    write(
        &dir.path().join("fuzz.jl"),
        "function g(a, b, c, d, e, f)\n    return \"a\0b\"\nend\n",
    );
    let found = run(&request(&[dir.path()]));
    assert!(has(&found, "parameter_count", "busy"));
    assert!(has(&found, "parameter_count", "g"));
}

#[test]
fn analyze_lists_a_file_no_grammar_parses_as_skipped() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("util.jl"), BUSY);
    let tsx = dir.path().join("view.tsx");
    write(&tsx, "export function View(p: P) { return <div/>; }\n");
    let analysis = analyze(&request(&[dir.path()]), &TestGrammars::new()).unwrap();
    assert_eq!(analysis.skipped, std::slice::from_ref(&tsx));
    assert!(
        analysis
            .findings
            .iter()
            .all(|f| Path::new(&f.locations[0].file) != tsx)
    );

    // An ignored file is not the scan's business, so it is not listed.
    let ignoring = AnalyzeRequest {
        overrides: Overrides {
            ignore: vec!["*.tsx".into()],
            ..Overrides::default()
        },
        ..request(&[dir.path()])
    };
    let analysis = analyze(&ignoring, &TestGrammars::new()).unwrap();
    assert_eq!(analysis.skipped, [] as [std::path::PathBuf; 0]);
}

#[test]
fn analyze_drops_ignored_paths_from_config_and_overrides() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("keep.jl"), BUSY);
    write(&dir.path().join("vendor/v.jl"), &deepfn("vendored"));
    write(&dir.path().join("gen.jl"), &deepfn("generated"));
    let config = Config::from_toml("ignore = [\"vendor/\"]\n", Path::new("c.toml"))
        .unwrap()
        .config;
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        overrides: Overrides {
            ignore: vec!["gen.jl".into()],
            ..Overrides::default()
        },
        ..request(&[dir.path()])
    };
    let found = run(&req);
    assert!(has(&found, "parameter_count", "busy"));
    assert!(!has(&found, "nesting_depth", "vendored"));
    assert!(!has(&found, "nesting_depth", "generated"));
}

#[test]
fn analyze_forces_a_language_on_a_named_file() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("script.txt");
    write(&file, "def wide(a, b, c, d, e, f):\n    return a\n");
    let req = AnalyzeRequest {
        language: Some("python".into()),
        ..request(&[&file])
    };
    assert!(has(&run(&req), "parameter_count", "wide"));

    let unknown = AnalyzeRequest {
        language: Some("cobol".into()),
        ..request(&[&file])
    };
    let err = analyze(&unknown, &TestGrammars::new()).unwrap_err();
    assert!(matches!(err, AnalyzeError::UnknownLanguage(ref l) if l == "cobol"));
}

// The repo `.deadhead.toml` reaches the scan: a band it tightens fires on a function the
// default bands pass. Outside a repository the file is read from the first root.
#[test]
fn analyze_honors_a_discovered_config() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("m.jl"),
        "function f(a, b)\n    a + b\nend\n",
    );
    let discover = AnalyzeRequest {
        config: ConfigChoice::Discover(ConfigSources::default()),
        overrides: Overrides {
            cut: Some(2.0),
            ..Overrides::default()
        },
        ..request(&[dir.path()])
    };
    assert!(!has(&run(&discover), "parameter_count", "f"));
    write(
        &dir.path().join(".deadhead.toml"),
        "[bands]\nparameter_count = [1, 2]\n",
    );
    let found = run(&discover);
    let f = found
        .iter()
        .find(|f| f.metric == "parameter_count")
        .unwrap();
    assert_eq!(f.absolute, Band::High);
}

#[test]
fn analyze_returns_config_and_directive_warnings() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("m.jl"),
        "# deadhead-ignore: no_such_metric\nf(x) = x\n",
    );
    write(&dir.path().join(".deadhead.toml"), "[bogus]\nx = 1\n");
    let req = AnalyzeRequest {
        config: ConfigChoice::Discover(ConfigSources::default()),
        ..request(&[dir.path()])
    };
    let warnings = analyze(&req, &TestGrammars::new()).unwrap().warnings;
    assert!(
        warnings
            .iter()
            .any(|w| matches!(w, AnalyzeWarning::Config(_)))
    );
    assert!(warnings.iter().any(
        |w| matches!(w, AnalyzeWarning::UnknownMetric(m) if m.token == "no_such_metric" && m.line == 1)
    ));
}

#[test]
fn analyze_marks_a_suppressed_finding() {
    let dir = TempDir::new().unwrap();
    write(
        &dir.path().join("m.jl"),
        &format!("# deadhead-ignore: parameter_count\n{BUSY}"),
    );
    let found = run(&request(&[dir.path()]));
    let f = found
        .iter()
        .find(|f| f.metric == "parameter_count")
        .unwrap();
    assert!(f.suppressed);
}

/// A scalar rule that reads no units, so its shape never fits a file with any.
struct Misshapen;

impl Rule for Misshapen {
    fn name(&self) -> &'static str {
        "misshapen"
    }
    fn kind(&self) -> RuleKind {
        RuleKind::Scalar { band: (1, 2) }
    }
    fn scope(&self) -> UnitScope {
        UnitScope::Any
    }
    fn measure(&self, _: &RuleCx<'_>) -> Result<Measure, deadhead_core::RuleError> {
        Ok(Measure::Units(Vec::new()))
    }
}

// A failure inside the parallel digest surfaces as the error itself, the same one at any
// thread count, never a wrapper or a partial result.
#[test]
fn a_failing_file_surfaces_its_own_error_at_any_thread_count() {
    let dir = TempDir::new().unwrap();
    for i in 0..12 {
        write(&dir.path().join(format!("f{i:02}.jl")), BUSY);
    }
    let mut rules = builtin_rules(&LuaHost::default()).unwrap();
    rules.push(Arc::new(Misshapen));
    let errors: Vec<String> = [1, 4]
        .into_iter()
        .map(|threads| {
            let req = AnalyzeRequest {
                rules: Some(rules.clone()),
                threads: Some(threads),
                ..request(&[dir.path()])
            };
            analyze(&req, &TestGrammars::new()).unwrap_err().to_string()
        })
        .collect();
    assert!(errors[0].contains("misshapen"), "{}", errors[0]);
    assert!(errors[0].contains("f00.jl"), "{}", errors[0]);
    assert_eq!(errors[0], errors[1]);
}

// More files than one thread's share, so the parallel digest and scoring split the work;
// the output, ordering included, is byte-identical at any thread count.
#[test]
fn analyze_is_deterministic_across_thread_counts() {
    let dir = TempDir::new().unwrap();
    for i in 1..=24 {
        let n = 6 + i % 5;
        let extra = if i % 3 == 0 { "    z = z * 2\n" } else { "" };
        let body: Vec<_> = (1..=n).map(|k| format!("    a{k} = z + {k}\n")).collect();
        let body = body.concat();
        write(
            &dir.path().join(format!("f{i}.jl")),
            &format!("function f{i}(z)\n{body}{extra}    return z\nend\n"),
        );
    }
    write(&dir.path().join("deep.jl"), &deepfn("deep"));
    write(
        &dir.path().join("busy.py"),
        "def busy(a, b, c, d, e, f):\n    pass\n",
    );
    let json: Vec<String> = [1, 2, 4, 8]
        .into_iter()
        .map(|threads| {
            let req = AnalyzeRequest {
                threads: Some(threads),
                ..request(&[dir.path()])
            };
            let analysis = analyze(&req, &TestGrammars::new()).unwrap();
            assert!(
                analysis.findings.len() > 2,
                "a match on nothing proves nothing"
            );
            serde_json::to_string(&analysis.findings).unwrap()
        })
        .collect();
    assert!(json.iter().all(|j| *j == json[0]));
}

/// A repository whose working tree changed exactly `ranges` against any base.
struct StubRepository {
    root: PathBuf,
    ranges: ChangedRanges,
}

impl Repository for StubRepository {
    fn toplevel(&self) -> &Path {
        &self.root
    }

    fn changed_ranges(&self, _base: &str) -> Result<ChangedRanges, RepositoryError> {
        Ok(self.ranges.clone())
    }

    fn base_corpus(&self, _: &str, _: &[PathBuf], _: &str) -> Result<BaseCorpus, RepositoryError> {
        unimplemented!("scoping never reads a base corpus")
    }

    fn ignored_paths(&self) -> Result<Box<dyn IgnoredPaths + '_>, RepositoryError> {
        Ok(Box::new(|_: &Path, _: bool| false))
    }
}

// With a base, only units overlapping a changed line are reported, scored against the
// whole corpus; a file with no changed line reports nothing.
#[test]
fn analyze_with_base_scopes_to_changed_units() {
    let dir = TempDir::new().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    write(
        &root.join("src/m.jl"),
        &format!("function f(x)\n    x\nend\n{BUSY}{}", deepfn("deep")),
    );
    write(&root.join("src/other.jl"), &deepfn("other"));
    let repo = StubRepository {
        root: root.clone(),
        ranges: [("src/m.jl".to_owned(), vec![4..=6])].into(),
    };
    let req = AnalyzeRequest {
        base: Some("HEAD".into()),
        repository: Some(&repo),
        ..request(&[&root])
    };
    let found = run(&req);
    assert!(has(&found, "parameter_count", "busy"));
    assert!(!found.iter().any(|f| f.locations[0].unit == "f"));
    assert!(!has(&found, "nesting_depth", "deep"));
    assert!(!has(&found, "nesting_depth", "other"));
}

#[test]
fn analyze_with_base_needs_a_repository() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("m.jl"), BUSY);
    let req = AnalyzeRequest {
        base: Some("HEAD".into()),
        ..request(&[dir.path()])
    };
    let err = analyze(&req, &TestGrammars::new()).unwrap_err();
    assert!(err.to_string().contains("`base`"), "{err}");
}

/// A host whose every rule flags the root node, standing in for the Lua one.
struct RootHost;

struct RootFlag(ScriptSpec);

impl Rule for RootFlag {
    fn name(&self) -> &str {
        &self.0.name
    }

    fn kind(&self) -> RuleKind {
        self.0.kind
    }

    fn scope(&self) -> UnitScope {
        self.0.scope
    }

    fn script_hash(&self) -> Option<blake3::Hash> {
        Some(self.0.hash)
    }

    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, RuleError> {
        Ok(Measure::Hits(vec![cx.view().flat.root()]))
    }
}

/// A query predicate every match passes.
struct Holds;

impl Predicate for Holds {
    fn compile(&self, _: &[PredicateArg]) -> Result<MatchTest, String> {
        Ok(Box::new(|_| Ok(true)))
    }
}

impl ScriptHost for RootHost {
    fn rule(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError> {
        Ok(Hosted::Run(Arc::new(RootFlag(spec.clone()))))
    }

    fn pass(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError> {
        Ok(Hosted::Run(Arc::new(IndexPass(spec.clone()))))
    }

    fn predicate(&self, _: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError> {
        Ok(Hosted::Run(Arc::new(Holds)))
    }

    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
        LuaHost::default().bundled(name, kind)
    }
}

/// A corpus pass reading each file at its first line: a scalar reads the file's index plus
/// one, a flag fires on every file. A pass named `broken` fails, and one named `stray`
/// names a file the corpus does not hold.
struct IndexPass(ScriptSpec);

impl ScriptPass for IndexPass {
    fn read(&self, cx: &CorpusCx<'_>) -> Result<Vec<PassReading>, RuleError> {
        let spec = &self.0;
        if spec.name == "broken" {
            return Err(RuleError::Pass {
                pass: spec.name.clone(),
                script: spec.path.clone(),
                message: "attempt to index a nil value".to_owned(),
            });
        }
        let stray = usize::from(spec.name == "stray") * cx.files.len();
        let scalar = matches!(spec.kind, RuleKind::Scalar { .. });
        Ok((0..cx.files.len())
            .map(|i| PassReading {
                value: scalar.then_some(i + 1),
                sites: vec![PassSite {
                    file: i + stray,
                    line: 1,
                    unit: String::new(),
                    label: format!("file {i}"),
                }],
            })
            .collect())
    }
}

/// A host that declines every script, as the Lua host does an untrusted one.
struct DecliningHost;

impl ScriptHost for DecliningHost {
    fn rule(&self, _: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError> {
        Ok(Hosted::Skipped("not trusted".to_owned()))
    }

    fn pass(&self, _: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError> {
        Ok(Hosted::Skipped("not trusted".to_owned()))
    }

    fn predicate(&self, _: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError> {
        Ok(Hosted::Skipped("not trusted".to_owned()))
    }

    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
        LuaHost::default().bundled(name, kind)
    }
}

/// A host that runs every script under a run-wide opt-in, as the Lua host does an untrusted
/// one when the run trusts the repository.
struct OptingInHost;

const OPT_IN: &str = "trusted for this run by --trust-repo";

impl ScriptHost for OptingInHost {
    fn rule(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError> {
        Ok(Hosted::OptedIn(
            Arc::new(RootFlag(spec.clone())),
            OPT_IN.to_owned(),
        ))
    }

    fn pass(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError> {
        Ok(Hosted::OptedIn(
            Arc::new(IndexPass(spec.clone())),
            OPT_IN.to_owned(),
        ))
    }

    fn predicate(&self, _: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError> {
        Ok(Hosted::OptedIn(Arc::new(Holds), OPT_IN.to_owned()))
    }

    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
        LuaHost::default().bundled(name, kind)
    }
}

// A script run under an opt-in reports as any other, and the scan warns and lists it, so a
// run that executed unreviewed code says so.
#[test]
fn an_opted_in_script_runs_and_is_listed_with_the_findings() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("lint/root.lua"), "return { layout = 3 }\n");
    write(
        &dir.path().join("lint/index.lua"),
        "return { layout = 3 }\n",
    );
    write(&dir.path().join("a.jl"), "x = 1\n");
    let config = Config::from_toml(
        "[scripts.root_rule]\nscript = \"lint/root.lua\"\nseverity = \"high\"\n\
         [scripts.index_pass]\nscript = \"lint/index.lua\"\nstage = \"corpus\"\n",
        &dir.path().join(".deadhead.toml"),
    )
    .unwrap()
    .config;
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        scripts: Some(&OptingInHost),
        ..request(&[dir.path()])
    };
    let analysis = analyze(&req, &TestGrammars::new()).unwrap();
    for metric in ["root_rule", "index_pass"] {
        assert!(
            analysis.findings.iter().any(|f| f.metric == metric),
            "{metric} did not run"
        );
    }
    assert_eq!(analysis.findings.skipped_scripts(), []);
    let opted: Vec<_> = analysis
        .findings
        .opted_in_scripts()
        .iter()
        .map(|s| (s.rule.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(opted, [("index_pass", OPT_IN), ("root_rule", OPT_IN)]);
    let warned: Vec<_> = analysis
        .warnings
        .iter()
        .filter(|w| matches!(w, AnalyzeWarning::OptedInScript(_)))
        .map(ToString::to_string)
        .collect();
    assert_eq!(warned.len(), 2, "{:?}", analysis.warnings);
    for part in ["`root_rule`", "lint/root.lua", OPT_IN] {
        assert!(warned[1].contains(part), "{part:?} missing from {warned:?}");
    }
}

// A script the host declines runs on nothing, so the scan warns and its findings name the
// rule it skipped: a skipped rule must never read as a clean result.
#[test]
fn a_declined_script_is_warned_of_and_listed_with_the_findings() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("lint/root.lua"), "return { layout = 3 }\n");
    write(&dir.path().join("a.jl"), "x = 1\n");
    let config = Config::from_toml(
        "[scripts.root_rule]\nscript = \"lint/root.lua\"\nseverity = \"high\"\n",
        &dir.path().join(".deadhead.toml"),
    )
    .unwrap()
    .config;
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        scripts: Some(&DecliningHost),
        ..request(&[dir.path()])
    };
    let analysis = analyze(&req, &TestGrammars::new()).unwrap();
    assert!(analysis.findings.iter().all(|f| f.metric != "root_rule"));
    let skipped = analysis.findings.skipped_scripts();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].rule, "root_rule");
    assert_eq!(skipped[0].script, dir.path().join("lint/root.lua"));
    let warned: Vec<_> = analysis.warnings.iter().map(ToString::to_string).collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    for part in ["`root_rule`", "lint/root.lua", "not trusted"] {
        assert!(warned[0].contains(part), "{part:?} missing from {warned:?}");
    }
    assert!(matches!(
        analysis.warnings[0],
        AnalyzeWarning::SkippedScript(_)
    ));
}

// A config's scripted rule joins the active rules through the request's host, reports under
// its own name, and is accepted by a `deadhead-ignore`. With no host the scan refuses rather
// than reporting a clean run for a rule that never ran.
#[test]
fn a_scripted_rule_runs_through_the_requests_host() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("lint/root.lua"), "return { layout = 3 }\n");
    write(&dir.path().join("a.jl"), "x = 1\n");
    write(
        &dir.path().join("b.jl"),
        "# deadhead-ignore-file: root_rule\ny = 2\n",
    );
    let config = Config::from_toml(
        "[scripts.root_rule]\nscript = \"lint/root.lua\"\nseverity = \"high\"\n",
        &dir.path().join(".deadhead.toml"),
    )
    .unwrap()
    .config;
    let without = AnalyzeRequest {
        config: ConfigChoice::Given(config.clone()),
        scripts: None,
        ..request(&[dir.path()])
    };
    let err = analyze(&without, &TestGrammars::new()).unwrap_err();
    assert!(matches!(err, AnalyzeError::Rule(_)), "{err}");
    assert!(err.to_string().contains("root_rule"), "{err}");

    let with = AnalyzeRequest {
        scripts: Some(&RootHost),
        ..without
    };
    let analysis = analyze(&with, &TestGrammars::new()).unwrap();
    assert!(analysis.warnings.is_empty(), "{:?}", analysis.warnings);
    let found: Vec<_> = analysis
        .findings
        .iter()
        .filter(|f| f.metric == "root_rule")
        .map(|f| (f.locations[0].file.clone(), f.absolute, f.suppressed))
        .collect();
    let file = |name: &str| dir.path().join(name).to_string_lossy().replace('\\', "/");
    assert_eq!(
        found,
        [
            (file("a.jl"), Band::High, false),
            (file("b.jl"), Band::High, true),
        ]
    );
}

/// A config at `dir` declaring `toml`, with a script file for it to name.
fn script_config(dir: &Path, toml: &str) -> Config {
    write(&dir.join("lint/pass.lua"), "return { layout = 3 }\n");
    Config::from_toml(toml, &dir.join(".deadhead.toml"))
        .unwrap()
        .config
}

fn three_files(dir: &Path) {
    write(&dir.join("a.jl"), "x = 1\n");
    write(&dir.join("b.jl"), "y = 2\n");
    write(
        &dir.join("c.jl"),
        "# deadhead-ignore-file: by_index\nz = 3\n",
    );
}

// A scripted corpus pass's readings are scored like a built-in pass's: against its band,
// under its own name, with its labels kept, and a `deadhead-ignore` naming it is accepted
// and marks the finding rather than raising an unknown-metric warning.
#[test]
fn a_scripted_corpus_pass_is_scored_and_suppressed_like_a_built_in() {
    let dir = TempDir::new().unwrap();
    three_files(dir.path());
    let config = script_config(
        dir.path(),
        "[scripts.by_index]\nscript = \"lint/pass.lua\"\nstage = \"corpus\"\n\
         kind = \"scalar\"\nband = [2, 3]\n",
    );
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        scripts: Some(&RootHost),
        ..request(&[dir.path()])
    };
    let analysis = analyze(&req, &TestGrammars::new()).unwrap();
    assert!(analysis.warnings.is_empty(), "{:?}", analysis.warnings);
    let file = |name: &str| dir.path().join(name).to_string_lossy().replace('\\', "/");
    let found: Vec<_> = analysis
        .findings
        .iter()
        .filter(|f| f.metric == "by_index")
        .map(|f| {
            let l = &f.locations[0];
            (
                l.file.clone(),
                l.label.clone(),
                f.value,
                f.absolute,
                f.suppressed,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                file("b.jl"),
                "file 1".to_owned(),
                Some(2),
                Band::Warn,
                false
            ),
            (file("c.jl"), "file 2".to_owned(), Some(3), Band::High, true),
        ]
    );
}

// A flag pass reports every reading at its severity, and a pass `[rules]` turns off runs
// on nothing.
#[test]
fn a_scripted_flag_pass_reports_at_its_severity_unless_turned_off() {
    let dir = TempDir::new().unwrap();
    three_files(dir.path());
    let toml = "[scripts.marks]\nscript = \"lint/pass.lua\"\nstage = \"corpus\"\n\
                severity = \"high\"\n";
    let found = |toml: &str| -> Vec<(Band, Option<i64>)> {
        let req = AnalyzeRequest {
            config: ConfigChoice::Given(script_config(dir.path(), toml)),
            scripts: Some(&RootHost),
            ..request(&[dir.path()])
        };
        run(&req)
            .iter()
            .filter(|f| f.metric == "marks")
            .map(|f| (f.absolute, f.value))
            .collect()
    };
    assert_eq!(found(toml), [(Band::High, None); 3]);
    assert_eq!(
        found(&format!("[rules]\nmarks = false\n{toml}")),
        [] as [(deadhead_core::Band, std::option::Option<i64>); 0]
    );
}

// A pass that fails, or reads a site outside the corpus, fails the scan with an error
// naming the pass and its script; so does a config declaring a pass with no host.
#[test]
fn a_failing_scripted_pass_fails_the_scan() {
    let dir = TempDir::new().unwrap();
    three_files(dir.path());
    for (name, needle) in [("broken", "nil value"), ("stray", "file 3")] {
        let config = script_config(
            dir.path(),
            &format!("[scripts.{name}]\nscript = \"lint/pass.lua\"\nstage = \"corpus\"\n"),
        );
        let without = AnalyzeRequest {
            config: ConfigChoice::Given(config),
            scripts: None,
            ..request(&[dir.path()])
        };
        let err = analyze(&without, &TestGrammars::new()).unwrap_err();
        assert!(err.to_string().contains(name), "{err}");
        let with = AnalyzeRequest {
            scripts: Some(&RootHost),
            ..without
        };
        let err = analyze(&with, &TestGrammars::new()).unwrap_err();
        assert!(matches!(err, AnalyzeError::Rule(_)), "{err}");
        let err = err.to_string();
        for part in [&format!("`{name}`"), "lint/pass.lua", needle] {
            assert!(err.contains(part), "{part:?} missing from {err}");
        }
    }
}

// A pass the host declines is listed with the skipped scripts, and a directive naming it is
// still accepted: the name is declared, so it is no typo.
#[test]
fn a_declined_scripted_pass_is_listed_as_skipped() {
    let dir = TempDir::new().unwrap();
    three_files(dir.path());
    let config = script_config(
        dir.path(),
        "[scripts.by_index]\nscript = \"lint/pass.lua\"\nstage = \"corpus\"\n",
    );
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        scripts: Some(&DecliningHost),
        ..request(&[dir.path()])
    };
    let analysis = analyze(&req, &TestGrammars::new()).unwrap();
    assert!(analysis.findings.iter().all(|f| f.metric != "by_index"));
    let skipped = analysis.findings.skipped_scripts();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].rule, "by_index");
    let warned: Vec<_> = analysis.warnings.iter().map(ToString::to_string).collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
}

/// `err` followed by every error in its source chain, the way anyhow's `{:#}` prints it.
fn chain(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(e) = source {
        text = format!("{text}: {e}");
        source = e.source();
    }
    text
}

// An error's message names its cause, so the cause is not also chained as a source: a
// caller printing the chain would print it twice.
#[test]
fn a_scan_error_names_its_cause_once_along_its_source_chain() {
    let read = AnalyzeError::Read {
        path: PathBuf::from("a.jl"),
        error: std::io::Error::other("disk on fire"),
    };
    let query = AnalyzeError::Query {
        language: "julia".to_owned(),
        error: deadhead_core::QueryIndexError::UnknownCapture("typo".to_owned()),
    };
    let grammar = deadhead_core::DigestError::Grammar {
        path: PathBuf::from("a.jl"),
        error: tree_sitter::LanguageError::Version(1),
    };
    let corpus = deadhead_core::CorpusError::Io {
        path: PathBuf::from("src"),
        error: std::io::Error::other("disk on fire"),
    };
    let ignore = deadhead_core::IgnoreSet::new(["a[".to_owned()]).unwrap_err();
    for (err, cause) in [
        (&read as &dyn std::error::Error, "disk on fire"),
        (&query, "@typo"),
        (&grammar, "Incompatible"),
        (&corpus, "disk on fire"),
        (&ignore, "unclosed"),
    ] {
        let text = chain(err);
        assert_eq!(text.matches(cause).count(), 1, "{text}");
    }
}

// A per-file scripted rule the host declines is still declared, so a directive naming it is
// accepted rather than warned about as a typo.
#[test]
fn a_directive_naming_a_declined_scripted_rule_is_no_typo() {
    let dir = TempDir::new().unwrap();
    three_files(dir.path());
    let config = script_config(
        dir.path(),
        "[scripts.by_index]\nscript = \"lint/pass.lua\"\n",
    );
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        scripts: Some(&DecliningHost),
        ..request(&[dir.path()])
    };
    let analysis = analyze(&req, &TestGrammars::new()).unwrap();
    let skipped = analysis.findings.skipped_scripts();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].rule, "by_index");
    let warned: Vec<_> = analysis.warnings.iter().map(ToString::to_string).collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
}
