//! Pattern rules: user-authored lint rules realised per language by a
//! `<lang>.patterns.scm` query, the predicates those queries call, and the fragments that
//! factor a repeated shape out of them.

use crate::support::findings::{only, with_metric};
use std::fs;
use std::path::Path;

use deadhead_core::{
    Analysis, AnalyzeRequest, Band, CompiledLanguage, Config, ConfigChoice, ConfigSources,
    FileView, FindingKind, FlatTree, GrammarSource, MatchTest, ParsedFile, PatternCx, PatternKind,
    PatternQuery, PatternSpec, Predicate, PredicateArg, PredicateRegistry, ScanRules, UnitScope,
    analyze, check_declared_rules, collect_fragments, compile_pattern_query, digest_file, errors,
    expand_fragments, index_patterns, pattern_count, pattern_dirs, text_report,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use deadhead_testkit::write_files;
use tempfile::TempDir;

// --- helpers ------------------------------------------------------------------------

fn spec(name: &str) -> PatternSpec {
    PatternSpec {
        name: name.to_owned(),
        message: "m".to_owned(),
        severity: Band::Warn,
        kind: PatternKind::Flag,
        guard: false,
        scope: UnitScope::Any,
    }
}

fn grammar(lang: &str) -> tree_sitter::Language {
    Registry::new().language(lang).unwrap().language.clone()
}

fn compile(lang: &str, query: &str) -> Result<PatternQuery, String> {
    compile_with(lang, query, &[], &PredicateRegistry::builtin())
}

fn compile_with(
    lang: &str,
    query: &str,
    specs: &[PatternSpec],
    registry: &PredicateRegistry,
) -> Result<PatternQuery, String> {
    compile_pattern_query(
        &grammar(lang),
        query,
        Path::new(&format!("{lang}.patterns.scm")),
        PatternCx { specs, registry },
    )
    .map_err(|e| e.to_string())
}

/// The texts rule `rule` reports in `src` under `queries`, in source order.
fn texts_under(lang: &str, src: &str, rule: &str, queries: &[PatternQuery]) -> Vec<String> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar(lang)).unwrap();
    let tree = parser.parse(src, None).unwrap();
    let flat = FlatTree::from_tree(&tree);
    let index = index_patterns(
        ParsedFile {
            tree: &tree,
            flat: &flat,
            source: src,
        },
        None,
        queries,
    )
    .unwrap();
    let mut hits = index.hits(rule);
    hits.sort();
    hits.iter().map(|&n| flat.text(n, src).to_owned()).collect()
}

fn texts(lang: &str, src: &str, rule: &str, query: &str) -> Vec<String> {
    let q = compile(lang, query).unwrap();
    texts_under(lang, src, rule, std::slice::from_ref(&q))
}

/// The 1-based lines rule `rule` reports in `src`.
fn lines(lang: &str, src: &str, rule: &str, query: &str) -> Vec<usize> {
    let q = compile(lang, query).unwrap();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar(lang)).unwrap();
    let tree = parser.parse(src, None).unwrap();
    let flat = FlatTree::from_tree(&tree);
    let index = index_patterns(
        ParsedFile {
            tree: &tree,
            flat: &flat,
            source: src,
        },
        None,
        std::slice::from_ref(&q),
    )
    .unwrap();
    let mut out: Vec<_> = index
        .hits(rule)
        .iter()
        .map(|&n| flat.start_point(n).row + 1)
        .collect();
    out.sort_unstable();
    out
}

/// Asserts the texts the `hit` capture of `query` reports in `src`.
#[track_caller]
fn assert_hits(lang: &str, src: &str, query: &str, expected: &[&str]) {
    assert_eq!(
        texts(lang, src, "hit", query),
        expected,
        "{query} over {src}"
    );
}

/// Asserts the lines the `hit` capture of `query` reports in `src`.
#[track_caller]
fn assert_hit_lines(lang: &str, src: &str, query: &str, expected: &[usize]) {
    assert_eq!(
        lines(lang, src, "hit", query),
        expected,
        "{query} over {src}"
    );
}

/// Asserts the `hit` texts a predicate's query reports in C `src`, and its negation's, each
/// a `(query, expected)` pair.
#[track_caller]
fn assert_predicate_and_negation(src: &str, with: (&str, &[&str]), without: (&str, &[&str])) {
    for (query, expected) in [with, without] {
        assert_hits("c", src, query, expected);
    }
}

/// A repository root holding `.deadhead.toml`, `.deadhead/patterns/<lang>.patterns.scm` per
/// `queries` entry, and `src/<name>` per `files` entry.
fn project(toml: &str, queries: &[(&str, &str)], files: &[(&str, &str)]) -> TempDir {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join(".deadhead.toml"), toml).unwrap();
    let pdir = root.path().join(".deadhead/patterns");
    fs::create_dir_all(&pdir).unwrap();
    for (lang, text) in queries {
        fs::write(pdir.join(format!("{lang}.patterns.scm")), text).unwrap();
    }
    write_files(&root.path().join("src"), files);
    root
}

/// A [`project`] holding one Julia query and one Julia file, `src/f.jl`.
fn julia_project(toml: &str, query: &str, src: &str) -> TempDir {
    project(toml, &[("julia", query)], &[("f.jl", src)])
}

