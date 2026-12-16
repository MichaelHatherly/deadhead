use crate::support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use deadhead_core::{
    BUILTIN_RULES, Band, Config, ConfigSources, CorpusWalk, DEFAULT_MIN_SIZE, GrammarSource,
    Hosted, IgnoreSet, IgnoredConfig, Library, Loaded, Overrides, PatternKind, Predicate,
    PredicateRegistry, RELATIONAL_BANDS, Rule, RuleError, RuleKind, ScriptHost, ScriptNote,
    ScriptNoteKind, ScriptPass, ScriptSpec, ScriptStage, SourceLimits, UnitScope, builtin_rules,
    discover_config, resolve_profiles, resolve_rules, script_predicates, script_rules,
    xdg_config_path,
};
use deadhead_lua::LuaHost;
use deadhead_testkit::julia::guards;
use deadhead_testkit::write;
use support::grammars::TestGrammars;
use support::indexed::{julia, padding};
use support::pipeline::analyze;
use support::scripts::{self, Holds};
use tempfile::TempDir;

/// The config one file yields over the built-in defaults, no other layer read.
fn load(dir: &Path, text: &str) -> Loaded {
    let f = dir.join("c.toml");
    write(&f, text);
    Config::load(&[f]).unwrap()
}

/// The message a file's config error carries.
fn load_error(text: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("c.toml");
    write(&f, text);
    Config::load(&[f]).unwrap_err().to_string()
}

fn warned(loaded: &Loaded) -> Vec<String> {
    loaded.warnings.iter().map(|w| w.name.clone()).collect()
}

fn rule_names(config: &Config) -> Vec<String> {
    resolve_rules(config, Some(&LuaHost::default()))
        .unwrap()
        .iter()
        .map(|r| r.name().to_owned())
        .collect()
}

/// The cyclomatic findings for one guarded function under `config`'s rules and cut.
fn cyclomatic_hits(config: &Config) -> Vec<Band> {
    let i = julia(&guards("f", 6));
    analyze(
        &[("f.jl", &i)],
        &resolve_rules(config, Some(&LuaHost::default())).unwrap(),
        config.cut(),
    )
    .into_iter()
    .filter(|f| f.metric == "cyclomatic")
    .map(|f| f.absolute)
    .collect()
}

#[test]
fn defaults_match_the_builtin_rules() {
    let config = Config::default();
    assert!((config.cut() - 0.95).abs() < f64::EPSILON);
    assert!(config.bands().is_empty());
    assert!(config.rules().is_empty());
    let builtin: Vec<_> = BUILTIN_RULES.iter().map(|r| r.name().to_owned()).collect();
    assert_eq!(rule_names(&config), builtin);
}

#[test]
fn a_band_override_flags_via_the_absolute_band() {
    let dir = tempfile::tempdir().unwrap();
    // A cut above 1 disables percentile scoring, isolating the absolute band.
    let base = load(dir.path(), "cut = 1.01\n").config;
    assert_eq!(cyclomatic_hits(&base), [] as [deadhead_core::Band; 0]);
    let tight = load(dir.path(), "cut = 1.01\n[bands]\ncyclomatic = [3, 4]\n").config;
    assert_eq!(cyclomatic_hits(&tight), [Band::High]);
}

#[test]
fn discovery_reads_the_repo_file_at_the_toplevel() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("src");
    fs::create_dir_all(&src).unwrap();
    write(
        &root.path().join(".deadhead.toml"),
        "cut = 1.01\n[bands]\ncyclomatic = [3, 4]\n",
    );
    let sources = ConfigSources {
        global: None,
        toplevel: Some(root.path().to_owned()),
        explicit: None,
    };
    let config = discover_config(&[&src], &sources).unwrap().config;
    assert_eq!(cyclomatic_hits(&config), [Band::High]);

    // Outside a repository the first root's own directory is where the file is looked for.
    let outside = ConfigSources {
        toplevel: None,
        ..sources
    };
    let config = discover_config(&[root.path()], &outside).unwrap().config;
    assert_eq!(config.bands()["cyclomatic"], (3, 4));
    let file = src.join("f.jl");
    write(&file, "f() = 1\n");
    write(&src.join(".deadhead.toml"), "cut = 0.5\n");
    let config = discover_config(&[&file], &outside).unwrap().config;
    assert!((config.cut() - 0.5).abs() < f64::EPSILON);
}

#[test]
fn values_coerce_and_unknown_bands_drop_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(
        dir.path(),
        "cut = 1\n[bands]\nlow_cohesion = [5, 7]\nbogus = [1, 2]\n",
    );
    assert!((loaded.config.cut() - 1.0).abs() < f64::EPSILON);
    assert_eq!(loaded.config.relational().low_cohesion, (5, 7));
    assert!(loaded.config.bands().is_empty());
    assert_eq!(warned(&loaded), ["bogus"]);
    let message = loaded.warnings[0].to_string();
    assert!(message.contains("unknown band `bogus`"), "{message}");
    assert!(message.contains("c.toml"), "{message}");
}

#[test]
fn each_relational_band_reaches_its_own_field() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(
        dir.path(),
        "[bands]\nunnatural = [11, 12]\nlow_cohesion = [21, 22]\nscattered = [31, 32]\n\
         split_audience = [36, 37]\nmisplaced = [41, 42]\ndistant_definition = [46, 47]\n\
         back_edge = [51, 52]\ndependency_cycle = [61, 62]\nhub = [71, 72]\n\
         incoherent_package = [81, 82]\ndivisible_package = [86, 87]\n",
    )
    .config;
    let r = config.relational();
    assert_eq!(r.unnatural, (11, 12));
    assert_eq!(r.low_cohesion, (21, 22));
    assert_eq!(r.scattered, (31, 32));
    assert_eq!(r.split_audience, (36, 37));
    assert_eq!(r.misplaced, (41, 42));
    assert_eq!(r.distant_definition, (46, 47));
    assert_eq!(r.back_edge, (51, 52));
    assert_eq!(r.dependency_cycle, (61, 62));
    assert_eq!(r.hub, (71, 72));
    assert_eq!(r.incoherent_package, (81, 82));
    assert_eq!(r.divisible_package, (86, 87));
    // A band added to the list and not to the lines above would go unpinned.
    let mut names = RELATIONAL_BANDS.to_vec();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "back_edge",
            "dependency_cycle",
            "distant_definition",
            "divisible_package",
            "hub",
            "incoherent_package",
            "low_cohesion",
            "misplaced",
            "scattered",
            "split_audience",
            "unnatural",
        ]
    );
    // Reading a band by name finds the field the name sets.
    assert_eq!(r.get("hub"), Some((71, 72)));
    assert_eq!(r.get("unnatural"), Some((11, 12)));
    for name in RELATIONAL_BANDS {
        assert!(r.get(name).is_some(), "{name}");
    }
    assert_eq!(r.get("cyclomatic"), None);
}

// The relational bands are a standard rather than a measurement, so a default moves only
// on purpose.
#[test]
fn the_relational_default_bands_are_pinned() {
    let pinned = [
        ("unnatural", (400, 500)),
        ("low_cohesion", (4, 6)),
        ("scattered", (7, 10)),
        ("split_audience", (3, 5)),
        ("misplaced", (60, 80)),
        ("distant_definition", (25, 50)),
        ("back_edge", (85, 95)),
        ("dependency_cycle", (5, 10)),
        ("hub", (15, 30)),
        ("incoherent_package", (50, 75)),
        ("divisible_package", (60, 85)),
    ];
    let defaults = Config::default();
    for (name, band) in pinned {
        assert_eq!(defaults.relational().get(name), Some(band), "{name}");
    }
    assert_eq!(pinned.len(), RELATIONAL_BANDS.len());
}

