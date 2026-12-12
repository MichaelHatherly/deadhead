//! The corpus unit graph over the bundled grammars: cross-file references resolved along each
//! language's declared linkage, the cross-cutting cut, and the within-file binding cliques.
//! Ports the graph-level items of Dendro.jl's `test/corpus_graph.jl`; the adjacency-level
//! community item lives in deadhead-core's `tests/it/community.rs`.

use crate::support::digests;

use std::collections::BTreeMap;

use deadhead_core::{
    CorpusGraph, FileDigest, build_corpus_graph, components, corpus_symbols, resolve_linkage,
};
use digests::digest;

struct Built {
    files: Vec<FileDigest>,
    graph: CorpusGraph,
}

impl Built {
    fn new(spec: &[(&str, &str, &str)]) -> Self {
        let files = digest(spec);
        let table = corpus_symbols(&files);
        let graph = build_corpus_graph(&files, &table, &resolve_linkage(&files, &table));
        Self { files, graph }
    }

    /// The node of the unit called `name` in the file at `path`.
    fn node(&self, path: &str, name: &str) -> usize {
        let found: Vec<usize> = (0..self.graph.units.len())
            .filter(|&i| {
                let u = &self.graph.units[i];
                self.path(u.file) == path && u.name == name
            })
            .collect();
        assert_eq!(found.len(), 1, "{path}:{name} -> {found:?}");
        found[0]
    }

    /// The node of the `unit`-th unit of the file at `path`.
    fn unit(&self, path: &str, unit: usize) -> usize {
        let file = (0..self.files.len())
            .find(|&i| self.path(i) == path)
            .unwrap();
        self.graph.node(file, unit).unwrap()
    }

    fn path(&self, file: usize) -> String {
        self.files[file].path().to_string_lossy().into_owned()
    }

    fn has_edge(&self, from: usize, to: usize) -> bool {
        self.graph.edges.contains_key(&(from, to))
    }

