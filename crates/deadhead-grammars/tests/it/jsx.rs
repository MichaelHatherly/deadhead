//! JSX markup in the JavaScript grammar (`.jsx`) and the TypeScript one (`.tsx`): what the
//! concept and scopes queries read off an element, and how a component named only by an
//! element resolves for the cross-file passes.

use crate::support::digests;
use crate::support::indexer;

use std::collections::BTreeSet;
use std::path::Path;

use deadhead_core::{
    AnalyzeRequest, Config, ConfigChoice, FileView, Findings, FlatTree, GrammarSource, Library,
    Overrides, QueryIndex, ReferenceCache, Unit, analyze, boolean_complexity, build_corpus_graph,
    cluster_unreferenced, cognitive_complexity, corpus_symbols, cyclomatic, fan_out, nesting_depth,
    resolve_linkage,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use digests::digest;
use indexer::Indexer;
use tempfile::TempDir;

/// Each JSX-bearing extension with the language its files report as.
const DIALECTS: [(&str, &str); 2] = [("jsx", "javascript"), ("tsx", "typescript")];

struct Indexed {
    flat: FlatTree,
    index: QueryIndex,
    source: String,
}

impl Indexed {
    fn new(ext: &str, source: &str) -> Self {
        let registry = Registry::new();
        let profile = registry
            .for_path(Path::new(&format!("view.{ext}")))
            .unwrap_or_else(|| panic!("no language claims .{ext}"));
        let (flat, index) = Indexer::new(profile).index(source);
        Self {
            flat,
            index,
            source: source.to_owned(),
        }
    }

    fn view(&self) -> FileView<'_> {
        FileView::new(&self.flat, &self.index, &self.source)
    }

    /// `metric` over the unit named `name`.
    fn metric(&self, name: &str, metric: fn(&FileView<'_>, &Unit) -> usize) -> usize {
        let view = self.view();
        let unit = self
            .index
            .units()
            .iter()
            .find(|u| view.unit_name(u) == name)
            .unwrap_or_else(|| panic!("no unit {name} in {}", self.source));
        metric(&view, unit)
    }
}

// A rendered component is a call to it: `<Header />` and `<Nav.Item>` each name one, while a
// lowercase intrinsic element is a host tag the corpus never defines.
#[test]
fn a_rendered_component_is_a_callee_and_an_intrinsic_element_is_not() {
    let src =
        "function App() {\n  return <div><Header /><Nav.Item>x</Nav.Item><span /></div>;\n}\n";
    for (ext, _) in DIALECTS {
        assert_eq!(Indexed::new(ext, src).metric("App", fan_out), 2, ".{ext}");
    }
}

// Conditional rendering is branching: an element choice reads like the same choice between
// plain values.
#[test]
fn conditional_rendering_scores_like_the_plain_expression() {
    let markup = "function f(ok, more) {\n  return <div>{ok ? <A /> : <B />}{more && <C />}{ok && more && <D />}</div>;\n}\n";
    let plain =
        "function f(ok, more) {\n  return [ok ? a() : b(), more && c(), ok && more && d()];\n}\n";
    let metrics: [fn(&FileView<'_>, &Unit) -> usize; 4] = [
        cyclomatic,
        cognitive_complexity,
        nesting_depth,
        boolean_complexity,
    ];
    for (ext, _) in DIALECTS {
        let (m, p) = (Indexed::new(ext, markup), Indexed::new(ext, plain));
        for metric in metrics {
            assert_eq!(m.metric("f", metric), p.metric("f", metric), ".{ext}");
        }
        assert_eq!(m.metric("f", cyclomatic), 5, ".{ext}");
    }
}

/// The units `:unreferenced` flags over one file.
fn unreferenced_units(lang: &str, path: &str, src: &str) -> BTreeSet<String> {
    let files = digest(&[(lang, path, src)]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    cluster_unreferenced(&files, &table, &linkage, &[])
        .iter()
        .flat_map(|f| &f.locations)
        .map(|l| l.unit.clone())
        .collect()
}

// A private component rendered by a public one is alive; one nothing renders is dead.
#[test]
fn a_component_named_only_by_an_element_is_referenced() {
    let src = "export function App() {\n  return <Layout><Panel /></Layout>;\n}\nfunction Layout({ children }) {\n  return <main>{children}</main>;\n}\nfunction Panel() {\n  return <p />;\n}\nfunction Orphan() {\n  return <p />;\n}\n";
    for (ext, lang) in DIALECTS {
        let flagged = unreferenced_units(lang, &format!("app.{ext}"), src);
        assert_eq!(flagged, BTreeSet::from(["Orphan".to_owned()]), ".{ext}");
    }
}

// An attribute's name is the prop it sets, so it keeps no same-named function alive; the
// expression it is set to is a use.
#[test]
fn an_attribute_name_is_no_use() {
    let src = "function onPick() {\n  return 1;\n}\nfunction handler() {\n  return 2;\n}\nexport function App() {\n  return <Panel onPick={handler} />;\n}\nfunction Panel() {\n  return <p />;\n}\n";
    for (ext, lang) in DIALECTS {
        let flagged = unreferenced_units(lang, &format!("app.{ext}"), src);
        assert_eq!(flagged, BTreeSet::from(["onPick".to_owned()]), ".{ext}");
    }
}

// Rendering an imported component is a cross-file reference, so placement reads the pull.
#[test]
fn an_imported_component_rendered_by_element_resolves_across_files() {
    for (ext, lang) in DIALECTS {
        let panel = format!("panel.{ext}");
        let app = format!("app.{ext}");
        let files = digest(&[
            (
                lang,
                &panel,
                "export function Panel() {\n  return <p />;\n}\n",
            ),
            (
                lang,
                &app,
                "import { Panel } from './panel';\nexport function App() {\n  return <Panel />;\n}\n",
            ),
        ]);
        let table = corpus_symbols(&files);
        let linkage = resolve_linkage(&files, &table);
        let rendered: Vec<_> = linkage
            .references
            .iter()
            .filter(|r| r.file == 1 && r.reference.name == "Panel")
            .flat_map(|r| &r.candidates)
            .map(|&d| (table.defs[d].file, table.defs[d].name.as_str()))
            .collect();
        assert!(rendered.contains(&(0, "Panel")), ".{ext}: {rendered:?}");
        let graph = build_corpus_graph(&files, &table, &linkage);
        let app_node = graph.units.iter().position(|u| u.name == "App").unwrap();
        assert!(graph.file_mass[&app_node].contains_key(&0), ".{ext}");
    }
}

// TSX is TypeScript: a `.tsx` file reports as `typescript` and parses its markup with the
// TSX grammar, while a `.ts` file keeps the grammar that reads `<T>x` as a type assertion.
#[test]
fn a_tsx_file_is_typescript_parsed_by_the_tsx_grammar() {
    let registry = Registry::new();
    let tsx = registry.for_path(Path::new("view.tsx")).unwrap();
    let ts = registry.for_path(Path::new("view.ts")).unwrap();
    assert_eq!((&*tsx.name, &*ts.name), ("typescript", "typescript"));
    assert_ne!(tsx.id(), ts.id());
    let parses_cleanly = |profile: &deadhead_core::LanguageProfile, src: &str| {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&profile.language).unwrap();
        !parser.parse(src, None).unwrap().root_node().has_error()
    };
    let markup =
        "export function View(p: Props) {\n  return <div title={p.title}><Row /></div>;\n}\n";
    let assertion = "const n = <number>value;\n";
    assert!(parses_cleanly(tsx, markup));
    assert!(!parses_cleanly(ts, markup));
    assert!(parses_cleanly(ts, assertion));
}

// A `.tsx` file links to `.ts` and `.js` files and back, as any TypeScript file does.
#[test]
fn tsx_resolves_imports_to_and_from_ts_files() {
    let files = digest(&[
        (
            "typescript",
            "format.ts",
            "export function label(n: number): string {\n  return `#${n}`;\n}\n",
        ),
        (
            "typescript",
            "row.tsx",
            "import { label } from './format';\nexport function Row({ n }: { n: number }) {\n  return <td>{label(n)}</td>;\n}\n",
        ),
        (
            "typescript",
            "table.ts",
            "import { Row } from './row';\nexport function rows(ns: number[]) {\n  return ns.map(n => Row({ n }));\n}\n",
        ),
        (
            "typescript",
            "page.tsx",
            "import { helper } from './legacy.js';\nexport function Page() {\n  return <main>{helper()}</main>;\n}\n",
        ),
        (
            "javascript",
            "legacy.js",
            "export function helper() {\n  return 1;\n}\n",
        ),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    // The import specifier and the use each resolve, so a name's files come back as a set.
    let resolved = |file: usize, name: &str| -> BTreeSet<usize> {
        linkage
            .references
            .iter()
            .filter(|r| r.file == file && r.reference.name == name)
            .flat_map(|r| &r.candidates)
            .map(|&d| table.defs[d].file)
            .collect()
    };
    assert_eq!(resolved(1, "label"), BTreeSet::from([0]));
    assert_eq!(resolved(2, "Row"), BTreeSet::from([1]));
    assert_eq!(resolved(3, "helper"), BTreeSet::from([4]));
}

/// A scan of `dir` with `fan_out` on at a band of one, so every rendering unit reports its
/// count, and the clone floor low enough for a small function to duplicate.
fn scan(dir: &Path, language: Option<&str>) -> Findings {
    let config = Config::from_toml(
        "[rules]\nfan_out = true\n\n[bands]\nfan_out = [1, 2]\n",
        Path::new("c.toml"),
    )
    .unwrap()
    .config;
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(config),
        language: language.map(str::to_owned),
        overrides: Overrides {
            min_size: Some(10),
            ..Overrides::default()
        },
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![dir.to_owned()])
        }
    };
    let analysis = analyze(&req, &Registry::new()).unwrap();
    assert!(analysis.skipped.is_empty(), "{:?}", analysis.skipped);
    analysis.findings
}

/// Each `metric` finding's `(file name, unit)` sites.
fn sites(findings: &Findings, metric: &str) -> Vec<Vec<(String, String)>> {
    findings
        .iter()
        .filter(|f| f.metric == metric)
        .map(|f| {
            f.locations
                .iter()
                .map(|l| {
                    let name = Path::new(&l.file).file_name().unwrap();
                    (name.to_string_lossy().into_owned(), l.unit.clone())
                })
                .collect()
        })
        .collect()
}

const TOTAL_TS: &str = "export function total(xs: number[]): number {\n  let sum = 0;\n  for (const x of xs) {\n    sum += x * 2;\n  }\n  return sum;\n}\n";
const TOTAL_TSX: &str = "export function sum(ys: number[]): number {\n  let acc = 0;\n  for (const y of ys) {\n    acc += y * 2;\n  }\n  return acc;\n}\nexport function Cart() {\n  return <ul><Row /><Row /><Total /><Badge /></ul>;\n}\n";

// One language, one pool: a function copied from a `.ts` file into a `.tsx` file is a
// duplicate, and the `.tsx` file still parses with its own grammar when a `.ts` file is
// reached first.
#[test]
fn a_scan_pools_tsx_with_typescript_and_parses_each_with_its_grammar() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("a.ts"), TOTAL_TS).unwrap();
    std::fs::write(dir.path().join("b.tsx"), TOTAL_TSX).unwrap();
    let found = scan(dir.path(), None);
    let pair = |a: &str, b: &str| {
        vec![
            ("a.ts".to_owned(), a.to_owned()),
            ("b.tsx".to_owned(), b.to_owned()),
        ]
    };
    assert_eq!(sites(&found, "duplicate"), [pair("total", "sum")]);
    assert_eq!(
        sites(&found, "fan_out"),
        [[("b.tsx".to_owned(), "Cart".to_owned())]]
    );
}