#[test]
fn clones_sets_the_detection_thresholds() {
    let dir = tempfile::tempdir().unwrap();
    let defaults = Config::default();
    assert_eq!(defaults.clones().min_size, DEFAULT_MIN_SIZE);
    let config = load(
        dir.path(),
        "[clones]\nmin_size = 1000\nthreshold = 0.9\nradius_factor = 0.25\n\
         library_threshold = 0.7\nlibrary_gate_coverage = 80\nlibrary_anchor_grain = true\n",
    )
    .config;
    let c = config.clones();
    assert_eq!(c.min_size, 1000);
    assert!((c.threshold - 0.9).abs() < f64::EPSILON);
    assert!((c.radius_factor - 0.25).abs() < f64::EPSILON);
    assert!((c.library_threshold - 0.7).abs() < f64::EPSILON);
    assert_eq!(c.library_gate_coverage, 80);
    assert!(c.library_anchor_grain);
}

#[test]
fn rules_toggle_optional_and_builtin_rules() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(
        dir.path(),
        "[rules]\nnpath = true\nparameter_count = false\n",
    )
    .config;
    let names = rule_names(&config);
    assert!(names.iter().any(|n| n == "npath"));
    assert!(!names.iter().any(|n| n == "parameter_count"));
}

#[test]
fn explicit_options_beat_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(dir.path(), "cut = 1.01\n[rules]\ncyclomatic = false\n").config;
    assert_eq!(cyclomatic_hits(&config), [] as [deadhead_core::Band; 0]);

    // An explicit cut beats the config's, so the function's percentile flags it again once
    // the rule is back.
    let overridden = config.with_overrides(&Overrides {
        cut: Some(0.5),
        ..Overrides::default()
    });
    assert!((overridden.cut() - 0.5).abs() < f64::EPSILON);
    let i = julia(&guards("f", 6));
    let pad = julia(&padding(20));
    let restored = analyze(
        &[("f.jl", &i), ("pad.jl", &pad)],
        &builtin_rules(&LuaHost::default()).unwrap(),
        overridden.cut(),
    );
    assert!(restored.iter().any(|f| f.metric == "cyclomatic"));
    // The overrides leave every other setting alone.
    assert_eq!(overridden.rules(), config.rules());
}

#[test]
fn overrides_set_each_threshold_and_keep_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("dep");
    fs::create_dir_all(&lib).unwrap();
    let config = Config::default().with_overrides(&Overrides {
        min_size: Some(3),
        threshold: Some(0.5),
        radius_factor: Some(0.1),
        libraries: Some(vec![Library::from_roots(&[&lib], Vec::new()).unwrap()]),
        ..Overrides::default()
    });
    assert_eq!(config.clones().min_size, 3);
    assert!((config.clones().threshold - 0.5).abs() < f64::EPSILON);
    assert!((config.clones().radius_factor - 0.1).abs() < f64::EPSILON);
    assert_eq!(config.libraries()[0].name(), "dep");
    assert!((config.cut() - 0.95).abs() < f64::EPSILON);
}

#[test]
fn the_global_config_underlies_the_repo_file() {
    let xdg = tempfile::tempdir().unwrap();
    let global = xdg_config_path(Some(xdg.path().as_os_str()), None).unwrap();
    write(&global, "cut = 0.5\n[bands]\ncyclomatic = [1, 2]\n");
    let root = tempfile::tempdir().unwrap();
    write(
        &root.path().join(".deadhead.toml"),
        "cut = 0.9\n[bands]\nfunction_length = [1, 2]\n",
    );
    let sources = ConfigSources {
        global: Some(global),
        toplevel: Some(root.path().to_owned()),
        explicit: None,
    };
    let config = discover_config(&[root.path().join("src")], &sources)
        .unwrap()
        .config;
    assert!((config.cut() - 0.9).abs() < f64::EPSILON);
    assert_eq!(config.bands()["cyclomatic"], (1, 2));
    assert_eq!(config.bands()["function_length"], (1, 2));
}

/// A repository root whose `sub` directory holds `f.jl` and a config the cascade skips.
struct SkippedConfig {
    root: TempDir,
    sub: PathBuf,
    sources: ConfigSources,
}

impl SkippedConfig {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        write(
            &sub.join(".deadhead.toml"),
            "[rules]\nempty_catch = false\n",
        );
        let sources = ConfigSources {
            global: None,
            toplevel: Some(root.path().to_owned()),
            explicit: None,
        };
        write(&sub.join("f.jl"), "f() = 1\n");
        Self { root, sub, sources }
    }

    /// Writes the config the cascade reads, at the root.
    fn write_root_config(&self) {
        write(&self.root.path().join(".deadhead.toml"), "cut = 0.9\n");
    }
}

/// The config a scan whose first path is `first` names as passed over under `sources`.
fn passed_over(first: &Path, sources: &ConfigSources) -> Option<IgnoredConfig> {
    discover_config(&[first], sources).unwrap().ignored
}

// One config per run, read at the toplevel; a file beside the scanned path says nothing
// unless the scan names it as passed over.
#[test]
fn a_config_beside_the_first_path_that_the_cascade_skips_is_named() {
    let SkippedConfig { root, sub, sources } = SkippedConfig::new();
    let file = sub.join("f.jl");
    for first in [&sub, &file] {
        let ignored = passed_over(first, &sources).unwrap();
        assert_eq!(ignored.path, sub.join(".deadhead.toml"));
        assert_eq!(ignored.read, root.path().join(".deadhead.toml"));
        let text = ignored.to_string();
        assert!(text.contains("absent"), "{text}");
        assert!(text.contains("--config"), "{text}");
    }
}

#[test]
fn a_skipped_config_beside_a_read_one_is_not_called_absent() {
    let skipped = SkippedConfig::new();
    skipped.write_root_config();
    let ignored = passed_over(&skipped.sub, &skipped.sources).unwrap();
    assert!(!ignored.to_string().contains("absent"), "{ignored}");
}

// The file read, an explicit file, or no file beside the path: nothing passed over.
#[test]
fn a_config_read_given_or_outside_the_repository_passes_nothing_over() {
    let skipped = SkippedConfig::new();
    skipped.write_root_config();
    let SkippedConfig { root, sub, sources } = skipped;
    assert!(passed_over(root.path(), &sources).is_none());
    let explicit = ConfigSources {
        explicit: Some(root.path().join(".deadhead.toml")),
        ..sources.clone()
    };
    assert!(passed_over(&sub, &explicit).is_none());
    let outside = ConfigSources {
        toplevel: None,
        ..sources
    };
    assert!(passed_over(&sub, &outside).is_none());
}

#[test]
fn an_explicit_file_replaces_the_repo_file_and_must_exist() {
    let root = tempfile::tempdir().unwrap();
    write(&root.path().join(".deadhead.toml"), "cut = 0.9\n");
    let explicit = root.path().join("other.toml");
    write(&explicit, "[bands]\nhub = [1, 2]\n");
    let sources = ConfigSources {
        global: None,
        toplevel: Some(root.path().to_owned()),
        explicit: Some(explicit),
    };
    let config = discover_config(&[root.path()], &sources).unwrap().config;
    assert!((config.cut() - 0.95).abs() < f64::EPSILON);
    assert_eq!(config.relational().hub, (1, 2));

    let missing = ConfigSources {
        explicit: Some(root.path().join("nope.toml")),
        ..sources
    };
    let err = discover_config(&[root.path()], &missing).unwrap_err();
    assert!(err.to_string().contains("config file not found"), "{err}");
}