/// A request over `root/src` reading the repo config at `root` and no user-global one.
fn request(root: &Path) -> AnalyzeRequest<'static> {
    AnalyzeRequest {
        config: ConfigChoice::Discover(ConfigSources {
            global: None,
            toplevel: Some(root.to_owned()),
            explicit: None,
        }),
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![root.join("src")])
        }
    }
}

fn scan(root: &Path) -> Analysis {
    analyze(&request(root), &Registry::new()).unwrap()
}

fn metric_lines(analysis: &Analysis, metric: &str) -> Vec<usize> {
    analysis
        .findings
        .iter()
        .filter(|f| f.metric == metric)
        .map(|f| f.locations[0].line)
        .collect()
}

const ABSTRACT_FIELD: &str = "((struct_definition (block (typed_expression (identifier) (identifier) @_t) @abstract_field)) (#eq? @_t \"Any\"))\n";

// --- predicates ---------------------------------------------------------------------

#[test]
fn structure_eq_compares_trees_not_spelling() {
    let q = "((if_statement . (_) @_a (elseif_clause . (_) @_b)) @hit (#structure-eq? @_a @_b))";
    let respelled = "if x > 0\n    a()\nelseif x>0\n    b()\nend\n";
    assert_hit_lines("julia", respelled, q, &[1]);
    // A renamed operand is a different condition: leaf text is compared.
    let renamed = "if x > 0\n    a()\nelseif y > 0\n    b()\nend\n";
    assert_hit_lines("julia", renamed, q, &[]);
    // A different operator differs in an anonymous token, so anonymous children count.
    let operator = "if x > 0\n    a()\nelseif x >= 0\n    b()\nend\n";
    assert_hit_lines("julia", operator, q, &[]);
}

#[test]
fn not_structure_eq_is_the_negation() {
    let q =
        "((if_statement . (_) @_a (elseif_clause . (_) @_b)) @hit (#not-structure-eq? @_a @_b))";
    assert_hit_lines("julia", "if x > 0\n a()\nelseif x>0\n b()\nend\n", q, &[]);
    assert_hit_lines(
        "julia",
        "if x > 0\n a()\nelseif y > 0\n b()\nend\n",
        q,
        &[1],
    );
}

#[test]
fn has_ancestor_and_its_negation() {
    assert_predicate_and_negation(
        "int g;\nint f(void) { int x; return x; }\n",
        (
            "((identifier) @hit (#has-ancestor? @hit \"function_definition\"))",
            &["f", "x", "x"],
        ),
        (
            "((identifier) @hit (#not-has-ancestor? @hit \"function_definition\"))",
            &["g"],
        ),
    );
}

#[test]
fn nearest_ancestor_names_the_closest_enclosure() {
    let src = "function f(xs)\n    map(xs) do x\n        return x\n    end\n    return 1\nend\n";
    let nearest_do =
        "((return_statement) @hit (#nearest-ancestor? @hit \"do_clause\" \"function_definition\"))";
    let nearest_fun =
        "((return_statement) @hit (#nearest-ancestor? @hit \"function_definition\" \"do_clause\"))";
    assert_hits("julia", src, nearest_do, &["return x"]);
    assert_hits("julia", src, nearest_fun, &["return 1"]);
    let not_do = "((return_statement) @hit (#not-nearest-ancestor? @hit \"do_clause\" \"function_definition\"))";
    assert_hits("julia", src, not_do, &["return 1"]);
}

#[test]
fn ancestor_match_reads_the_enclosing_text() {
    let src = "function unsafe_get(p)\n    load(p)\nend\nfunction get(p)\n    load(p)\nend\n";
    let q = "((block (call_expression) @hit) (#ancestor-match? @hit \"function_definition\" \"^function\\\\s+unsafe_\"))";
    assert_hit_lines("julia", src, q, &[2]);
    let not = "((block (call_expression) @hit) (#not-ancestor-match? @hit \"function_definition\" \"^function\\\\s+unsafe_\"))";
    assert_hit_lines("julia", src, not, &[5]);
}

#[test]
fn has_descendant_and_its_negation() {
    assert_predicate_and_negation(
        "int f(void) { return 1; }\nint g(void) { }\n",
        (
            "((function_definition) @hit (#has-descendant? @hit \"return_statement\"))",
            &["int f(void) { return 1; }"],
        ),
        (
            "((function_definition) @hit (#not-has-descendant? @hit \"return_statement\"))",
            &["int g(void) { }"],
        ),
    );
}

// Only what lies between the two captures counts: a literal in the body after them does not.
#[test]
fn has_between_and_its_negation() {
    assert_predicate_and_negation(
        "int f(int a[1]) { return 1; }\nint g(void) { return 2; }\n",
        (
            "((function_definition declarator: (function_declarator declarator: (_) @_name) body: (_) @_body) @hit (#has-between? @_name @_body \"number_literal\"))",
            &["int f(int a[1]) { return 1; }"],
        ),
        (
            "((function_definition declarator: (function_declarator declarator: (_) @_name) body: (_) @_body) @hit (#not-has-between? @_name @_body \"number_literal\"))",
            &["int g(void) { return 2; }"],
        ),
    );
}