    /// `src`'s cross-file reference mass by target path.
    fn mass(&self, src: usize) -> BTreeMap<String, f64> {
        self.graph.file_mass[&src]
            .iter()
            .map(|(&f, &m)| (self.path(f), m))
            .collect()
    }
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn corpus_graph_resolves_a_cross_file_call_through_an_include_splice() {
    let g = Built::new(&[
        (
            "julia",
            "main.jl",
            "include(\"util.jl\")\nf(x) = helper(x) + 1\n",
        ),
        ("julia", "util.jl", "helper(y) = y * 2\n"),
    ]);
    // main.jl's first unit is the `include` call, top-level code rather than a definition,
    // and only definitions are placed, so units are found by name.
    let f = g.node("main.jl", "f");
    let helper = g.node("util.jl", "helper");
    assert!(approx(g.graph.edges[&(f, helper)], 1.0));
    // The placement signal: all of f's cross-file reference mass lands in util.jl.
    assert!(approx(g.mass(f)["util.jl"], 1.0));
    // f and helper couple, so community detection puts them together.
    let comm = g.graph.communities();
    assert_eq!(comm[f], comm[helper]);
}

#[test]
fn corpus_graph_leaves_files_with_no_include_link_unconnected() {
    let g = Built::new(&[
        ("julia", "a.jl", "f(x) = helper(x)\n"),
        ("julia", "b.jl", "helper(y) = y\n"),
    ]);
    // No `include` connects the files, so `helper` is not visible across the boundary.
    assert!(g.graph.edges.is_empty());
}

#[test]
fn corpus_graph_resolves_a_python_from_import_across_files() {
    let g = Built::new(&[
        ("python", "pkg/util.py", "def helper(x):\n    return x\n"),
        (
            "python",
            "pkg/main.py",
            "from .util import helper\ndef use(a):\n    return helper(a)\n",
        ),
    ]);
    let (use_, helper) = (g.unit("pkg/main.py", 0), g.unit("pkg/util.py", 0));
    assert!(g.has_edge(use_, helper));
    assert!(approx(g.mass(use_)["pkg/util.py"], 1.0));
}

#[test]
fn corpus_graph_honours_a_python_imports_name_list() {
    let g = Built::new(&[
        (
            "python",
            "u.py",
            "def helper(x):\n    return x\ndef other(y):\n    return y\n",
        ),
        (
            "python",
            "m.py",
            "from .u import helper\ndef use(a):\n    return helper(a) + other(a)\n",
        ),
    ]);
    let use_ = g.unit("m.py", 0);
    assert!(g.has_edge(use_, g.unit("u.py", 0)));
    assert!(!g.has_edge(use_, g.unit("u.py", 1)));
}

#[test]
fn corpus_graph_resolves_a_javascript_named_import() {
    let g = Built::new(&[
        (
            "javascript",
            "util.js",
            "export function helper(x) { return x; }\n",
        ),
        (
            "javascript",
            "main.js",
            "import { helper } from './util';\nfunction use(a) { return helper(a); }\n",
        ),
    ]);
    assert!(g.has_edge(g.unit("main.js", 0), g.unit("util.js", 0)));
}

// A call to a function bound to a `const` reaches the arrow's unit, from a function and
// from another arrow alike.
#[test]
fn corpus_graph_resolves_a_call_to_an_arrow_function_const() {
    for (lang, lib, user) in [
        ("javascript", "lib.js", "use.js"),
        ("typescript", "lib.ts", "use.ts"),
    ] {
        let g = Built::new(&[
            (lang, lib, "export const arrowConst = (x) => x;\n"),
            (
                lang,
                user,
                "import { arrowConst } from './lib';\n\
                 export function usesArrowConst() { return arrowConst(1); }\n\
                 export const arrowUser = () => arrowConst(2);\n",
            ),
        ]);
        let target = g.node(lib, "arrowConst");
        assert!(g.has_edge(g.node(user, "usesArrowConst"), target), "{lang}");
        assert!(g.has_edge(g.node(user, "arrowUser"), target), "{lang}");
    }
}

#[test]
fn corpus_graph_hides_a_javascript_name_that_is_not_exported() {
    let g = Built::new(&[
        (
            "javascript",
            "u.js",
            "export function helper(x) { return x; }\nfunction secret(y) { return y; }\n",
        ),
        (
            "javascript",
            "m.js",
            "import { helper, secret } from './u';\nfunction use(a) { return helper(a) + secret(a); }\n",
        ),
    ]);
    let use_ = g.unit("m.js", 0);
    assert!(g.has_edge(use_, g.unit("u.js", 0)));
    assert!(!g.has_edge(use_, g.unit("u.js", 1)));
}

#[test]
fn corpus_graph_keeps_a_javascript_default_import_from_importing_names() {
    let g = Built::new(&[
        (
            "javascript",
            "u.js",
            "export function helper(x) { return x; }\nexport default function () {}\n",
        ),
        (
            "javascript",
            "m.js",
            "import thing from './u';\nfunction use(a) { return helper(a); }\n",
        ),
    ]);
    // A default import binds the default export; its empty name set is no wildcard.
    assert!(!g.has_edge(g.unit("m.js", 0), g.unit("u.js", 0)));
}

#[test]
fn corpus_graph_resolves_a_c_include_splice() {
    let g = Built::new(&[
        ("c", "a.h", "int helper(int x) { return x; }\n"),
        (
            "c",
            "b.c",
            "#include \"a.h\"\nint use(int a) { return helper(a); }\n",
        ),
    ]);
    assert!(g.has_edge(g.unit("b.c", 0), g.unit("a.h", 0)));
}

#[test]
fn corpus_graph_resolves_a_ruby_require_relative_splice() {
    let g = Built::new(&[
        ("ruby", "helper.rb", "def helper(x)\n  x\nend\n"),
        (
            "ruby",
            "main.rb",
            "require_relative 'helper'\ndef use(a)\n  helper(a)\nend\n",
        ),
    ]);
    assert!(g.has_edge(g.unit("main.rb", 0), g.unit("helper.rb", 0)));
}

#[test]
fn corpus_graph_shares_names_within_a_go_package_directory() {
    let g = Built::new(&[
        (
            "go",
            "m/a.go",
            "package m\nfunc Helper(x int) int { return x }\n",
        ),
        (
            "go",
            "m/b.go",
            "package m\nfunc Use(a int) int { return Helper(a) }\n",
        ),
    ]);
    assert!(g.has_edge(g.unit("m/b.go", 0), g.unit("m/a.go", 0)));
}

#[test]
fn corpus_graph_resolves_rust_use_imports() {
    for (foo, main) in [
        (
            "pub fn helper() -> i32 { 1 }\n",
            "use crate::foo::helper;\nfn run() -> i32 { helper() }\n",
        ),
        (
            "pub fn helper() -> i32 { 1 }\npub fn other() -> i32 { 2 }\n",
            "use crate::foo::{helper, other};\nfn run() -> i32 { helper() + other() }\n",
        ),
        (
            "pub fn helper() -> i32 { 1 }\n",
            "use crate::foo::*;\nfn run() -> i32 { helper() }\n",
        ),
    ] {
        let g = Built::new(&[("rust", "foo.rs", foo), ("rust", "main.rs", main)]);
        assert!(
            g.has_edge(g.unit("main.rs", 0), g.unit("foo.rs", 0)),
            "{main}"
        );
    }
}

#[test]
fn corpus_graph_resolves_a_call_between_files_spliced_into_one_module() {
    // Dendro.jl's own-source item in miniature: the package file includes both siblings,
    // so a call in one resolves to the other with no include between them.
    let g = Built::new(&[
        (
            "julia",
            "src/Pkg.jl",
            "module Pkg\ninclude(\"cohesion.jl\")\ninclude(\"analyze.jl\")\nend\n",
        ),
        ("julia", "src/cohesion.jl", "cluster_low_cohesion(x) = x\n"),
        (
            "julia",
            "src/analyze.jl",
            "analyze(x) = cluster_low_cohesion(x)\n",
        ),
    ]);
    let analyze = g.node("src/analyze.jl", "analyze");
    let cohesion = g.node("src/cohesion.jl", "cluster_low_cohesion");
    assert!(g.has_edge(analyze, cohesion));
}

#[test]
fn a_reference_matching_several_definitions_splits_its_mass() {
    let g = Built::new(&[
        (
            "julia",
            "main.jl",
            "include(\"b.jl\")\ninclude(\"c.jl\")\nuse(x) = helper(x)\n",
        ),
        ("julia", "b.jl", "helper(y) = y\n"),
        ("julia", "c.jl", "helper(y) = y\n"),
    ]);
    let use_ = g.node("main.jl", "use");
    assert!(approx(
        g.graph.edges[&(use_, g.node("b.jl", "helper"))],
        0.5
    ));
    assert!(approx(
        g.graph.edges[&(use_, g.node("c.jl", "helper"))],
        0.5
    ));
    assert_eq!(
        g.mass(use_),
        BTreeMap::from([("b.jl".to_owned(), 0.5), ("c.jl".to_owned(), 0.5)])
    );
}

#[test]
fn a_definition_most_of_its_reach_references_is_cut_as_cross_cutting() {
    // Five callers in five files reach `util`, above the floor of three, so it is a shared
    // helper and pulls no caller toward its file. `rare` has one caller and stays.
    let mut spec = vec![(
        "julia".to_owned(),
        "mod.jl".to_owned(),
        (0..5)
            .map(|i| format!("include(\"c{i}.jl\")\n"))
            .chain(["include(\"u.jl\")\n".to_owned()])
            .collect::<Vec<_>>()
            .concat(),
    )];
    spec.push((
        "julia".to_owned(),
        "u.jl".to_owned(),
        "util(x) = x\nrare(x) = x\n".to_owned(),
    ));
    for i in 0..5 {
        let body = if i == 0 {
            "util(x) + rare(x)"
        } else {
            "util(x)"
        };
        spec.push((
            "julia".to_owned(),
            format!("c{i}.jl"),
            format!("f{i}(x) = {body}\n"),
        ));
    }
    let spec: Vec<_> = spec
        .iter()
        .map(|(l, p, s)| (l.as_str(), p.as_str(), s.as_str()))
        .collect();
    let g = Built::new(&spec);
    let util = g.node("u.jl", "util");
    assert!(!g.graph.edges.keys().any(|&(_, d)| d == util));
    let f0 = g.node("c0.jl", "f0");
    assert!(approx(g.graph.edges[&(f0, g.node("u.jl", "rare"))], 1.0));
    assert!(approx(g.mass(f0)["u.jl"], 1.0));
}

#[test]
fn within_edges_join_every_pair_sharing_a_binding_once() {
    let g = Built::new(&[(
        "julia",
        "a.jl",
        "helper() = 1\none() = helper() + helper()\ntwo() = helper()\nlone() = 2\n",
    )]);
    let n = |name| g.node("a.jl", name);
    let (helper, one, two) = (n("helper"), n("one"), n("two"));
    // A clique over `helper`'s group, each pair weighted once whatever the reference count.
    let expected = BTreeMap::from([
        ((helper, one), 1.0),
        ((helper, two), 1.0),
        ((one, two), 1.0),
    ]);
    assert_eq!(g.graph.within_edges, expected);
    assert!(g.graph.edges.is_empty());
}

#[test]
fn adjacency_folds_edges_both_ways_and_within_edges_on_request() {
    let g = Built::new(&[
        (
            "julia",
            "main.jl",
            "include(\"util.jl\")\nf(x) = helper(x) + g(x)\ng(x) = x\n",
        ),
        ("julia", "util.jl", "helper(y) = y * 2\n"),
    ]);
    let (f, gg, helper) = (
        g.node("main.jl", "f"),
        g.node("main.jl", "g"),
        g.node("util.jl", "helper"),
    );
    let cross = g.graph.adjacency(false);
    assert_eq!(cross[f], BTreeMap::from([(helper, 1.0)]));
    assert_eq!(cross[helper], BTreeMap::from([(f, 1.0)]));
    assert!(cross[gg].is_empty());
    let folded = g.graph.adjacency(true);
    assert_eq!(folded[f], BTreeMap::from([(gg, 1.0), (helper, 1.0)]));
    assert_eq!(folded[gg], BTreeMap::from([(f, 1.0)]));

    // Restricted to main.jl's nodes the cross-file edge drops, and f and g form one
    // component; over the cross-file view alone each main.jl unit stands apart.
    let mut file_nodes = vec![f, gg];
    file_nodes.sort_unstable();
    assert_eq!(components(&folded, &file_nodes).len(), 1);
    assert_eq!(components(&cross, &file_nodes).len(), 2);
    let mut all = components(&folded, &[0, 1, 2]);
    for c in &mut all {
        c.sort_unstable();
    }
    assert_eq!(all, [vec![0, 1, 2]]);
}

#[test]
fn the_corpus_graph_is_identical_at_any_thread_count() {
    let mut owned = vec![(
        "mod.jl".to_owned(),
        (0..16)
            .map(|i| format!("include(\"f{i}.jl\")\n"))
            .collect::<Vec<_>>()
            .concat(),
    )];
    for i in 0..16 {
        let prev = (i + 15) % 16;
        // `shared` is defined twice, so the split weighting does real work.
        let shared = if i < 2 { "shared(y) = y\n" } else { "" };
        owned.push((
            format!("f{i}.jl"),
            format!("g{i}(x) = g{prev}(x) + shared(x) + h{i}(x)\nh{i}(x) = x\n{shared}"),
        ));
    }
    let spec: Vec<_> = owned
        .iter()
        .map(|(p, s)| ("julia", p.as_str(), s.as_str()))
        .collect();
    let files = digest(&spec);
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let table = corpus_symbols(&files);
                build_corpus_graph(&files, &table, &resolve_linkage(&files, &table))
            })
    };
    let one = run(1);
    assert!(!one.edges.is_empty());
    for threads in [2, 4, 8] {
        assert_eq!(run(threads), one);
    }
}