#[test]
fn the_user_global_path_follows_xdg() {
    assert_eq!(
        xdg_config_path(Some("/x".as_ref()), Some(Path::new("/home/u"))),
        Some(PathBuf::from("/x/deadhead/config.toml"))
    );
    assert_eq!(
        xdg_config_path(None, Some(Path::new("/home/u"))),
        Some(PathBuf::from("/home/u/.config/deadhead/config.toml"))
    );
    assert_eq!(
        xdg_config_path(Some("".as_ref()), Some(Path::new("/home/u"))),
        Some(PathBuf::from("/home/u/.config/deadhead/config.toml"))
    );
    assert_eq!(xdg_config_path(None, None), None);
}

#[test]
fn unknown_keys_warn() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(
        dir.path(),
        "wat = 1\n[bands]\ncyclomatik = [1, 2]\n[rules]\nnope = true\n",
    );
    let mut names = warned(&loaded);
    names.sort();
    assert_eq!(names, ["cyclomatik", "nope", "wat"]);
}

#[test]
fn reimplementation_keys() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(dir.path(), "[reimplementation]\nthreshold = 0.7\n");
    assert!((loaded.config.reimpl_threshold() - 0.7).abs() < f64::EPSILON);

    // The corpus-pass toggle validates under [rules] without a warning, though no rule
    // carries the name.
    let loaded = load(dir.path(), "[rules]\nreimplementation = true\n");
    assert_eq!(loaded.warnings, [] as [deadhead_core::ConfigWarning; 0]);
    assert!(loaded.config.rules()["reimplementation"]);

    let loaded = load(dir.path(), "[reimplementation]\nthresh = 0.7\n");
    assert_eq!(warned(&loaded), ["thresh"]);
    assert!((loaded.config.reimpl_threshold() - 0.6).abs() < f64::EPSILON);
}

#[test]
fn low_cohesion_floor_keys() {
    let dir = tempfile::tempdir().unwrap();
    let floor = Config::default().cohesion_floor().clone();
    assert_eq!((floor.min_units, floor.min_lines), (5, 40));
    let loaded = load(dir.path(), "[low_cohesion]\nmin_units = 3\nmin_lines = 0\n");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let floor = loaded.config.cohesion_floor();
    assert_eq!((floor.min_units, floor.min_lines), (3, 0));

    let loaded = load(dir.path(), "[low_cohesion]\nmin_unit = 3\n");
    assert_eq!(warned(&loaded), ["min_unit"]);
    assert_eq!(loaded.config.cohesion_floor().min_units, 5);
    assert!(load_error("[low_cohesion]\nmin_lines = \"x\"\n").contains("min_lines"));
}

#[test]
fn unreferenced_keys() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Config::default().unreferenced_roots(), [] as [String; 0]);
    let loaded = load(
        dir.path(),
        "[unreferenced]\nroots = [\"connect\", \"listing\"]\n",
    );
    assert_eq!(loaded.config.unreferenced_roots(), ["connect", "listing"]);

    let loaded = load(dir.path(), "[unreferenced]\nroot = [\"connect\"]\n");
    assert_eq!(warned(&loaded), ["root"]);
    assert_eq!(loaded.config.unreferenced_roots(), [] as [String; 0]);
    assert!(load_error("[unreferenced]\nroots = \"connect\"\n").contains("array of strings"));
}

// A `[bands.<name>]` table retunes per-unit rules for the files of one language or dialect:
// a dialect's band wins over its language's, which wins over the corpus-wide one.
#[test]
fn a_language_band_table_overrides_the_corpus_band_for_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(
        dir.path(),
        "[bands]\nfunction_length = [50, 100]\n\
         [bands.typescript]\nfunction_length = [60, 120]\ncyclomatic = [5, 9]\n\
         [bands.tsx]\nfunction_length = [80, 150]\n",
    );
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let config = loaded.config;
    let tsx = Some("tsx");
    assert_eq!(
        config.band_in("function_length", "typescript", tsx),
        Some((80, 150))
    );
    assert_eq!(
        config.band_in("cyclomatic", "typescript", tsx),
        Some((5, 9))
    );
    assert_eq!(
        config.band_in("function_length", "typescript", None),
        Some((60, 120))
    );
    assert_eq!(
        config.band_in("function_length", "python", None),
        Some((50, 100))
    );
    assert_eq!(config.band("function_length"), Some((50, 100)));
}

#[test]
fn a_language_band_table_merges_across_the_cascade() {
    let dir = tempfile::tempdir().unwrap();
    let global = dir.path().join("global.toml");
    let repo = dir.path().join("repo.toml");
    write(&global, "[bands.tsx]\nfunction_length = [80, 150]\n");
    write(&repo, "[bands.tsx]\ncyclomatic = [20, 40]\n");
    let config = Config::load(&[global, repo]).unwrap().config;
    let tsx = Some("tsx");
    assert_eq!(
        config.band_in("function_length", "typescript", tsx),
        Some((80, 150))
    );
    assert_eq!(
        config.band_in("cyclomatic", "typescript", tsx),
        Some((20, 40))
    );
}

#[test]
fn a_language_band_table_retunes_a_scalar_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(
        dir.path(),
        "[patterns.magic_number]\nmessage = \"unnamed numeric literal\"\nkind = \"scalar\"\n\
         band = [3, 6]\n\
         [bands.tsx]\nmagic_number = [5, 9]\n",
    );
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(
        loaded
            .config
            .band_in("magic_number", "typescript", Some("tsx")),
        Some((5, 9))
    );
}

// A corpus-stage script reads every file at once, so one language's band cannot judge it.
#[test]
fn a_language_band_table_rejects_a_corpus_script() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return { layout = 3 }\n");
    let f = dir.path().join("c.toml");
    write(
        &f,
        "[scripts.spread]\nscript = \"s.lua\"\nkind = \"scalar\"\nband = [1, 2]\n\
         stage = \"corpus\"\n\
         [bands.tsx]\nspread = [3, 4]\n",
    );
    let message = Config::load(&[f]).unwrap_err().to_string();
    assert!(message.contains("`spread`, a corpus metric"), "{message}");
}

#[test]
fn an_unknown_metric_in_a_language_band_table_warns() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(dir.path(), "[bands.tsx]\nbogus = [1, 2]\n");
    assert_eq!(warned(&loaded), ["bogus"]);
    let message = loaded.warnings[0].to_string();
    assert!(
        message.contains("unknown band `bogus` for `bands.tsx`"),
        "{message}"
    );
}

#[test]
fn malformed_values_are_config_errors() {
    let cases = [
        ("[bands]\ncyclomatic = [5]\n", "two integers"),
        ("[bands]\ncyclomatic = 5\n", "two integers"),
        ("[bands]\ncyclomatic = [-1, 5]\n", "two integers"),
        ("cut = \"x\"\n", "must be a number"),
        ("[rules]\nnpath = \"yes\"\n", "true or false"),
        ("[clones]\nmin_size = 1.5\n", "must be an integer"),
        (
            "[reimplementation]\nthreshold = \"x\"\n",
            "must be a number",
        ),
        ("bands = 5\n", "must be a table"),
        ("ignore = \"vendor/\"\n", "array of strings"),
        ("cut = \n", "c.toml"),
        // A number outside its domain would switch a reading off or on wholesale.
        ("cut = -0.5\n", "0 or more"),
        ("cut = nan\n", "0 or more"),
        ("[clones]\nthreshold = 2\n", "between 0 and 1"),
        ("[clones]\nlibrary_threshold = -1\n", "between 0 and 1"),
        ("[reimplementation]\nthreshold = 1.1\n", "between 0 and 1"),
        ("[clones]\nradius_factor = -0.5\n", "non-negative"),
        ("[clones]\nradius_factor = inf\n", "non-negative"),
        // A band whose warn is above its high reads high for values it calls ok.
        ("[bands]\nnesting_depth = [9, 2]\n", "warn at or below high"),
        ("[bands]\nlow_cohesion = [7, 5]\n", "warn at or below high"),
        ("[bands.tsx]\nfunction_length = [5]\n", "two integers"),
        // A corpus metric is scored across languages, so one language's band cannot apply.
        ("[bands.tsx]\nhub = [1, 2]\n", "per-unit"),
    ];
    for (toml, fragment) in cases {
        let message = load_error(toml);
        assert!(message.contains(fragment), "{toml:?}: {message}");
    }
}