// The parent alone is read: an identifier nested deeper inside a call is not its child.
#[test]
fn has_parent_and_its_negation() {
    assert_predicate_and_negation(
        "int f(void) { g(h + 1); }\n",
        (
            "((identifier) @hit (#has-parent? @hit \"call_expression\"))",
            &["g"],
        ),
        (
            "((identifier) @hit (#not-has-parent? @hit \"call_expression\" \"function_declarator\"))",
            &["h"],
        ),
    );
}

// The sibling just before the node is read, named or anonymous: `.` in `a.b`, `(` in `g(h)`.
#[test]
fn has_previous_sibling_and_its_negation() {
    assert_predicate_and_negation(
        "int f(void) { g(h); a.b; }\n",
        (
            "((field_identifier) @hit (#has-previous-sibling? @hit \".\"))",
            &["b"],
        ),
        (
            "((identifier) @hit (#not-has-previous-sibling? @hit \"(\" \"primitive_type\"))",
            &["f", "g", "a"],
        ),
    );
}

#[test]
fn not_any_of_passes_the_unlisted() {
    let q = "((identifier) @hit (#not-any-of? @hit \"a\" \"b\"))";
    assert_hits("c", "int a; int b; int c;\n", q, &["c"]);
}

/// Functions whose bodies are bare names, in Python and JavaScript. Each binds its body's
/// names to the quantified `@_s` in a single match, so a predicate on `@_s` reads them all.
const QUANTIFIED: [(&str, &str, &str); 2] = [
    (
        "python",
        "def f():\n    a\n    b\ndef g():\n    c\ndef h():\n    b\n    b\n",
        "((function_definition name: (identifier) @hit body: (block (expression_statement (identifier) @_s)+)) {})",
    ),
    (
        "javascript",
        "function f() { a; b; }\nfunction g() { c; }\nfunction h() { b; b; }\n",
        "((function_declaration name: (identifier) @hit body: (statement_block (expression_statement (identifier) @_s)+)) {})",
    ),
];

/// The functions `predicate` keeps over [`QUANTIFIED`], per grammar.
fn quantified(predicate: &str) -> Vec<(&'static str, Vec<String>)> {
    QUANTIFIED
        .iter()
        .map(|&(lang, src, q)| (lang, texts(lang, src, "hit", &q.replace("{}", predicate))))
        .collect()
}

#[track_caller]
fn assert_quantified(predicate: &str, want: &[&str]) {
    for (lang, got) in quantified(predicate) {
        assert_eq!(got, want, "{predicate} in {lang}");
    }
}

#[test]
fn eq_holds_when_every_quantified_node_equals() {
    assert_quantified("(#eq? @_s \"b\")", &["h"]);
}

#[test]
fn not_eq_holds_when_every_quantified_node_differs() {
    assert_quantified("(#not-eq? @_s \"b\")", &["g"]);
}

#[test]
fn any_eq_holds_when_some_quantified_node_equals() {
    assert_quantified("(#any-eq? @_s \"b\")", &["f", "h"]);
}

#[test]
fn any_not_eq_holds_when_some_quantified_node_differs() {
    assert_quantified("(#any-not-eq? @_s \"b\")", &["f", "g"]);
}

#[test]
fn match_holds_when_every_quantified_node_matches() {
    assert_quantified("(#match? @_s \"^b$\")", &["h"]);
}

#[test]
fn not_match_holds_when_no_quantified_node_matches() {
    assert_quantified("(#not-match? @_s \"^b$\")", &["g"]);
}

#[test]
fn any_match_holds_when_some_quantified_node_matches() {
    assert_quantified("(#any-match? @_s \"^b$\")", &["f", "h"]);
}

#[test]
fn any_not_match_holds_when_some_quantified_node_misses() {
    assert_quantified("(#any-not-match? @_s \"^b$\")", &["f", "g"]);
}

#[test]
fn any_of_holds_when_every_quantified_node_is_listed() {
    assert_quantified("(#any-of? @_s \"a\" \"b\")", &["f", "h"]);
    assert_quantified("(#not-any-of? @_s \"a\" \"b\")", &["g"]);
}

#[test]
fn an_any_predicate_fails_a_capture_that_bound_nothing() {
    let q = "((function_definition name: (identifier) @hit body: (block (expression_statement (identifier) @_s)* (pass_statement))) {})";
    let src = "def f():\n    pass\n";
    let run = |p: &str| texts("python", src, "hit", &q.replace("{}", p));
    for any in [
        "(#any-eq? @_s \"b\")",
        "(#any-not-eq? @_s \"b\")",
        "(#any-match? @_s \"b\")",
        "(#any-not-match? @_s \"b\")",
    ] {
        assert!(run(any).is_empty(), "{any}");
    }
    // Every node of an empty capture passes, so the all-node forms hold.
    assert_eq!(run("(#eq? @_s \"b\")"), ["f"]);
}

#[test]
fn any_eq_compares_two_captures() {
    let q = "((function_definition name: (identifier) @hit body: (block (expression_statement (identifier) @_s))) {})";
    let src = "def f():\n    f\ndef g():\n    a\n";
    let run = |p: &str| texts("python", src, "hit", &q.replace("{}", p));
    assert_eq!(run("(#any-eq? @_s @hit)"), ["f"]);
    assert_eq!(run("(#any-not-eq? @_s @hit)"), ["g"]);
}

