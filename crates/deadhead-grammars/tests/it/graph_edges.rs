use crate::support;
use crate::support::indexer;

use std::collections::BTreeMap;
use std::ops::Range;

use deadhead_core::{
    COHESION_UBIQUITY, FileView, FlatTree, GrammarSource, NestedSpans, QueryIndex, binding_groups,
    binding_reference_edges, callees_by_unit,
};
use deadhead_grammars::Registry;
use indexer::Indexer;
use support::fixtures;

struct Indexed {
    flat: FlatTree,
    index: QueryIndex,
    source: String,
}

impl Indexed {
    fn new(registry: &Registry, lang: &str, source: &str) -> Self {
        let (flat, index) = Indexer::new(registry.language(lang).unwrap()).index(source);
        Self {
            flat,
            index,
            source: source.to_owned(),
        }
    }

    fn view(&self) -> FileView<'_> {
        FileView::new(&self.flat, &self.index, &self.source)
    }

    /// How many components `binding_groups` joins the callables into.
    fn components(&self) -> usize {
        let v = self.view();
        let units = self.index.units();
        let mut root: Vec<usize> = (0..units.len()).collect();
        for group in binding_groups(&v, COHESION_UBIQUITY) {
            let members: Vec<_> = group
                .into_iter()
                .filter(|&u| v.is_callable(&units[u]))
                .collect();
            for w in members.windows(2) {
                let (a, b) = (find(&root, w[0]), find(&root, w[1]));
                root[a.max(b)] = a.min(b);
            }
        }
        (0..units.len())
            .filter(|&u| v.is_callable(&units[u]) && find(&root, u) == u)
            .count()
    }
}

/// Asserts each source's callables form one component (`true`) or several (`false`).
fn assert_cohesion(lang: &str, cases: &[(&str, bool)]) {
    let registry = Registry::new();
    for &(src, cohesive) in cases {
        let i = Indexed::new(&registry, lang, src);
        assert_eq!(i.components() <= 1, cohesive, "{lang}: {src}");
    }
}

#[test]
fn a_callable_bound_to_a_name_is_the_target_of_a_reference_to_that_name() {
    let registry = Registry::new();
    let i = Indexed::new(
        &registry,
        "typescript",
        "const helper = () => 1;\nconst one = () => helper();\nfunction outer() { const inner = () => 2; return inner(); }\n",
    );
    let v = i.view();
    let name = |u: usize| v.unit_name(&i.index.units()[u]);
    let edges: BTreeMap<_, _> = binding_reference_edges(&v)
        .into_iter()
        .map(|((a, b), w)| ((name(a), name(b)), w))
        .collect();
    // The bound name sits in the declarator, outside the arrow, and still names the arrow:
    // a nested one is the unit its enclosing function reached for.
    assert_eq!(
        edges,
        BTreeMap::from([(("one", "helper"), 1), (("outer", "inner"), 1)])
    );
}

#[test]
fn callees_by_unit_across_languages() {
    let registry = Registry::new();
    let cases = [
        ("python", "def f(x):\n    a(x)\n    obj.b(x)\n    a(x)\n", 2),
        ("javascript", "function f(x) { a(x); obj.b(x); a(x); }", 2),
        ("go", "func f() {\n  g()\n  x.M()\n}\n", 2),
        ("java", "class C { void f() { g(); h(); g(); } }", 2),
        ("c", "int f() { g(); s.h(); return 0; }", 2),
        ("cpp", "void f() { g(); x.m(); std::h(); }", 3),
        ("rust", "fn f() { g(); x.m(); a::b::h(); }", 3),
        ("ruby", "def f\n  g(1)\n  x.m(1)\nend\n", 2),
        ("php", "<?php function f() { g(); $x->m(); A\\h(); }", 3),
        ("bash", "f() {\n  echo hi\n  grep foo bar\n}\n", 2),
        // The method name is the callee; the receiver is not part of the fan.
        ("python", "def f(x, y):\n    x.push(1)\n    y.push(2)\n", 1),
    ];
    for (lang, src, want) in cases {
        let i = Indexed::new(&registry, lang, src);
        let callable = i
            .index
            .units()
            .iter()
            .position(|u| i.view().is_callable(u))
            .unwrap();
        assert_eq!(
            callees_by_unit(&i.view())[callable].len(),
            want,
            "{lang}: {src}"
        );
    }
}