#[test]
fn the_source_limits_are_configured_at_the_top_level() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(Config::default().source_limits(), SourceLimits::default());
    assert_eq!(SourceLimits::default().max_file_bytes, 5_000_000);
    assert!(!SourceLimits::default().scan_generated);
    let text = "scan_generated = true\nmax_file_bytes = 1000\n";
    let config = load(root.path(), text).config;
    let limits = SourceLimits {
        scan_generated: true,
        max_file_bytes: 1000,
        ..SourceLimits::default()
    };
    assert_eq!(config.source_limits(), limits);
    let shown = config.to_toml();
    assert!(shown.contains("scan_generated = true"), "{shown}");
    assert!(shown.contains("max_file_bytes = 1000"), "{shown}");
    let back = Config::from_toml(&shown, &root.path().join("c.toml")).unwrap();
    assert_eq!(back.config.source_limits(), limits);
    assert!(load_error("scan_generated = 1\n").contains("scan_generated"));
    assert!(!SourceLimits::default().scan_vendored);
    let config = load(root.path(), "scan_vendored = true\n").config;
    assert!(config.source_limits().scan_vendored);
    let shown = config.to_toml();
    assert!(shown.contains("scan_vendored = true"), "{shown}");
    assert!(load_error("scan_vendored = 1\n").contains("scan_vendored"));
    assert!(load_error("max_file_bytes = -1\n").contains("max_file_bytes"));
}

#[test]
fn a_top_level_tests_key_reads_its_patterns() {
    let root = tempfile::tempdir().unwrap();
    let config = load(root.path(), "tests = [\"*-spec-support.*\"]\n").config;
    assert_eq!(config.tests(), ["*-spec-support.*"]);
    assert!(config.to_toml().contains("tests = [\"*-spec-support.*\"]"));
}

#[test]
fn a_tests_pattern_that_does_not_compile_is_an_error() {
    let message = load_error("tests = [\"a[\"]\n");
    assert!(message.contains("`tests`"), "{message}");
    assert!(message.contains("a["), "{message}");
}

#[test]
fn a_top_level_ignore_excludes_paths_from_collection() {
    let root = tempfile::tempdir().unwrap();
    write(&root.path().join("vendor/v.jl"), "f() = 1\n");
    write(&root.path().join("m.jl"), "g() = 1\n");
    let config = load(root.path(), "ignore = [\"vendor/\"]\n").config;
    assert_eq!(config.ignore(), ["vendor/"]);
    let set = IgnoreSet::new(config.ignore()).unwrap();
    let corpus = CorpusWalk::new(&set, &SourceLimits::default(), &TestGrammars::new())
        .collect(&[root.path()])
        .unwrap();
    assert_eq!(corpus.files, [root.path().join("m.jl")]);
}

#[test]
fn an_explicit_ignore_adds_to_the_configured_patterns() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(dir.path(), "ignore = [\"vendor/\"]\n")
        .config
        .with_overrides(&Overrides {
            ignore: vec!["gen.jl".to_owned()],
            ..Overrides::default()
        });
    assert_eq!(config.ignore(), ["vendor/", "gen.jl"]);
}

#[test]
fn a_retuned_band_keeps_a_rules_unit_scope() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(dir.path(), "[bands]\nfunction_length = [10, 20]\n").config;
    let rules = resolve_rules(&config, Some(&LuaHost::default())).unwrap();
    let len = rules
        .iter()
        .find(|r| r.name() == "function_length")
        .unwrap();
    assert_eq!(len.kind(), RuleKind::Scalar { band: (10, 20) });
    assert_eq!(len.scope(), UnitScope::Callable);
}

#[test]
fn the_fingerprint_follows_the_resolved_config() {
    let dir = tempfile::tempdir().unwrap();
    let a = load(dir.path(), "[bands]\nhub = [1, 2]\n").config;
    let b = load(dir.path(), "[bands]\nhub = [1, 2]\n").config;
    let c = load(dir.path(), "[bands]\nhub = [1, 3]\n").config;
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_ne!(a.fingerprint(), c.fingerprint());
    assert_ne!(a.fingerprint(), Config::default().fingerprint());
}

// --- [libraries] ---------------------------------------------------------------------

#[test]
fn a_library_derives_its_name_from_its_root() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("IterTools/src");
    let ext = dir.path().join("IterTools/ext");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&ext).unwrap();
    assert_eq!(
        Library::from_roots(&[&src], Vec::new()).unwrap().name(),
        "IterTools"
    );
    assert_eq!(
        Library::from_roots(&[&ext], Vec::new()).unwrap().name(),
        "ext"
    );
    assert_eq!(
        Library::new("Named", &[&src], Vec::new()).unwrap().name(),
        "Named"
    );
    assert_eq!(
        Library::new("Named", &[&src, &ext], Vec::new())
            .unwrap()
            .roots(),
        [src, ext]
    );
}

#[test]
fn a_library_resolves_and_validates_its_roots() {
    // A relative root resolves against the process directory, the crate root under test.
    let here = Library::new("here", &["src/../src"], Vec::new()).unwrap();
    let root = &here.roots()[0];
    assert!(root.is_absolute());
    assert_eq!(root, &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));

    let dir = tempfile::tempdir().unwrap();
    assert!(Library::from_roots(&[dir.path().join("missing")], Vec::new()).is_err());
    let file = dir.path().join("f.jl");
    write(&file, "f() = 1\n");
    assert!(Library::from_roots(&[&file], Vec::new()).is_err());
    let none: [&Path; 0] = [];
    assert!(Library::from_roots(&none, Vec::new()).is_err());
}

#[test]
fn config_reads_libraries_tables() {
    let dir = tempfile::tempdir().unwrap();
    let one = dir.path().join("one/src");
    let two = dir.path().join("two/src");
    fs::create_dir_all(&one).unwrap();
    fs::create_dir_all(&two).unwrap();
    let config = load(
        dir.path(),
        "[libraries.One]\npath = \"one/src\"\n\n\
         [libraries.Both]\npaths = [\"one/src\", \"two/src\"]\nignore = [\"gen.jl\"]\n",
    )
    .config;
    let libs = config.libraries();
    // Sorted by name, and relative paths resolve against the config file's own directory.
    assert_eq!(libs[0].name(), "Both");
    assert_eq!(libs[0].roots(), [one.clone(), two]);
    assert_eq!(libs[0].ignore(), ["gen.jl"]);
    assert_eq!(libs[1].name(), "One");
    assert_eq!(libs[1].roots(), [one]);
}

#[test]
fn a_library_glob_expands_across_a_version_slug() {
    let dir = tempfile::tempdir().unwrap();
    let slug = dir.path().join("depot/IterTools/A1b2C/src");
    fs::create_dir_all(&slug).unwrap();
    write(&dir.path().join("depot/IterTools/notes.txt/src"), "");
    let config = load(
        dir.path(),
        "[libraries.IterTools]\npath = \"depot/IterTools/*/src\"\n",
    )
    .config;
    assert_eq!(config.libraries()[0].roots(), [slug]);
}

#[test]
fn a_library_path_matching_nothing_is_an_error() {
    let message = load_error("[libraries.Gone]\npath = \"depot/*/src\"\n");
    assert!(message.contains("matched no directory"), "{message}");
    let message = load_error("[libraries.Deep]\npath = \"depot/**/src\"\n");
    assert!(message.contains("not `**`"), "{message}");
    let message = load_error("[libraries.Empty]\nignore = []\n");
    assert!(message.contains("needs a `path` or `paths`"), "{message}");
}

