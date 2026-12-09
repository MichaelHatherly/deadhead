//! The corpus file graph over the bundled grammars: unfiltered reference counts per file
//! edge, the evidence each edge carries, and the contraction by directory. Ports Dendro.jl's
//! `test/file_graph.jl`.

use crate::support::digests;

use deadhead_core::{
    EDGE_NAMES_MAX, FileDigest, FileEdge, FileGraph, build_file_graph, corpus_symbols,
    resolve_linkage,
};
use digests::digest;

struct Built {
    files: Vec<FileDigest>,
    graph: FileGraph,
}

impl Built {
    fn new(spec: &[(&str, &str, &str)]) -> Self {
        let files = digest(spec);
        let table = corpus_symbols(&files);
        let graph = build_file_graph(&files, &table, &resolve_linkage(&files, &table));
        Self { files, graph }
    }

    fn node(&self, path: &str) -> usize {
        self.files
            .iter()
            .position(|f| f.path().to_string_lossy() == path)
            .unwrap()
    }

    fn edge(&self, from: &str, to: &str) -> Option<&FileEdge> {
        self.graph.edges.get(&(self.node(from), self.node(to)))
    }
}

#[test]
fn file_graph_counts_every_reference_across_an_edge() {
    let g = Built::new(&[
        (
            "julia",
            "a.jl",
            "include(\"b.jl\")\nuse(x) = alpha(x) + beta(x) + gamma(x) + gamma(x + 1)\n",
        ),
        ("julia", "b.jl", "alpha(y) = y\nbeta(y) = y\ngamma(y) = y\n"),
    ]);
    // The weight counts references, not distinct names; the names are the evidence.
    let edge = g.edge("a.jl", "b.jl").unwrap();
    assert_eq!(edge.weight, 4);
    assert_eq!(edge.names, ["alpha", "beta", "gamma"]);
    assert_eq!(edge.name_count, 3);
    assert!(g.edge("b.jl", "a.jl").is_none());
}

#[test]
fn file_graph_splits_a_reference_across_the_files_it_could_mean() {
    let g = Built::new(&[
        (
            "julia",
            "main.jl",
            "include(\"b.jl\")\ninclude(\"c.jl\")\nuse(x) = helper(x) + helper(x) + only_b(x) + only_b(x)\n",
        ),
        ("julia", "b.jl", "helper(y) = y\nonly_b(y) = y\n"),
        ("julia", "c.jl", "helper(y) = y\n"),
    ]);
    // Each `helper` reference puts a half on each edge.
    assert_eq!(g.edge("main.jl", "b.jl").unwrap().weight, 3);
    assert_eq!(g.edge("main.jl", "c.jl").unwrap().weight, 1);
}

#[test]
fn a_split_reference_survives_rounding_on_both_edges() {
    let g = Built::new(&[
        (
            "julia",
            "main.jl",
            "include(\"b.jl\")\ninclude(\"c.jl\")\nuse(x) = helper(x)\n",
        ),
        ("julia", "b.jl", "helper(y) = y\n"),
        ("julia", "c.jl", "helper(y) = y\n"),
    ]);
    // Half a reference on each edge floors at one rather than rounding to none.
    assert_eq!(g.edge("main.jl", "b.jl").unwrap().weight, 1);
    assert_eq!(g.edge("main.jl", "c.jl").unwrap().weight, 1);
}

#[test]
fn file_graph_carries_no_self_edge() {
    let g = Built::new(&[
        (
            "julia",
            "a.jl",
            "include(\"b.jl\")\nh1(x) = x\nh2(x) = h1(x) + h1(x) + h1(x)\nuse(x) = h1(x) + h2(x) + bhelp(x)\n",
        ),
        ("julia", "b.jl", "bhelp(y) = y\n"),
    ]);
    assert!(!g.graph.edges.keys().any(|(a, b)| a == b));
    assert!(g.edge("a.jl", "b.jl").is_some());
}