#[test]
fn is_and_is_not_read_node_properties() {
    let src = "int x;";
    assert_eq!(
        texts("c", src, "hit", "((identifier) @hit (#is? missing))"),
        [] as [std::string::String; 0]
    );
    assert_eq!(
        texts("c", src, "hit", "((identifier) @hit (#is? extra))"),
        [] as [std::string::String; 0]
    );
    assert_eq!(
        texts("c", src, "hit", "((identifier) @hit (#is-not? named))"),
        [] as [std::string::String; 0]
    );
    assert_hits("c", src, "((identifier) @hit (#is-not? missing))", &["x"]);
    assert_hits(
        "c",
        src,
        "((identifier) @hit (#is? @hit \"named\"))",
        &["x"],
    );
    // An unknown property is a no-op that keeps the match.
    assert_hits("c", src, "((identifier) @hit (#is? local))", &["x"]);
}

#[test]
fn a_malformed_tree_predicate_is_rejected_at_load() {
    for (name, query) in [
        ("structure-eq?", "((identifier) @x (#structure-eq? @x))"),
        (
            "structure-eq?",
            "((identifier) @x (#structure-eq? \"a\" \"b\"))",
        ),
        (
            "not-has-ancestor?",
            "((identifier) @x (#not-has-ancestor? @x))",
        ),
        (
            "has-ancestor?",
            "((identifier) @x (#has-ancestor? \"a\" \"b\"))",
        ),
        (
            "nearest-ancestor?",
            "((identifier) @x (#nearest-ancestor? @x \"a\"))",
        ),
        (
            "ancestor-match?",
            "((identifier) @x (#ancestor-match? @x \"a\"))",
        ),
        (
            "ancestor-match?",
            "((identifier) @x (#ancestor-match? @x \"translation_unit\" \"[\"))",
        ),
        ("has-descendant?", "((identifier) @x (#has-descendant? @x))"),
        (
            "has-between?",
            "((identifier) @x (#has-between? @x \"identifier\"))",
        ),
        ("has-parent?", "((identifier) @x (#has-parent? @x))"),
        (
            "has-previous-sibling?",
            "((identifier) @x (#has-previous-sibling? @x))",
        ),
    ] {
        assert_rejected_naming("c", query, name);
    }
}

#[test]
fn an_outside_predicate_registers_by_name() {
    struct SameLine;
    impl Predicate for SameLine {
        fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
            let [PredicateArg::Capture(a), PredicateArg::Capture(b)] = *args else {
                return Err("expected two captures".to_owned());
            };
            Ok(Box::new(move |cx| {
                Ok(match (cx.node(a), cx.node(b)) {
                    (Some(a), Some(b)) => {
                        cx.flat().start_point(a).row == cx.flat().start_point(b).row
                    }
                    _ => false,
                })
            }))
        }
    }
    let query = "((call_expression (identifier) @_f (argument_list (identifier) @_a)) @hit (#same-line? @_f @_a))";
    // Unregistered, the name is refused at load.
    assert!(compile("julia", query).unwrap_err().contains("same-line?"));

    let mut registry = (*PredicateRegistry::builtin()).clone();
    registry.register("same-line?".to_owned(), SameLine);
    let q = compile_with("julia", query, &[], &registry).unwrap();
    let src = "f(x)\ng(\ny)\n";
    assert_eq!(texts_under("julia", src, "hit", &[q]), ["f(x)"]);
}

/// Asserts compiling `query` as `lang` fails with an error that names `name`.
#[track_caller]
fn assert_rejected_naming(lang: &str, query: &str, name: &str) {
    let err = compile(lang, query).unwrap_err();
    assert!(err.contains(name), "{query}: {err}");
}

// --- compiling a rule query ---------------------------------------------------------

#[test]
fn a_malformed_pattern_query_names_its_file_and_line() {
    for (src, kind, line) in [
        ("(call_expression) @a\n(no_such_node) @b\n", "node type", 2),
        (
            "(identifier) @a\n\n((identifier) @b (#eq? @nope \"x\"))\n",
            "capture",
            3,
        ),
        ("(call_expression @a\n", "syntax", 1),
    ] {
        let err = compile("julia", src).unwrap_err();
        assert!(err.contains(kind), "{src}: {err}");
        assert!(err.contains(&format!("line {line}")), "{src}: {err}");
        assert!(err.contains("julia.patterns.scm"), "{err}");
    }
}

// A line can hold several node types, fields and captures, so the error names the one the
// grammar or the query lacks.
#[test]
fn a_malformed_pattern_query_names_what_is_unknown() {
    for (src, name) in [
        ("(call_expression (no_such_node)) @a\n", "`no_such_node`"),
        (
            "(call_expression nosuchfield: (identifier)) @a\n",
            "`nosuchfield`",
        ),
        ("((identifier) @a (#eq? @nope \"x\"))\n", "`@nope`"),
    ] {
        assert_rejected_naming("julia", src, name);
    }
}

