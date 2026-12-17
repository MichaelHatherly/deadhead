use crate::support::digests::digest_in;
use crate::support::indexer;

use deadhead_core::{Unit, cyclomatic, function_length, nesting_depth, npath, unit_subtrees};
use deadhead_grammars::Registry;
use deadhead_testkit::scan::bundled;
use deadhead_testkit::tree::site;
use indexer::Indexed;

/// Each `#ifdef` branch opens the `if` one closing brace ends, so a parser that sees both
/// branches finds `outer` one brace short: it runs `outer`'s body to the end of the file and
/// nests `inner` in it, though C and C++ define no function inside a block.
const UNBALANCED: &str = "int first(void) {
  return inner(1);
}

int outer(int c) {
  int n = 0;
  while (c) {
    if (n == 0) {
#ifdef A
      if (f(c)) {
#else
      if (c != 0) {
#endif
        n = 1;
      }
    }
  }
  return n;
}

int inner(int b) {
  int n = b;
  return n;
}
";

fn indexed(lang: &str) -> Indexed {
    Indexed::new(&Registry::new(), lang, UNBALANCED)
}

// `outer` ends where its own code does, before the definition the parse nested in it.
#[test]
fn a_definition_nested_by_error_recovery_ends_the_callable_holding_it() {
    for lang in ["c", "cpp"] {
        let i = indexed(lang);
        let view = i.view();
        let units: Vec<_> = i
            .index
            .units()
            .iter()
            .map(|u| (view.unit_name(u), u.firstline(), u.lastline()))
            .collect();
        assert_eq!(
            units,
            [("first", 1, 3), ("outer", 5, 19), ("inner", 21, 24)],
            "{lang}"
        );
        assert_eq!(function_length(&view, &i.index.units()[1]), 15, "{lang}");
        let span = view.unit_span(&i.index.units()[1]);
        assert_eq!(
            span.end,
            UNBALANCED.find("\n\nint inner").unwrap(),
            "{lang}"
        );
    }
}

// `inner`'s `n` is its own local, not one hiding `outer`'s.
#[test]
fn a_definition_nested_by_error_recovery_shadows_nothing_around_it() {
    for lang in ["c", "cpp"] {
        let i = indexed(lang);
        assert_eq!(bundled("shadowed_variable", &i.view()), [], "{lang}");
    }
}

// `inner`'s name binds at the top level, where a call from another function reaches it.
#[test]
fn a_definition_nested_by_error_recovery_binds_at_the_top_level() {
    for lang in ["c", "cpp"] {
        let i = indexed(lang);
        let bindings: Vec<_> = i
            .index
            .bindings()
            .iter()
            .map(|&(r, d)| (site(&i.flat, r, UNBALANCED), site(&i.flat, d, UNBALANCED)))
            .collect();
        let call = (("inner".to_owned(), 2), ("inner".to_owned(), 21));
        assert!(bindings.contains(&call), "{lang}: {bindings:?}");
    }
}

/// `UNBALANCED` with `inner` returning through `declarator`, as `int *inner` or `int &inner`.
fn unbalanced_with(declarator: &str) -> String {
    UNBALANCED.replace("int inner(int b)", &format!("int {declarator}inner(int b)"))
}

// A definition whose name sits under a pointer or reference declarator cuts too.
#[test]
fn a_pointer_or_reference_definition_nested_by_error_recovery_ends_the_callable() {
    for (lang, declarator) in [("c", "*"), ("cpp", "*"), ("cpp", "&")] {
        let source = unbalanced_with(declarator);
        let i = Indexed::new(&Registry::new(), lang, &source);
        let lines: Vec<_> = i.index.units().iter().map(Unit::lastline).collect();
        assert_eq!(lines, [3, 19, 24], "{lang} {declarator}");
    }
}

// A statement macro followed by a block parses as a definition in the body, which is valid
// code: the function runs on past it.
#[test]
fn a_statement_macro_before_a_block_leaves_the_function_whole() {
    for (lang, call) in [
        ("c", "FOREACH(a)"),
        ("cpp", "FOREACH(a)"),
        ("cpp", "list_for_each(it, head)"),
        ("cpp", "CHECKED_ELSE(true)"),
    ] {
        let source = format!(
            "int api(int a) {{
  int n = 0;
  {call} {{
    n++;
  }}
  int dead = 4;
  if (a) {{
    if (a > 1) {{
      if (a > 2) {{
        n = dead;
      }}
    }}
  }}
  return only_after(n);
}}
"
        );
        let i = Indexed::new(&Registry::new(), lang, &source);
        let view = i.view();
        let api = &i.index.units()[0];
        assert_eq!(
            (view.unit_name(api), api.lastline()),
            ("api", 15),
            "{lang} {call}"
        );
        assert_eq!(function_length(&view, api), 15, "{lang} {call}");
        assert_eq!(nesting_depth(&view, api), 3, "{lang} {call}");
        assert!(
            source[view.unit_span(api)].ends_with("only_after(n);\n}"),
            "{lang} {call}"
        );
    }
}