#[test]
fn an_unknown_library_key_warns_and_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    let loaded = load(dir.path(), "[libraries.One]\npath = \"src\"\ndepth = 3\n");
    assert_eq!(warned(&loaded), ["depth"]);
    assert_eq!(loaded.config.libraries()[0].name(), "One");
}

#[test]
fn rules_toggle_each_cross_corpus_pass() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(
        dir.path(),
        "[rules]\nlibrary_near_duplicate = false\nlibrary_duplicate = true\n",
    );
    assert_eq!(loaded.warnings, [] as [deadhead_core::ConfigWarning; 0]);
    assert!(!loaded.config.rules()["library_near_duplicate"]);
}

// --- [patterns] ----------------------------------------------------------------------

#[test]
fn pattern_declarations_parse_into_specs() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(
        dir.path(),
        "[patterns.magic_number]\nmessage = \"unnamed numeric literal\"\nkind = \"scalar\"\n\
         band = [3, 6]\nscope = \"callable\"\n\n\
         [patterns.abstract_field]\nmessage = \"field typed Any forces a boxed load\"\n\n\
         [patterns.empty_catch_binding]\nmessage = \"catch with no binding\"\n\
         severity = \"high\"\nguard = true\n",
    )
    .config;
    let specs = config.patterns();
    let names: Vec<_> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["abstract_field", "empty_catch_binding", "magic_number"]
    );
    assert_eq!(specs[0].message, "field typed Any forces a boxed load");
    assert_eq!(specs[0].severity, Band::Warn);
    assert_eq!(specs[0].kind, PatternKind::Flag);
    assert!(!specs[0].guard);
    assert_eq!(specs[0].scope, UnitScope::Any);
    assert_eq!(specs[1].severity, Band::High);
    assert!(specs[1].guard);
    assert_eq!(specs[2].kind, PatternKind::Scalar { band: (3, 6) });
    assert_eq!(specs[2].scope, UnitScope::Callable);
}

#[test]
fn pattern_declarations_reject_malformed_tables() {
    let cases = [
        ("[patterns.a]\n", "message"),
        (
            "[patterns.a]\nmessage = \"m\"\nseverity = \"critical\"\n",
            "severity",
        ),
        ("[patterns.a]\nmessage = \"m\"\nkind = \"vector\"\n", "kind"),
        ("[patterns.a]\nmessage = \"m\"\nband = [1, 2]\n", "band"),
        ("[patterns.a]\nmessage = \"m\"\nkind = \"scalar\"\n", "band"),
        (
            "[patterns.a]\nmessage = \"m\"\nkind = \"scalar\"\nband = [0, 2]\n",
            "1",
        ),
        ("[patterns.a]\nmessage = \"m\"\nguard = \"yes\"\n", "guard"),
        ("[patterns.a]\nmessage = \"m\"\nscope = 1\n", "scope"),
    ];
    for (toml, needle) in cases {
        let message = load_error(toml);
        assert!(message.contains(needle), "{toml:?}: {message}");
    }
}

#[test]
fn pattern_declarations_warn_on_an_unknown_key() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(dir.path(), "[patterns.a]\nmessage = \"m\"\nnonsense = 1\n");
    assert_eq!(warned(&loaded), ["nonsense"]);
    assert_eq!(loaded.config.patterns()[0].name, "a");
}

#[test]
fn a_pattern_rule_is_nameable_under_bands_and_rules() {
    let dir = tempfile::tempdir().unwrap();
    // Declared after the tables naming it in the file: patterns apply first regardless.
    let loaded = load(
        dir.path(),
        "[bands]\nmagic_number = [2, 3]\n[rules]\nmagic_number = false\nlint = false\n\
         [patterns.magic_number]\nmessage = \"unnamed literal\"\nkind = \"scalar\"\n\
         band = [50, 99]\n[patterns.lint]\nmessage = \"m\"\n",
    );
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.config.bands()["magic_number"], (2, 3));
    assert!(!loaded.config.rules()["lint"]);
    // A flag pattern carries no band, so naming it under [bands] warns.
    let loaded = load(
        dir.path(),
        "[bands]\nlint = [2, 3]\n[patterns.lint]\nmessage = \"m\"\n",
    );
    assert_eq!(warned(&loaded), ["lint"]);
}

#[test]
fn patterns_dir_resolves_against_its_config_file() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Config::default().patterns_dir(), None);
    let config = load(dir.path(), "patterns_dir = \"lint/./queries/../queries\"\n").config;
    assert_eq!(
        config.patterns_dir(),
        Some(dir.path().join("lint/queries").as_path())
    );
}

// --- [scripts] -----------------------------------------------------------------------

#[test]
fn script_declarations_parse_into_specs() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("lint/depth.lua"),
        "return { layout = 3 }\n",
    );
    write(
        &dir.path().join("lint/todo.lua"),
        "-- todo\nreturn { layout = 3 }\n",
    );
    let f = dir.path().join("sub/c.toml");
    write(
        &f,
        "[scripts.my_depth]\nscript = \"../lint/depth.lua\"\nkind = \"scalar\"\n\
         band = [3, 6]\nscope = \"callable\"\n\n\
         [scripts.todo_left]\nscript = \"../lint/todo.lua\"\nseverity = \"high\"\n\n\
         [scripts.quiet]\nscript = \"../lint/todo.lua\"\n",
    );
    let config = Config::load(&[&f]).unwrap().config;
    let specs = config.scripts();
    let names: Vec<_> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["my_depth", "quiet", "todo_left"]);
    assert_eq!(specs[0].kind, RuleKind::Scalar { band: (3, 6) });
    assert_eq!(specs[0].scope, UnitScope::Callable);
    assert_eq!(specs[0].path, dir.path().join("lint/depth.lua"));
    assert_eq!(specs[0].hash, blake3::hash(b"return { layout = 3 }\n"));
    assert_eq!(&*specs[0].source, "return { layout = 3 }\n");
    assert_eq!(specs[0].origin, f);
    assert_eq!(
        specs[1].kind,
        RuleKind::Flag {
            severity: Band::Warn
        }
    );
    assert_eq!(specs[1].scope, UnitScope::Any);
    assert_eq!(
        specs[2].kind,
        RuleKind::Flag {
            severity: Band::High
        }
    );
}

/// Asserts each `(toml, needle)` case fails to load with an error naming `needle`.
fn assert_script_declarations_rejected(cases: &[(&str, &str)]) {
    for &(toml, needle) in cases {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("s.lua"), "return { layout = 3 }\n");
        let f = dir.path().join("c.toml");
        write(&f, toml);
        let message = Config::load(&[f]).unwrap_err().to_string();
        assert!(message.contains(needle), "{toml:?}: {message}");
    }
}

#[test]
fn script_declarations_reject_a_missing_script_or_a_bad_kind_band_or_severity() {
    assert_script_declarations_rejected(&[
        ("[scripts.a]\nkind = \"flag\"\n", "script"),
        ("[scripts.a]\nscript = \"missing.lua\"\n", "missing.lua"),
        ("[scripts.a]\nscript = \"s.lua\"\nkind = \"pass\"\n", "kind"),
        (
            "[scripts.a]\nscript = \"s.lua\"\nseverity = \"loud\"\n",
            "severity",
        ),
        ("[scripts.a]\nscript = \"s.lua\"\nband = [1, 2]\n", "band"),
        (
            "[scripts.a]\nscript = \"s.lua\"\nkind = \"scalar\"\n",
            "band",
        ),
        (
            "[scripts.a]\nscript = \"s.lua\"\nkind = \"scalar\"\nband = [1, 2]\nseverity = \"high\"\n",
            "severity",
        ),
    ]);
}