// Forcing the language keeps a `.tsx` file in its dialect.
#[test]
fn a_forced_typescript_scan_still_parses_tsx_as_tsx() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("a.ts"), TOTAL_TS).unwrap();
    std::fs::write(dir.path().join("b.tsx"), TOTAL_TSX).unwrap();
    let found = scan(dir.path(), Some("TypeScript"));
    assert_eq!(
        sites(&found, "fan_out"),
        [[("b.tsx".to_owned(), "Cart".to_owned())]]
    );
}

const MENU: &str = "export function Menu({ items }: { items: string[] }) {\n  return <nav className=\"menu\"><h2 title={items[0]}>{items.length}</h2>{items.map(item => <Link key={item} to={item}>{item}</Link>)}</nav>;\n}\n";

// A library reaches its `.tsx` files in their own grammar too, so a component copied out of
// a dependency matches it, though a `.ts` file comes first there.
#[test]
fn a_library_parses_its_tsx_files_as_tsx() {
    let dir = TempDir::new().unwrap();
    let (proj, lib) = (dir.path().join("proj"), dir.path().join("dep"));
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(proj.join("nav.tsx"), MENU).unwrap();
    std::fs::write(lib.join("a.ts"), TOTAL_TS).unwrap();
    std::fs::write(lib.join("b.tsx"), MENU.replace("Menu", "NavMenu")).unwrap();
    let req = AnalyzeRequest {
        config: ConfigChoice::Given(Config::default()),
        overrides: Overrides {
            libraries: Some(vec![Library::new("Dep", &[&lib], Vec::new()).unwrap()]),
            ..Overrides::default()
        },
        reference_cache: ReferenceCache::Off,
        ..AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..AnalyzeRequest::new(vec![proj])
        }
    };
    let found = analyze(&req, &Registry::new()).unwrap().findings;
    assert_eq!(
        sites(&found, "library_duplicate"),
        [[("nav.tsx".to_owned(), "Menu".to_owned())]]
    );
}