#[test]
fn binding_groups_link_typescript_methods_through_this() {
    assert_cohesion(
        "typescript",
        &[
            (
                "class Store {\n  private count = 0;\n  bump(): void { this.count += 1; }\n  read(): number { return this.count; }\n}\n",
                true,
            ),
            (
                "class Holder {\n  constructor(private readonly items: string[]) {}\n  first(): string { return this.items[0]; }\n}\n",
                true,
            ),
            (
                "class Runner {\n  start(): void { [1, 2].forEach(n => this.step(n)); }\n  step(n: number): void { }\n}\n",
                true,
            ),
            (
                "class Pair {\n  private a = 0;\n  private b = 0;\n  getA(): number { return this.a; }\n  getB(): number { return this.b; }\n}\n",
                false,
            ),
        ],
    );
}

#[test]
fn binding_groups_link_javascript_methods_through_this() {
    assert_cohesion(
        "javascript",
        &[
            (
                "class Store {\n  count = 0;\n  bump() { this.count += 1; }\n  read() { return this.count; }\n}\n",
                true,
            ),
            (
                "class Runner {\n  start() { [1].forEach(n => this.step(n)); }\n  step(n) { }\n}\n",
                true,
            ),
            (
                "class Pair {\n  a = 0;\n  b = 0;\n  getA() { return this.a; }\n  getB() { return this.b; }\n}\n",
                false,
            ),
        ],
    );
}

#[test]
fn binding_groups_link_java_methods_through_this() {
    assert_cohesion(
        "java",
        &[
            (
                "class Store {\n  private int count = 0;\n  void bump() { this.count += 1; }\n  int read() { return count; }\n}\n",
                true,
            ),
            (
                "class Runner {\n  void start() { java.util.List.of(1).forEach(n -> this.step(n)); }\n  void step(int n) { }\n}\n",
                true,
            ),
            (
                "class Pair {\n  private int a, b;\n  int getA() { return this.a; }\n  int getB() { return this.b; }\n}\n",
                false,
            ),
        ],
    );
}

#[test]
fn binding_groups_link_php_methods_through_this() {
    assert_cohesion(
        "php",
        &[
            (
                "<?php\nclass Store {\n  private $count = 0;\n  function bump() { $this->count += 1; }\n  function read() { return $this->count; }\n}\n",
                true,
            ),
            (
                "<?php\nclass Holder {\n  function __construct(private array $items) {}\n  function first() { return $this->items[0]; }\n}\n",
                true,
            ),
            (
                "<?php\nclass Runner {\n  function start() { array_map(fn($n) => $this->step($n), [1]); }\n  function step($n) { }\n}\n",
                true,
            ),
            (
                "<?php\nclass Pair {\n  private $a = 0;\n  private $b = 0;\n  function getA() { return $this->a; }\n  function getB() { return $this->b; }\n}\n",
                false,
            ),
        ],
    );
}

#[test]
fn binding_groups_link_ruby_methods_through_this() {
    assert_cohesion(
        "ruby",
        &[
            (
                "class Store\n  def initialize\n    @count = 0\n  end\n  def bump\n    @count += 1\n  end\n  def read\n    @count\n  end\nend\n",
                true,
            ),
            (
                "class Runner\n  def start\n    [1].each { |n| self.step(n) }\n  end\n  def step(n)\n    n\n  end\nend\n",
                true,
            ),
            (
                "class A\n  def initialize\n    @v = 0\n  end\n  def read\n    @v\n  end\nend\nclass B\n  def initialize\n    @v = 0\n  end\n  def read\n    @v\n  end\nend\n",
                false,
            ),
        ],
    );
}

#[test]
fn binding_groups_link_rust_methods_through_this() {
    assert_cohesion(
        "rust",
        &[
            (
                "struct Store { count: i32 }\nimpl Store {\n  fn bump(&mut self) { self.count += 1; }\n  fn read(&self) -> i32 { self.count }\n}\n",
                true,
            ),
            (
                "struct Runner;\nimpl Runner {\n  fn start(&self) { [1].iter().for_each(|n| self.step(*n)); }\n  fn step(&self, n: i32) { }\n}\n",
                true,
            ),
            // Only a `self` access is a use: the same field read off another value links
            // nothing.
            (
                "struct Pair { a: i32 }\nimpl Pair {\n  fn get(&self) -> i32 { self.a }\n}\nfn other(p: Pair) -> i32 { p.a }\n",
                false,
            ),
        ],
    );
}

