use std::path::{Path, PathBuf};
use std::sync::Arc;

use deadhead_core::{
    Band, CompiledLanguage, Config, DirectiveScope, FileDigest, LanguageProfile, Measure,
    PatternCx, PredicateRegistry, Rule, RuleCx, RuleError, RuleKind, RuleSet, ScanRules, UnitScope,
    build_pattern_queries, builtin_rules, corpus_symbols, digest_file, digest_reference,
};
use deadhead_lua::LuaHost;

const JULIA_QUERY: &str = include_str!("../../../deadhead-grammars/queries/julia.scm");
const PYTHON_QUERY: &str = include_str!("../../../deadhead-grammars/queries/python.scm");

fn julia() -> &'static CompiledLanguage {
    compiled(
        "julia",
        "jl",
        tree_sitter_julia::LANGUAGE.into(),
        JULIA_QUERY,
    )
}

fn python() -> &'static CompiledLanguage {
    compiled(
        "python",
        "py",
        tree_sitter_python::LANGUAGE.into(),
        PYTHON_QUERY,
    )
}

fn compiled(
    name: &'static str,
    extension: &'static str,
    language: tree_sitter::Language,
    query: &'static str,
) -> &'static CompiledLanguage {
    crate::support::queries::compiled(LanguageProfile::new(name, &[extension], language, query))
}

fn digest(lang: &CompiledLanguage, path: &str, src: &[u8], config: u64) -> FileDigest {
    digest_file(
        lang,
        ScanRules {
            config,
            ..ScanRules::default()
        },
        Path::new(path),
        src,
    )
    .unwrap()
}

#[test]
fn digest_holds_the_flat_tree_index_and_source() {
    let src = b"function f(x)\n    x + 1\nend\ng(y) = y\n";
    let d = digest(julia(), "src/a.jl", src, 0);
    assert_eq!(d.path(), Path::new("src/a.jl"));
    assert_eq!(d.language(), "julia");
    assert_eq!(d.source(), std::str::from_utf8(src).unwrap());
    assert_eq!(d.hash(), blake3::hash(src));
    assert_eq!(d.tree().kind_name(d.tree().root()), "source_file");
    let lines: Vec<_> = d
        .index()
        .units()
        .iter()
        .map(|u| (u.firstline(), u.lastline()))
        .collect();
    assert_eq!(lines, [(1, 3), (4, 4)]);
}

#[test]
fn digest_key_follows_content_and_language_not_path() {
    let (jl, py) = (julia(), python());
    let a = digest(jl, "a.jl", b"x = 1\n", 0);
    let b = digest(jl, "b/c.jl", b"x = 1\n", 0);
    let c = digest(jl, "a.jl", b"x = 2\n", 0);
    let d = digest(py, "a.py", b"x = 1\n", 0);
    assert_eq!(a.key(), b.key());
    assert_ne!(a.key(), c.key());
    assert_ne!(a.key(), d.key());
}

#[test]
fn digest_key_follows_the_config_fingerprint() {
    let jl = julia();
    let defaults = Config::default().fingerprint();
    let tuned = Config::from_toml("[bands]\ncyclomatic = [1, 2]\n", Path::new("c.toml"))
        .unwrap()
        .config
        .fingerprint();
    let a = digest(jl, "a.jl", b"x = 1\n", defaults);
    let b = digest(jl, "a.jl", b"x = 1\n", tuned);
    assert_eq!(a.key().config, defaults);
    assert_ne!(a.key(), b.key());
}

// A config names a query file by path, so the key reads the text the file holds: an edit
// to a language's queries or to a pattern rule's query re-digests, a move does not.
#[test]
fn digest_key_follows_the_query_text() {
    let lang: tree_sitter::Language = tree_sitter_julia::LANGUAGE.into();
    let edited = format!("{JULIA_QUERY}\n; edited\n");
    let profile = LanguageProfile::new("julia", &["jl"], lang, edited);
    let edited = CompiledLanguage::new(profile).unwrap();
    let a = digest(julia(), "a.jl", b"x = 1\n", 0);
    assert_eq!(a.key(), digest(julia(), "a.jl", b"x = 1\n", 0).key());
    assert_ne!(a.key(), digest(&edited, "a.jl", b"x = 1\n", 0).key());
}

#[test]
fn digest_key_follows_the_pattern_query_text() {
    let config = Config::from_toml("[patterns.hit]\nmessage = \"m\"\n", Path::new("c.toml"))
        .unwrap()
        .config;
    let with_patterns = |text: &str, dir: &str| {
        let root = tempfile::TempDir::new().unwrap();
        let dir = root.path().join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("julia.patterns.scm"), text).unwrap();
        let jl = CompiledLanguage::new(julia().profile().clone()).unwrap();
        let cx = PatternCx {
            specs: config.patterns(),
            registry: &PredicateRegistry::builtin(),
        };
        let queries = build_pattern_queries(jl.profile(), &[dir], cx).unwrap();
        digest(&jl.with_patterns(queries), "a.jl", b"x = 1\n", 0)
    };
    let a = with_patterns("((identifier) @hit)", "one");
    assert_eq!(a.key(), with_patterns("((identifier) @hit)", "two").key());
    assert_ne!(
        a.key(),
        with_patterns("((identifier) @hit)\n; edited", "one").key()
    );
    assert_ne!(a.key(), digest(julia(), "a.jl", b"x = 1\n", 0).key());
}

/// A flag rule standing in for a script: it carries the script's content hash and fails
/// when `fails` is set.
struct Scripted {
    hash: blake3::Hash,
    fails: bool,
}