#[test]
fn an_unimplemented_predicate_is_rejected_at_load() {
    let src = "(identifier) @a\n((identifier) @b (#same-line? @b @a))\n";
    let err = compile("julia", src).unwrap_err();
    assert!(err.contains("same-line?"), "{err}");
    assert!(err.contains("line 2"), "{err}");
    assert!(err.contains("any-of?"), "names the alternatives: {err}");

    let ok = "((identifier) @a (#any-of? @a \"x\" \"y\"))\n((identifier) @c (#match? @c \"^z\"))\n\
              ((identifier) @d (#not-has-ancestor? @d \"function_definition\"))\n\
              ((if_statement . (_) @_e (elseif_clause . (_) @_f)) @g (#structure-eq? @_e @_f))\n";
    compile("julia", ok).unwrap();
}

#[test]
fn pattern_negation_excludes_the_more_specific_match() {
    assert_eq!(
        lines(
            "julia",
            "try r() catch; h() end\ntry r() catch # a note\n    h() end\ntry r() catch e; h(e) end\n",
            "empty_catch_binding",
            "(catch_clause) @empty_catch_binding\n(catch_clause (identifier)) @empty_catch_binding.not\n",
        ),
        [1, 2]
    );
}

#[test]
fn a_helper_capture_never_becomes_a_rule() {
    let src = "a() = print(\"x\")\nb() = log(\"y\")\n";
    let q = "((call_expression (identifier) @_n) @print_call (#eq? @_n \"print\"))\n";
    assert_eq!(lines("julia", src, "print_call", q), [1]);
    assert_eq!(lines("julia", src, "_n", q), [] as [usize; 0]);
}

#[test]
fn two_patterns_share_one_capture_name() {
    assert_eq!(
        lines(
            "javascript",
            "console.log(\"a\");\nlogger.log(\"b\");\ndebugger;\n",
            "debug_output",
            "((call_expression function: (member_expression object: (identifier) @_o))\n @debug_output (#eq? @_o \"console\"))\n(debugger_statement) @debug_output\n",
        ),
        [1, 3]
    );
}

#[test]
fn a_capture_naming_no_declared_rule_is_rejected() {
    let specs = [spec("abstract_field")];
    let path = Path::new("julia.patterns.scm");
    let q = compile("julia", "(identifier) @abstract_fieldy\n").unwrap();
    let err = check_declared_rules(&q, &specs, path)
        .unwrap_err()
        .to_string();
    assert!(err.contains("abstract_fieldy"), "{err}");
    assert!(err.contains("[patterns.abstract_fieldy]"), "{err}");
    assert!(err.contains('_'), "{err}");

    let ok = compile(
        "julia",
        "(identifier) @abstract_field\n(identifier) @abstract_field.not\n((identifier) @_h (#eq? @_h \"x\"))\n",
    )
    .unwrap();
    check_declared_rules(&ok, &specs, path).unwrap();
}

#[test]
fn declared_rules_are_read_off_the_query() {
    let q = compile("julia", "(identifier) @a\n(while_statement) @b\n(identifier) @b.not\n((identifier) @_h (#eq? @_h \"x\"))\n").unwrap();
    assert_eq!(q.declared_rules(), ["a", "b"]);
}

// --- where the queries live ---------------------------------------------------------

#[test]
fn pattern_dirs_cascade_global_then_repo() {
    let root = TempDir::new().unwrap();
    let repo_dir = root.path().join(".deadhead/patterns");
    fs::create_dir_all(&repo_dir).unwrap();
    let xdg = TempDir::new().unwrap();
    let global_dir = xdg.path().join("deadhead/patterns");
    fs::create_dir_all(&global_dir).unwrap();
    let sources = ConfigSources {
        global: Some(xdg.path().join("deadhead/config.toml")),
        toplevel: Some(root.path().to_owned()),
        explicit: None,
    };
    let dirs = pattern_dirs(&Config::default(), &sources, &[root.path().join("src")]);
    assert_eq!(dirs, [global_dir, repo_dir]);
}

#[test]
fn a_configured_patterns_dir_replaces_the_repo_default() {
    let root = TempDir::new().unwrap();
    let elsewhere = root.path().join("lint/queries");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(root.path().join(".deadhead/patterns")).unwrap();
    let config = Config::from_toml(
        "patterns_dir = \"lint/queries\"\n",
        &root.path().join(".deadhead.toml"),
    )
    .unwrap()
    .config;
    let sources = ConfigSources {
        global: None,
        toplevel: Some(root.path().to_owned()),
        explicit: None,
    };
    let dirs = pattern_dirs(&config, &sources, &[root.path().join("src")]);
    assert_eq!(dirs, [elsewhere]);
}

fn shadowing(
    global: &str,
    repo: &str,
    src: &str,
    specs: &[PatternSpec],
) -> deadhead_core::PatternIndex {
    let dir = TempDir::new().unwrap();
    let (g, r) = (dir.path().join("global"), dir.path().join("repo"));
    fs::create_dir_all(&g).unwrap();
    fs::create_dir_all(&r).unwrap();
    fs::write(g.join("julia.patterns.scm"), global).unwrap();
    fs::write(r.join("julia.patterns.scm"), repo).unwrap();
    let registry = Registry::new();
    let queries = deadhead_core::build_pattern_queries(
        registry.language("julia").unwrap(),
        &[g, r],
        PatternCx {
            specs,
            registry: &PredicateRegistry::builtin(),
        },
    )
    .unwrap();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar("julia")).unwrap();
    let tree = parser.parse(src, None).unwrap();
    let flat = FlatTree::from_tree(&tree);
    index_patterns(
        ParsedFile {
            tree: &tree,
            flat: &flat,
            source: src,
        },
        None,
        &queries,
    )
    .unwrap()
}