/// `outer` leaves `opt` and `spare` unused, and `later`, which the parse nests in `outer`,
/// names a global of each name and binds a local `c`.
const UNBALANCED_USES: &str = "int outer(int c, int opt) {
  int spare = 0;
  int n = 0;
  while (c) {
    if (n == 0) {
#ifdef A
      if (f(c)) {
#else
      if (c != 0) {
#endif
        n = 1;
      }
    }
  }
  return n;
}

int later(int b) {
  int c = b + opt;
  return c + spare;
}
";

fn flagged(rule: &str, lang: &str) -> Vec<(String, usize)> {
    let i = Indexed::new(&Registry::new(), lang, UNBALANCED_USES);
    bundled(rule, &i.view())
        .into_iter()
        .map(|n| site(&i.flat, n, UNBALANCED_USES))
        .collect()
}

/// The `unused_parameter` findings, by line, and the unjudged parameter lists, by line and
/// unit, of a scan over `source` in a file with extension `ext`.
fn parameter_report(ext: &str, source: &str) -> (Vec<usize>, Vec<(usize, String)>) {
    use deadhead_core::{AnalyzeRequest, Config, ConfigChoice, analyze};
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join(format!("x.{ext}")), source).unwrap();
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        ..AnalyzeRequest {
            scripts: Some(deadhead_lua::LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let findings = analyze(&req, &Registry::new()).unwrap().findings;
    let flagged = findings
        .iter()
        .filter(|f| f.metric == "unused_parameter")
        .map(|f| f.locations[0].line)
        .collect();
    let unjudged = findings
        .unjudged_parameters()
        .iter()
        .map(|l| (l.line, l.unit.clone()))
        .collect();
    (flagged, unjudged)
}

// Preprocessor branches split a cut callable's source, so its body may run on past the cut:
// its parameter list is left unjudged, and listed.
#[test]
fn the_parameters_of_a_callable_holding_a_recovery_are_unjudged() {
    for ext in ["c", "cpp"] {
        assert_eq!(flagged("unused_parameter", ext), [], "{ext}");
        assert_eq!(
            parameter_report(ext, UNBALANCED_USES),
            (vec![], vec![(1, "outer".to_owned())]),
            "{ext}"
        );
    }
}

// Each branch opens its own entry point and both share one body, which the parse gives to
// `main` alone, nested in `wmain` up to a later stray brace: `wmain`'s `argc` is used there.
#[test]
fn a_callable_whose_body_a_recovery_holds_keeps_its_parameters() {
    let source = "#ifdef W
extern \"C\" int wmain(int argc, wchar_t *argv[]) {
#else
int main(int argc, char *argv[]) {
#endif
  return run(argc, argv);
}

int later(int v) {
  return v;
}
}
";
    assert_eq!(
        parameter_report("cpp", source),
        (vec![], vec![(2, "wmain".to_owned())])
    );
}

// A name in a definition after the cut is no use in the callable before it.
#[test]
fn a_definition_nested_by_error_recovery_uses_nothing_of_the_callable_before_it() {
    for lang in ["c", "cpp"] {
        assert_eq!(
            flagged("unused_local", lang),
            [("spare".to_owned(), 2)],
            "{lang}"
        );
    }
}

// `later`'s local `c` hides no parameter of `outer`, which ends before `later` starts.
#[test]
fn a_definition_nested_by_error_recovery_hides_no_parameter_before_it() {
    for lang in ["c", "cpp"] {
        assert_eq!(flagged("shadowed_variable", lang), [], "{lang}");
    }
}

// The code after the cut is in no clone of the callable before it: two files that differ
// only in a declaration after the cut hash `outer` alike.
#[test]
fn a_clone_of_the_callable_holding_a_recovery_ends_at_the_cut() {
    for (lang, ext) in [("c", "c"), ("cpp", "cpp")] {
        let tails = [
            "int later_global = 3;\n",
            "int later_global = g(1, 2) + h(3);\n",
        ];
        let shapes: Vec<_> = tails
            .iter()
            .map(|tail| {
                let source = format!("{UNBALANCED}{tail}");
                let path = format!("a.{ext}");
                let f = digest_in(lang, &[(&path, &source)]).remove(0);
                let view = f.view();
                let outer = &view.units()[1];
                let nodes = unit_subtrees(&view, outer);
                let hash = f.subtrees().hash(outer.node());
                (nodes.len(), f.subtrees().size(outer.node()), hash)
            })
            .collect();
        assert_eq!(shapes[0], shapes[1], "{lang}");
    }
}