#[test]
fn file_graph_holds_a_file_with_no_edges_either_way() {
    let g = Built::new(&[
        ("julia", "a.jl", "include(\"b.jl\")\nuse(x) = bhelp(x)\n"),
        ("julia", "b.jl", "bhelp(y) = y\n"),
        ("julia", "lonely.jl", "# nothing to see\n"),
    ]);
    // Every corpus file is a node, the denominator of every corpus-relative score.
    assert_eq!(g.graph.len(), 3);
    let lonely = g.node("lonely.jl");
    // It holds no unit, so its representative line is the file's first.
    assert_eq!(g.graph.first_line[lonely], 1);
    assert!(
        !g.graph
            .edges
            .keys()
            .any(|&(a, b)| a == lonely || b == lonely)
    );
}

#[test]
fn file_graph_records_the_import_statement_admitting_an_edge() {
    let cases = [
        (
            [
                ("julia", "a.jl", "\ninclude(\"b.jl\")\nuse(x) = bhelp(x)\n"),
                ("julia", "b.jl", "bhelp(y) = y\n"),
            ],
            "a.jl",
            "b.jl",
        ),
        (
            [
                ("python", "u.py", "def helper(x):\n    return x\n"),
                (
                    "python",
                    "m.py",
                    "\nfrom .u import helper\ndef use(a):\n    return helper(a)\n",
                ),
            ],
            "m.py",
            "u.py",
        ),
        (
            [
                ("rust", "foo.rs", "pub fn helper() -> i32 { 1 }\n"),
                (
                    "rust",
                    "main.rs",
                    "\nuse crate::foo::helper;\nfn run() -> i32 { helper() }\n",
                ),
            ],
            "main.rs",
            "foo.rs",
        ),
    ];
    // The edit for a dependency against the grain is "remove this import", in every
    // linkage model: an include splice, a from-import, a use declaration.
    for (spec, from, to) in cases {
        let g = Built::new(&spec);
        let sites: Vec<_> = g
            .edge(from, to)
            .unwrap()
            .declared
            .iter()
            .map(|l| (l.file.as_str(), l.line))
            .collect();
        assert_eq!(sites, [(from, 2)]);
    }
}

#[test]
fn file_graph_draws_no_edge_a_files_linkage_does_not_admit() {
    let g = Built::new(&[
        ("julia", "a.jl", "f(x) = helper(x)\n"),
        ("julia", "b.jl", "helper(y) = y\n"),
    ]);
    assert!(g.graph.edges.is_empty());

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
    // The import names `helper` and not `other`, so only `helper` is evidence.
    assert_eq!(g.edge("m.py", "u.py").unwrap().names, ["helper"]);
}

#[test]
fn module_graph_contracts_files_by_directory() {
    let g = Built::new(&[
        ("julia", "core/a.jl", "ca(x) = apihelper(x) + cb(x)\n"),
        ("julia", "core/b.jl", "cb(x) = x\n"),
        (
            "julia",
            "api/c.jl",
            "include(\"../core/a.jl\")\ninclude(\"../core/b.jl\")\nusec(x) = ca(x) + ca(x + 1) + cb(x) + cb(x + 1) + cb(x + 2)\napihelper(y) = y\n",
        ),
    ]);
    let mg = &g.graph.modules;
    assert_eq!(mg.groups, ["api", "core"]);
    let (api, core) = (mg.index("api").unwrap(), mg.index("core").unwrap());
    assert_eq!(mg.members[core], [g.node("core/a.jl"), g.node("core/b.jl")]);
    // api/c.jl names `ca` twice and `cb` three times; core/a.jl names `apihelper` once.
    assert_eq!(mg.edges[&(api, core)], 5);
    assert_eq!(mg.edges[&(core, api)], 1);
    // core/a.jl -> core/b.jl sits inside one directory and contracts to nothing.
    assert!(!mg.edges.contains_key(&(core, core)));
}