#[test]
fn the_repo_file_shadows_the_global_one_per_rule() {
    let src =
        "function f(x)\n    while x\n    end\n    for i in x\n    end\n    if x\n    end\nend\n";
    let index = shadowing(
        "(while_statement) @shared\n(for_statement) @only_global\n",
        "(if_statement) @shared\n",
        src,
        &[spec("only_global"), spec("shared")],
    );
    assert_eq!(index.hits("shared").len(), 1);
    assert_eq!(index.hits("only_global").len(), 1);
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar("julia")).unwrap();
    let flat = FlatTree::from_tree(&parser.parse(src, None).unwrap());
    assert_eq!(flat.start_point(index.hits("shared")[0]).row + 1, 6);
    assert_eq!(flat.start_point(index.hits("only_global")[0]).row + 1, 4);
}

#[test]
fn a_repo_rule_shadows_even_where_it_matches_nothing() {
    let index = shadowing(
        "(while_statement) @shared\n",
        "(for_statement) @shared\n",
        "function f(x)\n    while x\n    end\nend\n",
        &[spec("shared")],
    );
    assert_eq!(index.hits("shared"), [] as [deadhead_core::NodeId; 0]);
}

// --- rules in a scan ----------------------------------------------------------------

#[test]
fn a_warn_pattern_rule_reports_but_does_not_gate() {
    let root = julia_project(
        "[patterns.abstract_field]\nmessage = \"field typed Any forces a boxed load\"\n",
        ABSTRACT_FIELD,
        "struct S\n    a::Any\n    b::Int\nend\n",
    );
    let found = scan(root.path());
    let hit = only(with_metric(&found.findings, "abstract_field"));
    assert_eq!(hit.absolute, Band::Warn);
    assert_eq!(hit.kind, FindingKind::Flag);
    assert_eq!(hit.locations[0].line, 2);
    let gate = errors(&request(root.path()), &Registry::new(), None).unwrap();
    assert!(gate.findings.iter().all(|f| f.metric != "abstract_field"));
}

#[test]
fn a_high_pattern_rule_reaches_the_gate() {
    let root = julia_project(
        "[patterns.empty_catch_binding]\nmessage = \"catch with no binding\"\nseverity = \"high\"\n",
        "(catch_clause) @empty_catch_binding\n(catch_clause (identifier)) @empty_catch_binding.not\n",
        "function f(x)\n    try\n        g(x)\n    catch\n    end\nend\n",
    );
    let gate = errors(&request(root.path()), &Registry::new(), None).unwrap();
    assert!(
        gate.findings
            .iter()
            .any(|f| f.metric == "empty_catch_binding" && f.absolute == Band::High)
    );
}

#[test]
fn a_pattern_rule_suppresses_by_name() {
    let root = julia_project(
        "[patterns.abstract_field]\nmessage = \"m\"\n",
        ABSTRACT_FIELD,
        "struct S\n    # deadhead-ignore: abstract_field -- heterogeneous by design\n    a::Any\nend\n",
    );
    let found = scan(root.path());
    assert!(found.warnings.is_empty(), "{:?}", found.warnings);
    let hit = only(with_metric(&found.findings, "abstract_field"));
    assert!(hit.suppressed);
    assert!(
        found
            .findings
            .active()
            .iter()
            .all(|f| f.metric != "abstract_field")
    );
}

#[test]
fn a_pattern_rule_toggles_off_through_rules() {
    let root = julia_project(
        "[patterns.abstract_field]\nmessage = \"m\"\n\n[rules]\nabstract_field = false\n",
        ABSTRACT_FIELD,
        "struct S\n    a::Any\nend\n",
    );
    assert_eq!(
        metric_lines(&scan(root.path()), "abstract_field"),
        [] as [usize; 0]
    );
}

/// Asserts a scan of `root` finds only `never_fires` matching nothing, and that its text
/// report names `rule` exactly when `named`.
#[track_caller]
fn assert_only_never_fires_unmatched(root: &TempDir, rule: &str, named: bool) {
    let found = scan(root.path());
    assert_eq!(found.findings.unmatched(), ["never_fires"]);
    let report = text_report(&found.findings, true);
    assert_eq!(report.contains(rule), named, "{rule} in {report}");
}

#[test]
fn a_rule_that_matched_nothing_is_reported() {
    assert_only_never_fires_unmatched(
        &julia_project(
            "[patterns.loop_rule]\nmessage = \"m\"\n\n[patterns.never_fires]\nmessage = \"m\"\n",
            "(while_statement) @loop_rule\n(macro_definition) @never_fires\n",
            "function f(x)\n    while x\n        g()\n    end\nend\n",
        ),
        "never_fires",
        true,
    );
}

#[test]
fn a_guard_rule_matching_nothing_is_not_reported() {
    assert_only_never_fires_unmatched(
        &julia_project(
            "[patterns.never_fires]\nmessage = \"m\"\n\n[patterns.no_loops]\nmessage = \"m\"\nguard   = true\n",
            "(macro_definition) @never_fires\n(while_statement) @no_loops\n",
            "f(x) = x\n",
        ),
        "no_loops",
        false,
    );
}