#[test]
fn binding_groups_link_cpp_methods_through_this() {
    assert_cohesion(
        "cpp",
        &[
            (
                "class Store {\n  int count = 0;\n  void bump() { this->count += 1; }\n  int read() { return count; }\n};\n",
                true,
            ),
            (
                "class Runner {\n  void start() { auto f = [this](int n) { this->step(n); }; f(1); }\n  void step(int n) { }\n};\n",
                true,
            ),
            (
                "class Pair {\n  int* a;\n  int b;\n  int getA() { return *this->a; }\n  int getB() { return this->b; }\n};\n",
                false,
            ),
        ],
    );
}

#[test]
fn binding_groups_link_a_callable_bound_to_a_name_to_its_callers() {
    let cases = [
        (
            "typescript",
            "const quoted = (t: string) => t.trim();\nexport const literal = (t: string) => quoted(t);\n",
            true,
        ),
        (
            "javascript",
            "const quoted = (t) => t.trim();\nexport const literal = (t) => quoted(t);\n",
            true,
        ),
        (
            "typescript",
            "const quoted = function (t: string) { return t; };\nexport const literal = (t: string) => quoted(t);\n",
            true,
        ),
        (
            "javascript",
            "const quoted = function (t) { return t; };\nexport const literal = (t) => quoted(t);\n",
            true,
        ),
        (
            "typescript",
            "const quoted = (t: string) => t;\nexport const literal = (t: string) => t;\n",
            false,
        ),
    ];
    for (lang, src, cohesive) in cases {
        assert_cohesion(lang, &[(src, cohesive)]);
    }
}

fn table(typed: &str) -> String {
    format!(
        "const isNumber = (v{typed}) => typeof v === 'number';\nconst isNames = (v{typed}) => Array.isArray(v);\nconst SHAPE = {{ order: isNames, sizes: (v{typed}) => Object.values(v).every(isNumber) }};\nexport function check(saved{typed}) {{ return Object.entries(SHAPE).every(([k, fits]) => fits(saved[k])); }}\n"
    )
}

fn nested(typed: &str) -> String {
    format!(
        "const SIZES = {{ check: (v{typed}) => typeof v === 'number' }};\nconst ORDER = {{ check: (v{typed}) => Array.isArray(v) }};\nconst RULES = [SIZES, ORDER];\nconst ALL = [RULES];\nexport function check(saved{typed}) {{ return ALL.flat().every(rule => rule.check(saved)); }}\n"
    )
}

fn shared(inner: &str) -> String {
    format!(
        "const BASE = {inner};\nconst A = {{ a: (v: any) => v + 1, base: BASE }};\nconst B = {{ b: (v: any) => v - 1, base: BASE }};\nexport function f(x: any) {{ return A.a(x); }}\nexport function g(x: any) {{ return B.b(x); }}\n"
    )
}

#[test]
fn binding_groups_link_a_values_callables_to_the_units_that_read_its_name() {
    // `SHAPE` is no unit, so the arrows its initialiser holds and the helpers it names
    // belong to it, and through its name to the function that reads the table.
    assert_cohesion("typescript", &[(&table(": any"), true)]);
    assert_cohesion("javascript", &[(&table(""), true)]);
    // A table nothing reads stays apart from the function beside it.
    assert_cohesion(
        "typescript",
        &[(
            "const isNames = (v: any) => Array.isArray(v);\nconst SHAPE = { order: isNames };\nexport function check(saved: any) { return saved; }\n",
            false,
        )],
    );
    // A table listing other tables holds what they hold.
    assert_cohesion("typescript", &[(&nested(": any"), true)]);
    assert_cohesion("javascript", &[(&nested(""), true)]);
    assert_cohesion(
        "typescript",
        &[(
            "const SIZES = { check: (v: any) => typeof v === 'number' };\nconst ORDER = { check: (v: any) => Array.isArray(v) };\nconst ALL = [SIZES, ORDER];\nexport function check(saved: any) { return saved; }\n",
            false,
        )],
    );
    // Two tables naming one table of arrows bring their readers together through it, a
    // cycle between tables ends the walk, and a shared table with no callables links
    // nothing.
    assert_cohesion("typescript", &[(&shared("{ check: (v: any) => v }"), true)]);
    assert_cohesion("typescript", &[(&shared("{ limit: 1 }"), false)]);
    assert_cohesion(
        "typescript",
        &[(
            "const A = { a: (v: any) => v, next: () => B };\nconst B = { b: (v: any) => v, prev: A };\nexport function f(x: any) { return A.a(x); }\n",
            true,
        )],
    );
    // Nothing reads `api`, so its unrelated members stay apart, as a class's would.
    assert_cohesion(
        "typescript",
        &[(
            "export const api = { load(id: string) { return id; }, save(x: number) { return x; } };\n",
            false,
        )],
    );
    assert_cohesion(
        "javascript",
        &[(
            "export const Store = class { a() { return 1; } b() { return 2; } };\n",
            false,
        )],
    );
}