#[test]
fn script_declarations_reject_a_bad_stage_or_a_key_its_stage_forbids() {
    assert_script_declarations_rejected(&[
        ("[scripts.a]\nscript = \"s.lua\"\nscope = 1\n", "scope"),
        (
            "[scripts.a]\nscript = \"s.lua\"\nstage = \"late\"\n",
            "stage",
        ),
        (
            "[scripts.a]\nscript = \"s.lua\"\nstage = \"corpus\"\nscope = \"callable\"\n",
            "scope",
        ),
        (
            "[scripts.a]\nscript = \"s.lua\"\nstage = \"predicate\"\nscope = \"any\"\n",
            "scope",
        ),
        (
            "[scripts.a]\nscript = \"s.lua\"\nstage = \"predicate\"\nkind = \"flag\"\n",
            "kind",
        ),
        (
            "[scripts.a]\nscript = \"s.lua\"\nstage = \"predicate\"\nseverity = \"high\"\n",
            "severity",
        ),
    ]);
}

#[test]
fn script_declarations_reject_a_malformed_or_taken_name() {
    assert_script_declarations_rejected(&[
        ("[scripts.\"a-b\"]\nscript = \"s.lua\"\n", "a-b"),
        ("[scripts.cyclomatic]\nscript = \"s.lua\"\n", "cyclomatic"),
        ("[scripts.hub]\nscript = \"s.lua\"\n", "hub"),
        (
            "[patterns.p]\nmessage = \"m\"\n[scripts.p]\nscript = \"s.lua\"\n",
            "`p`",
        ),
    ]);
}

#[test]
fn script_declarations_warn_on_an_unknown_key() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return {}\n");
    let loaded = load(
        dir.path(),
        "[scripts.a]\nscript = \"s.lua\"\nnonsense = 1\n",
    );
    assert_eq!(warned(&loaded), ["nonsense"]);
    assert_eq!(loaded.config.scripts()[0].name, "a");
}

#[test]
fn a_script_rule_is_nameable_under_bands_and_rules() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return {}\n");
    let loaded = load(
        dir.path(),
        "[bands]\ndepth = [2, 3]\n[rules]\ndepth = false\nlint = false\n\
         [scripts.depth]\nscript = \"s.lua\"\nkind = \"scalar\"\nband = [5, 9]\n\
         [scripts.lint]\nscript = \"s.lua\"\n",
    );
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.config.bands()["depth"], (2, 3));
    assert!(!loaded.config.rules()["lint"]);
    let loaded = load(
        dir.path(),
        "[bands]\nlint = [2, 3]\n[scripts.lint]\nscript = \"s.lua\"\n",
    );
    assert_eq!(warned(&loaded), ["lint"]);
}

// A corpus pass is a script declaration whose `stage` is `corpus`; it takes a flag's or a
// scalar's shape like a rule, and the default stage is the per-file one.
#[test]
fn a_corpus_stage_declares_a_corpus_pass() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return { layout = 3 }\n");
    let config = load(
        dir.path(),
        "[scripts.fan_in]\nscript = \"s.lua\"\nstage = \"corpus\"\nkind = \"scalar\"\n\
         band = [2, 4]\n[scripts.lint]\nscript = \"s.lua\"\nstage = \"file\"\n\
         [scripts.plain]\nscript = \"s.lua\"\n",
    )
    .config;
    let stages: Vec<_> = config
        .scripts()
        .iter()
        .map(|s| (s.name.as_str(), s.stage, s.kind))
        .collect();
    let warn = RuleKind::Flag {
        severity: Band::Warn,
    };
    assert_eq!(
        stages,
        [
            (
                "fan_in",
                ScriptStage::Corpus,
                RuleKind::Scalar { band: (2, 4) }
            ),
            ("lint", ScriptStage::File, warn),
            ("plain", ScriptStage::File, warn),
        ]
    );
}

// A predicate is a script declaration whose `stage` is `predicate`. It reports nothing of
// its own, so it carries no shape and is no rule `[rules]` or `[bands]` could name.
#[test]
fn a_predicate_stage_declares_a_query_predicate() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return { layout = 3 }\n");
    let loaded = load(
        dir.path(),
        "[rules]\nin_test = false\n[bands]\nin_test = [1, 2]\n\
         [scripts.in_test]\nscript = \"s.lua\"\nstage = \"predicate\"\n",
    );
    assert_eq!(warned(&loaded), ["in_test", "in_test"]);
    let spec = &loaded.config.scripts()[0];
    assert_eq!(
        (spec.name.as_str(), spec.stage),
        ("in_test", ScriptStage::Predicate)
    );
}

// Editing a script changes what a scan reports, so a config whose script text changed must
// not share a fingerprint with the one before, whatever stage the script runs at.
#[test]
fn the_fingerprint_follows_a_scripts_text() {
    for stage in ["file", "corpus", "predicate"] {
        let dir = tempfile::tempdir().unwrap();
        let text = format!("[scripts.a]\nscript = \"s.lua\"\nstage = \"{stage}\"\n");
        write(&dir.path().join("s.lua"), "return { layout = 3 }\n");
        let before = load(dir.path(), &text).config.fingerprint();
        write(
            &dir.path().join("s.lua"),
            "return { layout = 3 } -- edited\n",
        );
        let after = load(dir.path(), &text).config.fingerprint();
        assert_ne!(before, after, "{stage}");
    }
}

/// A host whose rules and passes report nothing, standing in for the Lua one.
struct StubHost;

struct Stub;

impl ScriptPass for Stub {
    fn read(
        &self,
        _: &deadhead_core::CorpusCx<'_>,
    ) -> Result<Vec<deadhead_core::PassReading>, RuleError> {
        Ok(Vec::new())
    }
}

struct StubRule(ScriptSpec);

impl Rule for StubRule {
    fn name(&self) -> &str {
        &self.0.name
    }

    fn kind(&self) -> RuleKind {
        self.0.kind
    }

    fn scope(&self) -> UnitScope {
        self.0.scope
    }

    fn measure(&self, _: &deadhead_core::RuleCx<'_>) -> Result<deadhead_core::Measure, RuleError> {
        Ok(deadhead_core::Measure::Hits(Vec::new()))
    }
}