#[test]
fn a_guard_rule_still_reports_what_it_matches() {
    let root = julia_project(
        "[patterns.no_loops]\nmessage = \"m\"\nguard = true\n",
        "(while_statement) @no_loops\n",
        "function f(x)\n    while x\n        g()\n    end\nend\n",
    );
    let found = scan(root.path());
    assert_eq!(found.findings.unmatched(), [] as [String; 0]);
    assert_eq!(metric_lines(&found, "no_loops"), [2]);
}

#[test]
fn a_rule_with_no_query_for_the_corpus_is_not_reported() {
    let root = project(
        "[patterns.py_only]\nmessage = \"m\"\n",
        &[("python", "(pass_statement) @py_only\n")],
        &[("f.jl", "f(x) = x\n")],
    );
    assert_eq!(scan(root.path()).findings.unmatched(), [] as [String; 0]);
}

#[test]
fn a_rule_matched_only_by_its_exclusion_still_counts_as_matched() {
    // The query found its shape; the `.not` pattern then cancelled it. The rule is not
    // broken, so it is not reported as matching nothing.
    let root = julia_project(
        "[patterns.empty_catch_binding]\nmessage = \"m\"\n",
        "(catch_clause) @empty_catch_binding\n(catch_clause (identifier)) @empty_catch_binding.not\n",
        "try r() catch e; h(e) end\n",
    );
    let found = scan(root.path());
    assert_eq!(found.findings.unmatched(), [] as [String; 0]);
    assert_eq!(
        metric_lines(&found, "empty_catch_binding"),
        [] as [usize; 0]
    );
}

#[test]
fn one_rule_name_realised_in_two_grammars() {
    let root = project(
        "[patterns.optional_equality]\nmessage = \"identity is the question\"\n",
        &[
            (
                "julia",
                "((binary_expression (operator) @_op (identifier) @_n) @optional_equality\n (#eq? @_op \"==\") (#eq? @_n \"nothing\"))\n((binary_expression (identifier) @_n (operator) @_op) @optional_equality\n (#eq? @_op \"==\") (#eq? @_n \"nothing\"))\n",
            ),
            (
                "python",
                "((comparison_operator \"==\" (none)) @optional_equality)\n",
            ),
        ],
        &[
            (
                "f.jl",
                "function f(x)\n    if x == nothing\n        return 0\n    end\n    if x === nothing\n        return 1\n    end\n    return 2\nend\n",
            ),
            (
                "g.py",
                "def f(x):\n    if x == None:\n        return 0\n    if x is None:\n        return 1\n    return 2\n",
            ),
        ],
    );
    let found = scan(root.path());
    let mut sites: Vec<_> = found
        .findings
        .iter()
        .filter(|f| f.metric == "optional_equality")
        .map(|f| {
            let l = &f.locations[0];
            (
                Path::new(&l.file)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                l.line,
            )
        })
        .collect();
    sites.sort();
    assert_eq!(sites, [("f.jl".to_owned(), 2), ("g.py".to_owned(), 2)]);
}

// --- scalar pattern rules -----------------------------------------------------------

#[test]
fn a_scalar_pattern_rule_counts_per_unit() {
    let root = julia_project(
        "cut = 1.01\n[patterns.magic_number]\nmessage = \"unnamed literal\"\nkind = \"scalar\"\nband = [3, 5]\n",
        "(integer_literal) @magic_number\n((integer_literal) @magic_number.not (#any-of? @magic_number.not \"0\" \"1\"))\n",
        "function busy(x)\n    return x + 0 + 1 + 7 + 8 + 9\nend\nfunction calm(x)\n    return x + 0 + 1\nend\n",
    );
    let found = scan(root.path());
    let hit = only(with_metric(&found.findings, "magic_number"));
    assert_eq!(hit.kind, FindingKind::Scalar);
    assert_eq!(hit.value, Some(3));
    assert_eq!(hit.absolute, Band::Warn);
    assert_eq!(hit.locations[0].unit, "busy");
}

#[test]
fn a_scalar_pattern_rule_stops_at_a_nested_callable() {
    let src = "function outer(x)\n    a = 7\n    function inner(y)\n        return y + 8 + 9\n    end\n    return a + inner(x)\nend\n";
    let registry = Registry::new();
    let profile = registry.language("julia").unwrap();
    let q = compile("julia", "(integer_literal) @lit\n").unwrap();
    let language = CompiledLanguage::new(profile.clone())
        .unwrap()
        .with_patterns(vec![q]);
    let digest = digest_file(
        &language,
        ScanRules::default(),
        Path::new("f.jl"),
        src.as_bytes(),
    )
    .unwrap();
    let view: FileView<'_> = digest.view();
    let outer = view
        .units()
        .iter()
        .find(|u| view.unit_name(u) == "outer")
        .unwrap();
    assert_eq!(pattern_count(&view, outer, "lit"), 1);
}