impl Rule for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn kind(&self) -> RuleKind {
        RuleKind::Flag {
            severity: Band::Warn,
        }
    }

    fn scope(&self) -> UnitScope {
        UnitScope::Any
    }

    fn script_hash(&self) -> Option<blake3::Hash> {
        Some(self.hash)
    }

    fn measure(&self, _: &RuleCx<'_>) -> Result<Measure, RuleError> {
        if self.fails {
            return Err(RuleError::Script {
                rule: self.name().to_owned(),
                script: PathBuf::from("rules/scripted.lua"),
                message: "attempt to index a nil value".to_owned(),
            });
        }
        Ok(Measure::Hits(Vec::new()))
    }
}

fn scripted(source: &str, fails: bool) -> RuleSet {
    vec![Arc::new(Scripted {
        hash: blake3::hash(source.as_bytes()),
        fails,
    })]
}

// Editing a script changes what its rule reads, so a digest taken under the old script must
// never answer for the new one, even under the same config fingerprint.
#[test]
fn digest_key_follows_the_rules_script_hashes() {
    let jl = julia();
    let key = |rules: &RuleSet| {
        digest_file(
            jl,
            ScanRules {
                config: 7,
                ..ScanRules::measuring(rules)
            },
            Path::new("a.jl"),
            b"x = 1\n",
        )
        .unwrap()
        .key()
        .clone()
    };
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let builtin = key(&rules);
    // The flags bundled as scripts key a digest by their scripts too.
    let bundled: Vec<_> = rules.iter().filter_map(|r| r.script_hash()).collect();
    assert_ne!(bundled, [] as [blake3::Hash; 0]);
    assert_eq!(builtin.scripts, bundled);
    let one = key(&scripted("return 1", false));
    let edited = key(&scripted("return 2", false));
    assert_eq!(one.scripts, [blake3::hash(b"return 1")]);
    assert_ne!(one, edited);
    assert_ne!(one, builtin);
}

// A failing rule stops the digest, and the message names the file as well as the rule and
// the script the rule's own error carries.
#[test]
fn a_failing_rule_names_the_file_the_rule_and_the_script() {
    let err = digest_file(
        julia(),
        ScanRules::measuring(&scripted("", true)),
        Path::new("src/a.jl"),
        b"x = 1\n",
    )
    .unwrap_err()
    .to_string();
    for part in ["src/a.jl", "`scripted`", "rules/scripted.lua", "nil value"] {
        assert!(err.contains(part), "{err}");
    }
}

// Dendro.jl reads a file whatever its encoding, so a Latin-1 comment must not take the
// file out of the scan. Invalid bytes read as U+FFFD; each line keeps its number.
#[test]
fn digest_reads_source_that_is_not_utf8() {
    let src = b"# caf\xe9\nfunction f(x)\n    x\nend\n";
    let d = digest(julia(), "latin1.jl", src, 0);
    assert_eq!(d.hash(), blake3::hash(src));
    assert!(d.source().contains("caf\u{fffd}"));
    let lines: Vec<_> = d
        .index()
        .units()
        .iter()
        .map(deadhead_core::Unit::firstline)
        .collect();
    assert_eq!(lines, [2]);
}

// The corpus stages read a file's rule readings and directives from its digest, never
// from a native tree, so both are taken while the tree exists.
#[test]
fn digest_holds_rule_readings_and_directives() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let src = b"# deadhead-ignore-file: cyclomatic, no_such_metric\nfunction f(a, b)\n    a\nend\n";
    let d = digest_file(
        julia(),
        ScanRules::measuring(&rules),
        Path::new("m.jl"),
        src,
    )
    .unwrap();
    assert_eq!(d.measures().len(), rules.len());
    let k = rules
        .iter()
        .position(|r| r.name() == "parameter_count")
        .unwrap();
    assert_eq!(d.measures()[k], Measure::Units(vec![2]));
    let s = d.suppressions();
    assert_eq!(s.directives.len(), 1);
    assert_eq!(s.directives[0].scope, DirectiveScope::File);
    assert_eq!(s.warnings.len(), 1);
    assert_eq!(s.warnings[0].token, "no_such_metric");
    assert_eq!(s.warnings[0].file, "m.jl");
}

// A library file is read and never scored: its definitions and what it exports decide
// publicness, but no reference in it is resolved and no directive is read.
#[test]
fn a_reference_digest_keeps_definitions_and_resolves_no_binding() {
    let lang: tree_sitter::Language = tree_sitter_julia::LANGUAGE.into();
    let julia = CompiledLanguage::new(
        LanguageProfile::new("julia", &["jl"], lang, JULIA_QUERY).with_scopes(include_str!(
            "../../../deadhead-grammars/queries/julia.scopes.scm"
        )),
    )
    .unwrap();
    let src = b"# deadhead-ignore-file: cyclomatic\nhelper(x) = x\nf(y) = helper(y)\n";
    let path = Path::new("dep.jl");
    let scanned = digest_file(
        &julia,
        ScanRules::measuring(&builtin_rules(&LuaHost::default()).unwrap()),
        path,
        src,
    )
    .unwrap();
    let reference = digest_reference(&julia, path, src).unwrap();
    assert_ne!(scanned.index().bindings(), []);
    assert_eq!(reference.index().bindings(), []);
    assert!(reference.measures().is_empty());
    assert_eq!(
        reference.suppressions().directives,
        [] as [deadhead_core::Directive; 0]
    );
    assert_eq!(
        corpus_symbols(std::slice::from_ref(&reference)).defs,
        corpus_symbols(std::slice::from_ref(&scanned)).defs
    );
    assert_eq!(
        reference.subtrees().hash(reference.tree().root()),
        scanned.subtrees().hash(scanned.tree().root())
    );
}

#[test]
fn digest_can_cross_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<deadhead_core::FileDigest>();
}