impl ScriptHost for StubHost {
    fn rule(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError> {
        let script = scripts::shared(spec, StubRule);
        Ok(Hosted::Run(script))
    }

    fn pass(&self, _: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError> {
        Ok(Hosted::Run(Arc::new(Stub)))
    }

    fn predicate(&self, _: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError> {
        Ok(Hosted::Run(Arc::new(Holds)))
    }

    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
        LuaHost::default().bundled(name, kind)
    }
}

/// A host that declines every script whose name starts with `skip`.
struct DecliningHost;

/// `answer`'s result, unless `spec` names a script [`DecliningHost`] declines.
fn unless_declined<T>(
    spec: &ScriptSpec,
    answer: impl FnOnce() -> Result<Hosted<T>, RuleError>,
) -> Result<Hosted<T>, RuleError> {
    if spec.name.starts_with("skip") {
        Ok(Hosted::Skipped(format!("{} declined", spec.name)))
    } else {
        answer()
    }
}

impl ScriptHost for DecliningHost {
    fn rule(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError> {
        unless_declined(spec, || StubHost.rule(spec))
    }

    fn pass(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError> {
        StubHost.pass(spec)
    }

    fn predicate(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError> {
        unless_declined(spec, || StubHost.predicate(spec))
    }

    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
        LuaHost::default().bundled(name, kind)
    }
}

// A predicate script registers under its name with a `?`, over the registry the scan was
// given; a declined one is marked declined there, so a query calling it still compiles,
// and listed. With no predicate declared the given registry is shared as it is.
#[test]
fn script_predicates_register_through_the_host() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return {}\n");
    let config = load(
        dir.path(),
        "[scripts.in_test]\nscript = \"s.lua\"\nstage = \"predicate\"\n\
         [scripts.skip_me]\nscript = \"s.lua\"\nstage = \"predicate\"\n\
         [scripts.lint]\nscript = \"s.lua\"\n",
    )
    .config;
    let base = PredicateRegistry::builtin();
    let scripted = script_predicates(&config, Some(&DecliningHost), &base).unwrap();
    let registry = &scripted.registry;
    assert!(registry.get("in_test?").is_some());
    assert!(registry.get("has-ancestor?").is_some());
    assert!(registry.get("lint?").is_none() && !registry.knows("lint?"));
    assert!(registry.get("skip_me?").is_none() && registry.knows("skip_me?"));
    let declined = &registry.declined()["skip_me?"];
    assert_eq!(
        (declined.script.clone(), declined.reason.as_str()),
        (dir.path().join("s.lua"), "skip_me declined")
    );
    assert_eq!(
        scripted.skipped,
        [ScriptNote {
            rule: "skip_me".to_owned(),
            script: dir.path().join("s.lua"),
            reason: "skip_me declined".to_owned(),
            kind: ScriptNoteKind::Skipped,
        }]
    );
    let Err(err) = script_predicates(&config, None, &base) else {
        panic!("a predicate script resolved with no host");
    };
    assert!(err.to_string().contains("`#in_test?`"), "{err}");
    let plain = script_predicates(&Config::default(), None, &base).unwrap();
    assert!(Arc::ptr_eq(&plain.registry, &base));
}

// A script rule resolves like a built-in: on by default, off under [rules], its band
// replaced under [bands]. Without a host to run it, the scan cannot honour the declaration.
#[test]
fn script_rules_resolve_through_the_host() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return {}\n");
    let config = load(
        dir.path(),
        "[bands]\ndepth = [2, 3]\n[rules]\noff = false\n\
         [scripts.depth]\nscript = \"s.lua\"\nkind = \"scalar\"\nband = [5, 9]\n\
         [scripts.off]\nscript = \"s.lua\"\n[scripts.lint]\nscript = \"s.lua\"\n",
    )
    .config;
    let scripted = script_rules(&config, Some(&StubHost)).unwrap();
    assert_eq!(scripted.skipped, [] as [deadhead_core::ScriptNote; 0]);
    let got: Vec<_> = scripted
        .rules
        .iter()
        .map(|r| (r.name().to_owned(), r.kind()))
        .collect();
    assert_eq!(
        got,
        [
            ("depth".to_owned(), RuleKind::Scalar { band: (2, 3) }),
            (
                "lint".to_owned(),
                RuleKind::Flag {
                    severity: Band::Warn
                }
            ),
        ]
    );
    let Err(err) = script_rules(&config, None) else {
        panic!("a script rule resolved with no host");
    };
    let err = err.to_string();
    assert!(err.contains("`depth`") && err.contains("s.lua"), "{err}");
    assert!(
        script_rules(&Config::default(), None)
            .unwrap()
            .rules
            .is_empty()
    );
}

// A host may decline a script, and the declined rule is named with the script and the
// host's reason rather than dropped, since a rule that never ran reads as a clean scan.
#[test]
fn a_declined_script_is_listed_as_skipped() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("s.lua"), "return {}\n");
    let config = load(
        dir.path(),
        "[rules]\nskip_off = false\n[scripts.skip_me]\nscript = \"s.lua\"\n\
         [scripts.skip_off]\nscript = \"s.lua\"\n[scripts.kept]\nscript = \"s.lua\"\n",
    )
    .config;
    let scripted = script_rules(&config, Some(&DecliningHost)).unwrap();
    let names: Vec<_> = scripted.rules.iter().map(|r| r.name().to_owned()).collect();
    assert_eq!(names, ["kept"]);
    assert_eq!(
        scripted.skipped,
        [ScriptNote {
            rule: "skip_me".to_owned(),
            script: dir.path().join("s.lua"),
            reason: "skip_me declined".to_owned(),
            kind: ScriptNoteKind::Skipped,
        }]
    );
}

#[test]
fn a_printed_config_keeps_its_scripts() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("lint/s.lua"), "return {}\n");
    let config = load(
        dir.path(),
        "[rules]\nflagged = false\n\
         [scripts.depth]\nscript = \"lint/s.lua\"\nkind = \"scalar\"\nband = [5, 9]\n\
         scope = \"callable\"\n[scripts.flagged]\nscript = \"lint/s.lua\"\nseverity = \"high\"\n\
         [scripts.pass]\nscript = \"lint/s.lua\"\nstage = \"corpus\"\n\
         [scripts.pred]\nscript = \"lint/s.lua\"\nstage = \"predicate\"\n",
    )
    .config;
    let text = config.to_toml();
    let table: toml::Table = text.parse().unwrap();
    assert_eq!(table["rules"]["depth"].as_bool(), Some(true));
    assert!(table["rules"].get("pred").is_none(), "{text}");
    assert_eq!(table["rules"]["flagged"].as_bool(), Some(false));
    let back = Config::from_toml(&text, &dir.path().join("elsewhere/printed.toml")).unwrap();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    let shape = |c: &Config| -> Vec<_> {
        c.scripts()
            .iter()
            .map(|s| {
                let path = s.path.clone();
                (s.name.clone(), s.kind, s.scope, s.stage, path, s.hash)
            })
            .collect()
    };
    assert_eq!(shape(&back.config), shape(&config));
    assert_eq!(back.config.to_toml(), text);
}

// --- [languages] ---------------------------------------------------------------------

/// A queries directory holding `<name>.scm`, copied from the bundled Python query.
fn queries_dir(dir: &Path, name: &str) -> PathBuf {
    let q = dir.join("queries");
    write(
        &q.join(format!("{name}.scm")),
        include_str!("../../../deadhead-grammars/queries/python.scm"),
    );
    q
}

#[test]
fn a_language_registers_from_a_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let q = queries_dir(dir.path(), "mylang");
    let config = load(
        dir.path(),
        &format!(
            "[languages.mylang]\nextensions = [\".MyPy\"]\ngrammar = \"python\"\nqueries = {:?}\n",
            q.display().to_string()
        ),
    )
    .config;
    let spec = &config.languages()["mylang"];
    assert_eq!(spec.grammar, "python");
    assert_eq!(spec.queries, q);
    assert_eq!(spec.extensions, ["mypy"]);

    let base = TestGrammars::new();
    let profiles = resolve_profiles(&config, &base).unwrap();
    assert_eq!(profiles.for_path("a.mypy".as_ref()).unwrap().name, "mylang");
    assert_eq!(profiles.for_path("a.jl".as_ref()).unwrap().name, "julia");
    assert!(profiles.language("mylang").is_some());
    // The base registry does not know the extension, so nothing leaked into it.
    assert!(base.for_path("a.mypy".as_ref()).is_none());
}

#[test]
fn a_language_queries_path_resolves_against_its_config() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(dir.path(), "[languages.python]\nqueries = \"q\"\n").config;
    let spec = &config.languages()["python"];
    assert_eq!(spec.queries, dir.path().join("q"));
    // The grammar defaults to the language's own name.
    assert_eq!(spec.grammar, "python");
}

#[test]
fn a_language_overrides_a_builtin_of_the_same_name() {
    let dir = tempfile::tempdir().unwrap();
    let q = queries_dir(dir.path(), "python");
    write(
        &q.join("python.scopes.scm"),
        "(identifier) @local.reference\n",
    );
    let config = load(
        dir.path(),
        &format!(
            "[languages.python]\nqueries = {:?}\n",
            q.display().to_string()
        ),
    )
    .config;
    let base = TestGrammars::new();
    let profiles = resolve_profiles(&config, &base).unwrap();
    // The override keeps the extensions the built-in claims and reads its own queries.
    let python = profiles.for_path("a.py".as_ref()).unwrap();
    assert_eq!(
        python.scopes.as_deref(),
        Some("(identifier) @local.reference\n")
    );
    assert_ne!(
        base.language("python").unwrap().scopes.as_deref(),
        Some("(identifier) @local.reference\n")
    );
}