#[test]
fn a_scalar_pattern_band_is_retunable_through_bands() {
    let root = julia_project(
        "cut = 1.01\n[patterns.magic_number]\nmessage = \"unnamed literal\"\nkind = \"scalar\"\nband = [50, 99]\n\n[bands]\nmagic_number = [2, 3]\n",
        "(integer_literal) @magic_number\n",
        "function f(x)\n    return x + 1 + 2 + 3\nend\n",
    );
    let found = scan(root.path());
    let hit = found
        .findings
        .iter()
        .find(|f| f.metric == "magic_number")
        .unwrap();
    assert_eq!(hit.value, Some(3));
    assert_eq!(hit.absolute, Band::High);
}

#[test]
fn a_scalar_pattern_rule_with_no_matches_stays_ok() {
    let root = julia_project(
        "cut = 1.01\n[patterns.loops]\nmessage = \"m\"\nkind = \"scalar\"\nband = [1, 2]\n",
        "(while_statement) @loops\n",
        "function f(x)\n    return x\nend\n",
    );
    assert_eq!(metric_lines(&scan(root.path()), "loops"), [] as [usize; 0]);
}

#[test]
fn a_callable_scoped_scalar_skips_top_level_code() {
    let root = julia_project(
        "cut = 1.01\n[patterns.magic_number]\nmessage = \"m\"\nkind = \"scalar\"\nband = [1, 2]\nscope = \"callable\"\n",
        "(integer_literal) @magic_number\n",
        "x = 7 + 8 + 9\nfunction f(y)\n    return y + 7\nend\n",
    );
    let found = scan(root.path());
    let units: Vec<_> = found
        .findings
        .iter()
        .filter(|f| f.metric == "magic_number")
        .map(|f| f.locations[0].unit.clone())
        .collect();
    assert_eq!(units, ["f"]);
}

// --- fragments ----------------------------------------------------------------------

#[test]
fn a_fragment_expands_into_a_pattern() {
    let q = "; fragment: loops = [(while_statement) (for_statement)]\n@loops @any_loop\n";
    let body = "function f(x)\n    while x\n    end\n    for i in x\n    end\nend\n";
    assert_eq!(lines("julia", body, "any_loop", q), [2, 4]);
}

#[test]
fn an_error_inside_a_fragment_names_the_fragment() {
    let src = "; fragment: broken = (no_such_node_type)\n\n(identifier) @ok\n@broken @bad\n";
    let err = compile("julia", src).unwrap_err();
    assert!(err.contains("fragment `broken`"), "{err}");
    assert!(err.contains("defined at line 1"), "{err}");
    assert!(err.contains("used at line 4"), "{err}");
}

#[test]
fn an_error_outside_a_fragment_still_names_its_real_line() {
    let src = "; fragment: loops = [(while_statement) (for_statement)]\n@loops @any_loop\n(no_such_node_type) @bad\n";
    let err = compile("julia", src).unwrap_err();
    assert!(err.contains("line 3"), "{err}");
    assert!(!err.contains("fragment"), "{err}");
}

#[test]
fn a_file_with_no_fragments_is_unchanged() {
    let src = "(identifier) @a\n((call_expression) @b (#eq? @b \"x\"))\n";
    let expanded = expand_fragments(src, Path::new("p.scm")).unwrap();
    assert_eq!(expanded.text(), src);
    assert_eq!(expanded.spans(), []);
}

#[test]
fn a_fragment_cannot_share_a_rules_name() {
    let src = "; fragment: loops = (while_statement)\n@loops @other\n";
    let err = compile_with(
        "julia",
        src,
        &[spec("loops")],
        &PredicateRegistry::builtin(),
    )
    .unwrap_err();
    assert!(err.contains("same name as a declared rule"), "{err}");
}

#[test]
fn a_fragment_defined_twice_is_rejected() {
    let src = "; fragment: a = (identifier)\n; fragment: a = (while_statement)\n";
    let err = collect_fragments(src, Path::new("p.scm"))
        .unwrap_err()
        .to_string();
    assert!(err.contains("already defined at line 1"), "{err}");
}

// --- determinism --------------------------------------------------------------------

#[test]
fn pattern_findings_are_identical_at_any_thread_count() {
    let files: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("f{i}.jl"),
                format!(
                    "function f{i}(x)\n    try\n        g(x + {i} + 7)\n    catch\n    end\n    while x\n    end\nend\n"
                ),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let root = project(
        "[patterns.empty_catch_binding]\nmessage = \"m\"\nseverity = \"high\"\n\n\
         [patterns.magic_number]\nmessage = \"m\"\nkind = \"scalar\"\nband = [1, 2]\n\n\
         [patterns.never_fires]\nmessage = \"m\"\n",
        &[(
            "julia",
            "(catch_clause) @empty_catch_binding\n(catch_clause (identifier)) @empty_catch_binding.not\n\
             (integer_literal) @magic_number\n(macro_definition) @never_fires\n",
        )],
        &refs,
    );
    let run = |threads| {
        let req = AnalyzeRequest {
            threads: Some(threads),
            ..request(root.path())
        };
        analyze(&req, &Registry::new()).unwrap().findings
    };
    let one = run(1);
    assert_eq!(one.unmatched(), ["never_fires"]);
    assert_eq!(
        one.iter()
            .filter(|f| f.metric == "empty_catch_binding")
            .count(),
        40
    );
    assert_eq!(one, run(4));
    assert_eq!(one, run(8));
}