// `inner`, past the cut, clones as it would standing alone.
#[test]
fn a_definition_nested_by_error_recovery_clones_as_its_own_unit() {
    for (lang, ext) in [("c", "c"), ("cpp", "cpp")] {
        let alone = &UNBALANCED[UNBALANCED.find("int inner").unwrap()..];
        let shapes: Vec<_> = [UNBALANCED, alone]
            .iter()
            .map(|source| {
                let path = format!("a.{ext}");
                let f = digest_in(lang, &[(&path, source)]).remove(0);
                let view = f.view();
                let inner = view.units().last().unwrap();
                let nodes = unit_subtrees(&view, inner);
                let hash = f.subtrees().hash(inner.node());
                (nodes.len(), f.subtrees().size(inner.node()), hash)
            })
            .collect();
        assert_eq!(shapes[0], shapes[1], "{lang}");
    }
}

// A local in `outer`'s body itself rebinds its parameter `c` rather than hiding it, though
// the body's node runs past the cut.
#[test]
fn a_local_in_the_body_of_the_callable_holding_a_recovery_rebinds_its_parameter() {
    let source = UNBALANCED.replace(
        "  int n = 0;\n  while",
        "  int c = 1;\n  int n = 0;\n  while",
    );
    for lang in ["c", "cpp"] {
        let i = Indexed::new(&Registry::new(), lang, &source);
        assert_eq!(bundled("shadowed_variable", &i.view()), [], "{lang}");
    }
}

/// `UNBALANCED_USES`'s `outer`, whose parameter `c` a local in each later definition would
/// hide, then `after`, then a last function.
fn outer_then(after: &str) -> String {
    let outer = &UNBALANCED_USES[..UNBALANCED_USES.find("int later").unwrap()];
    format!("{outer}{after}\nint last(void) {{\n  return 0;\n}}\n")
}

const HELPER: &str = "int helper(int b) {\n  int c = b;\n  return c;\n}\n";

// A definition the parse nests in `outer` under a preprocessor conditional, a template, a
// namespace or a linkage specification cuts `outer` too, so its local hides nothing there.
#[test]
fn a_wrapped_definition_nested_by_error_recovery_ends_the_callable() {
    let wrapped = [
        ("c", format!("#ifdef X\n{HELPER}#endif\n")),
        ("c", format!("#ifdef X\n#else\n{HELPER}#endif\n")),
        ("c", format!("#if X\n#elif Y\n{HELPER}#endif\n")),
        ("cpp", format!("#ifdef X\n{HELPER}#endif\n")),
        ("cpp", format!("template <typename T>\n{HELPER}")),
        ("cpp", format!("namespace ns {{\n{HELPER}}}\n")),
        ("cpp", format!("extern \"C\" {{\n{HELPER}}}\n")),
        ("cpp", format!("extern \"C\" {HELPER}")),
    ];
    for (lang, after) in wrapped {
        let source = outer_then(&after);
        let i = Indexed::new(&Registry::new(), lang, &source);
        let view = i.view();
        let units = i.index.units();
        let helper = units
            .iter()
            .find(|u| view.unit_name(u) == "helper")
            .unwrap();
        assert!(units[0].lastline() < helper.firstline(), "{lang} {after}");
        assert_eq!(
            bundled("shadowed_variable", &i.view()),
            [],
            "{lang} {after}"
        );
    }
}

// Top-level code after the cut belongs to no unit, so its conditional adds nothing to
// `outer`.
#[test]
fn code_after_the_cut_adds_nothing_to_the_callable_before_it() {
    let tail = "int g = a ? (b ? 1 : 2) : 3;\n";
    for lang in ["c", "cpp"] {
        let read = |source: &str| {
            let i = Indexed::new(&Registry::new(), lang, source);
            let view = i.view();
            let outer = &i.index.units()[1];
            (
                cyclomatic(&view, outer),
                npath(&view, outer),
                nesting_depth(&view, outer),
            )
        };
        assert_eq!(
            read(&format!("{UNBALANCED}{tail}")),
            read(UNBALANCED),
            "{lang}"
        );
    }
}

// A cut callable declaring no parameter leaves no list to judge.
#[test]
fn a_callable_holding_a_recovery_without_parameters_leaves_no_list_unjudged() {
    let source = UNBALANCED_USES.replace("int outer(int c, int opt)", "int outer(void)");
    for ext in ["c", "cpp"] {
        assert_eq!(parameter_report(ext, &source), (vec![], vec![]), "{ext}");
    }
}