#[test]
fn a_language_naming_a_grammar_directory_is_an_error() {
    for grammar in [
        "/nonexistent",
        "./grammars/zig",
        "~/tree-sitter-zig",
        "a\\b",
    ] {
        let message = load_error(&format!(
            "[languages.zig]\ngrammar = {grammar:?}\nqueries = \"q\"\n"
        ));
        assert!(message.contains("compiled in"), "{grammar}: {message}");
    }
    // A bare name deadhead does not ship errors when the registry is resolved.
    let dir = tempfile::tempdir().unwrap();
    let config = load(
        dir.path(),
        "[languages.zig]\ngrammar = \"zig\"\nqueries = \"q\"\n",
    )
    .config;
    let err = resolve_profiles(&config, &TestGrammars::new()).unwrap_err();
    assert!(err.to_string().contains("does not ship"), "{err}");
}

#[test]
fn a_language_table_rejects_malformed_values_and_warns_on_unknown_keys() {
    assert!(load_error("[languages.mylang]\nextensions = [\"mypy\"]\n").contains("queries"));
    assert!(
        load_error("[languages.mylang]\nextensions = [1]\ngrammar = \"python\"\nqueries = \"q\"\n")
            .contains("array of strings")
    );
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(
        dir.path(),
        "[languages.mylang]\ngrammar = \"python\"\nqueries = \"q\"\nbogus = 1\n",
    );
    assert_eq!(warned(&loaded), ["bogus"]);
    assert!(loaded.config.languages().contains_key("mylang"));
}

#[test]
fn a_missing_language_query_is_an_error_when_resolved() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(
        dir.path(),
        "[languages.mylang]\ngrammar = \"python\"\nqueries = \"nowhere\"\n",
    )
    .config;
    let err = resolve_profiles(&config, &TestGrammars::new()).unwrap_err();
    assert!(err.to_string().contains("mylang.scm"), "{err}");
}

// --- Printing the resolved config ------------------------------------------------------

#[test]
fn the_default_config_prints_every_effective_band_and_rule() {
    let text = Config::default().to_toml();
    let table: toml::Table = text.parse().unwrap();
    assert_eq!(table["cut"].as_float(), Some(0.95));
    let bands = table["bands"].as_table().unwrap();
    let defaults = Config::default();
    for (name, printed) in bands {
        let (warn, high) = defaults.band(name).unwrap();
        let expected = [warn, high].map(|b| i64::try_from(b).unwrap());
        assert_eq!(*printed, toml::Value::from(expected.to_vec()), "{name}");
    }
    for name in ["cyclomatic", "npath"].into_iter().chain(RELATIONAL_BANDS) {
        assert!(bands.contains_key(name), "{name} missing from {text}");
    }
    let rules = table["rules"].as_table().unwrap();
    assert_eq!(rules["empty_catch"].as_bool(), Some(true));
    assert_eq!(rules["npath"].as_bool(), Some(false));
    assert_eq!(
        table["clones"]["min_size"].as_integer(),
        i64::try_from(DEFAULT_MIN_SIZE).ok()
    );
    assert!(table.contains_key("reimplementation"));
}

#[test]
fn a_printed_config_reads_back_as_the_same_config() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("dep/src")).unwrap();
    let loaded = load(
        dir.path(),
        "cut = 0.9\nignore = [\"gen/**\"]\npatterns_dir = \"pats\"\n\
         [bands]\ncyclomatic = [3, 7]\nhub = [2, 9]\nmy_count = [2, 4]\n\
         [bands.tsx]\nfunction_length = [80, 150]\n\
         [rules]\nnpath = true\nempty_catch = false\nreimplementation = true\n\
         [clones]\nmin_size = 40\nthreshold = 0.8\n\
         [reimplementation]\nthreshold = 0.5\n\
         [unreferenced]\nroots = [\"main\"]\n\
         [low_cohesion]\nmin_units = 3\nmin_lines = 20\n\
         [languages.julia]\nqueries = \"q\"\n\
         [libraries.Dep]\npath = \"dep/src\"\nignore = [\"x.jl\"]\n\
         [patterns.no_eval]\nmessage = \"no eval\"\nseverity = \"high\"\nguard = true\n\
         [patterns.my_count]\nmessage = \"count\"\nkind = \"scalar\"\nband = [1, 3]\n\
         scope = \"callable\"\n",
    );
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let config = loaded.config;
    let text = config.to_toml();
    let back = Config::from_toml(&text, &dir.path().join("printed.toml")).unwrap();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    let back = back.config;
    assert_eq!(back.to_toml(), text);
    assert!((back.cut() - config.cut()).abs() < f64::EPSILON);
    assert_eq!(back.relational(), config.relational());
    assert_eq!(back.language_bands(), config.language_bands());
    assert_eq!(back.clones(), config.clones());
    assert!((back.reimpl_threshold() - config.reimpl_threshold()).abs() < f64::EPSILON);
    assert_eq!(back.languages(), config.languages());
    assert_eq!(back.patterns(), config.patterns());
    assert_eq!(back.patterns_dir(), config.patterns_dir());
    assert_eq!(back.libraries(), config.libraries());
    assert_eq!(back.ignore(), config.ignore());
    assert_eq!(back.unreferenced_roots(), config.unreferenced_roots());
    assert_eq!(back.cohesion_floor(), config.cohesion_floor());
    assert_eq!(back.rules().get("reimplementation"), Some(&true));
    let bands = |c: &Config| -> Vec<(String, RuleKind)> {
        resolve_rules(c, Some(&LuaHost::default()))
            .unwrap()
            .iter()
            .map(|r| (r.name().to_owned(), r.kind()))
            .collect()
    };
    assert_eq!(bands(&back), bands(&config));
}

// A message states the limit a finding crossed, so the band it reads is the one the scan
// judged against: an override wins, a relational metric reads its own table, and a flag has
// none to state.
#[test]
fn a_metric_band_reads_the_override_else_the_default() {
    let config = Config::from_toml(
        "[bands]\ncognitive_complexity = [10, 30]\nlow_cohesion = [3, 5]\n",
        Path::new("/w/.deadhead.toml"),
    )
    .unwrap()
    .config;
    assert_eq!(config.band("cognitive_complexity"), Some((10, 30)));
    let cyclomatic = BUILTIN_RULES.iter().find(|r| r.name() == "cyclomatic");
    match cyclomatic.unwrap().kind() {
        RuleKind::Scalar { band } => assert_eq!(config.band("cyclomatic"), Some(band)),
        RuleKind::Flag { .. } => panic!("cyclomatic is a flag"),
    }
    assert_eq!(config.band("low_cohesion"), Some((3, 5)));
    let defaults = Config::default();
    assert_eq!(
        defaults.band("low_cohesion"),
        Some(defaults.relational().low_cohesion)
    );
    assert_eq!(config.band("empty_catch"), None);
    assert_eq!(config.band("duplicate"), None);
}

#[test]
fn scan_gitignored_is_off_by_default_and_configured_at_the_top_level() {
    let root = tempfile::tempdir().unwrap();
    assert!(!SourceLimits::default().scan_gitignored);
    let config = load(root.path(), "scan_gitignored = true\n").config;
    assert!(config.source_limits().scan_gitignored);
    let shown = config.to_toml();
    assert!(shown.contains("scan_gitignored = true"), "{shown}");
    assert!(load_error("scan_gitignored = 1\n").contains("scan_gitignored"));
}