#[test]
fn a_rust_module_file_groups_with_the_directory_of_its_submodules() {
    let g = Built::new(&[
        ("rust", "src/lib.rs", "mod shapes;\nmod util;\n"),
        (
            "rust",
            "src/shapes.rs",
            "mod circle;\npub use circle::area;\n",
        ),
        (
            "rust",
            "src/shapes/circle.rs",
            "pub fn area() -> u32 { 1 }\n",
        ),
        ("rust", "src/util.rs", "pub fn id(x: u32) -> u32 { x }\n"),
    ]);
    let mg = &g.graph.modules;
    assert_eq!(mg.groups, ["src", "src/shapes"]);
    let (src, shapes) = (mg.index("src").unwrap(), mg.index("src/shapes").unwrap());
    assert_eq!(
        mg.members[src],
        [g.node("src/lib.rs"), g.node("src/util.rs")]
    );
    assert_eq!(
        mg.members[shapes],
        [g.node("src/shapes.rs"), g.node("src/shapes/circle.rs")]
    );
}

#[test]
fn a_julia_file_named_like_a_directory_keeps_its_own_directory() {
    let g = Built::new(&[
        ("julia", "src/Shapes.jl", "include(\"Shapes/circle.jl\")\n"),
        ("julia", "src/Shapes/circle.jl", "area() = 1\n"),
    ]);
    let mg = &g.graph.modules;
    let src = mg.index("src").unwrap();
    assert_eq!(mg.members[src], [g.node("src/Shapes.jl")]);
}

#[test]
fn edge_names_are_capped_and_the_true_count_kept() {
    let defs = (1..=12)
        .map(|i| format!("d{i}(y) = y\n"))
        .collect::<Vec<_>>()
        .concat();
    let calls: Vec<String> = (1..=12).map(|i| format!("d{i}(x)")).collect();
    let a = format!(
        "include(\"b.jl\")\nuse(x) = {} + d1(x) + d1(x)\n",
        calls.join(" + ")
    );
    let g = Built::new(&[("julia", "a.jl", &a), ("julia", "b.jl", &defs)]);
    let edge = g.edge("a.jl", "b.jl").unwrap();
    assert_eq!(edge.names.len(), EDGE_NAMES_MAX);
    assert_eq!(edge.name_count, 12);
    assert!(edge.names.iter().any(|n| n == "d1"));
    assert!(edge.names.is_sorted());
    assert_eq!(edge.weight, 14);
}

#[test]
fn a_single_file_corpus_builds_a_file_graph_with_no_edges() {
    let g = Built::new(&[("julia", "a.jl", "helper() = 1\nf() = helper()\n")]);
    assert_eq!(g.graph.len(), 1);
    assert_eq!(g.graph.first_line, [1]);
    assert!(g.graph.edges.is_empty());
}

#[test]
fn file_graph_counts_a_reference_to_an_exported_typescript_type_alias() {
    let g = Built::new(&[
        (
            "typescript",
            "src/a.ts",
            "export type Row = { a: number };\n",
        ),
        (
            "typescript",
            "src/b.ts",
            "import type { Row } from './a';\nexport function f(r: Row) { return r.a; }\n",
        ),
    ]);
    // The import's own name and the parameter's type both cross to `a.ts`.
    let edge = g.edge("src/b.ts", "src/a.ts").unwrap();
    assert_eq!(edge.weight, 2);
    assert_eq!(edge.names, ["Row"]);
}

#[test]
fn the_file_graph_is_identical_at_any_thread_count() {
    let mut owned = vec![(
        "mod.jl".to_owned(),
        (1..=16)
            .map(|i| format!("include(\"f{i}.jl\")\n"))
            .collect::<Vec<_>>()
            .concat(),
    )];
    for i in 1..=16 {
        let body = match i {
            1 => "g1(x) = shared(x)\nshared(y) = y\n".to_owned(),
            2 => "g2(x) = g1(x) + shared(x)\nshared(y) = y + 1\n".to_owned(),
            _ => format!("g{i}(x) = g{}(x) + shared(x) + {i}\n", i - 1),
        };
        owned.push((format!("f{i}.jl"), body));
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
                build_file_graph(&files, &table, &resolve_linkage(&files, &table))
            })
    };
    let one = run(1);
    assert!(!one.edges.is_empty());
    for threads in [2, 4, 8] {
        assert_eq!(run(threads), one);
    }
}