#[test]
fn binding_groups_link_typescript_units_through_a_shared_type() {
    let uses = "export function f(r: Row) { return r.a; }\nexport function g(r: Row) { return r.a + 1; }\n";
    let mut cases: Vec<(String, bool)> = [
        "type Row = { a: number };\n",
        "import type { Row } from './rows';\n",
        "import { type Row } from './rows';\n",
        "import type { Base as Row } from './rows';\n",
        "import type Row from './rows';\n",
    ]
    .iter()
    .map(|head| (format!("{head}{uses}"), true))
    .collect();
    // A type alias declared inside a function binds there, so a same-named one elsewhere is
    // apart, and an imported value is a shared utility rather than a shared concern.
    cases.push(("function f() { type Opts = { a: number }; const x: Opts = { a: 1 }; return x.a; }\nfunction g() { type Opts = { b: string }; const y: Opts = { b: '' }; return y.b; }\n".to_owned(), false));
    cases.push(("import { quoted } from './q';\nexport function f(t: string) { return quoted(t); }\nexport function g(t: string) { return quoted(t) + 1; }\n".to_owned(), false));
    let cases: Vec<(&str, bool)> = cases.iter().map(|(s, c)| (s.as_str(), *c)).collect();
    assert_cohesion("typescript", &cases);
}

#[test]
fn binding_groups_keep_a_typescript_type_apart_from_a_same_named_value() {
    let value = "const Shape = { check: (v: unknown) => typeof v === 'object' };\n";
    let ty = "type Shape = { a: number };\n";
    let reader = "export function valid(v: unknown) { return Shape.check(v); }\n";
    assert_cohesion(
        "typescript",
        &[
            (&format!("{ty}{value}{reader}"), true),
            (&format!("{value}{ty}{reader}"), true),
            // One function reads the type and the other the value: two concerns.
            (
                "const Status = { A: 'a' };\ntype Status = 'a';\nexport function f(s: Status) { return s; }\nexport function g() { return Status.A; }\n",
                false,
            ),
        ],
    );
}

/// The innermost span containing `range` by scanning every span, keeping the first of the
/// smallest: the reference `NestedSpans` must agree with.
fn scan(spans: &[Range<usize>], range: &Range<usize>, skip: Option<usize>) -> Option<usize> {
    let mut best = None;
    let mut best_len = usize::MAX;
    for (i, s) in spans.iter().enumerate() {
        if Some(i) != skip && s.start <= range.start && range.end <= s.end && s.len() < best_len {
            best = Some(i);
            best_len = s.len();
        }
    }
    best
}

#[test]
fn nested_spans_agree_with_a_scan_on_every_fixture() {
    let registry = Registry::new();
    for profile in registry.profiles() {
        let mut indexer = Indexer::new(profile);
        for file in fixtures(profile) {
            let source = std::fs::read_to_string(&file).unwrap();
            let (flat, index) = indexer.index(&source);
            let view = FileView::new(&flat, &index, &source);
            let spans: Vec<_> = index.units().iter().map(|u| view.unit_span(u)).collect();
            let nested = NestedSpans::new(spans.clone());
            let label = file.display();
            for n in flat.descendants(flat.root()) {
                let r = flat.byte_range(n);
                assert_eq!(
                    nested.innermost(&r, None),
                    scan(&spans, &r, None),
                    "{label}"
                );
            }
            for (ui, s) in spans.iter().enumerate() {
                assert_eq!(
                    nested.innermost(s, Some(ui)),
                    scan(&spans, s, Some(ui)),
                    "{label}"
                );
            }
        }
    }
}

/// The union-find root of `x`.
fn find(root: &[usize], mut x: usize) -> usize {
    while root[x] != x {
        x = root[x];
    }
    x
}
