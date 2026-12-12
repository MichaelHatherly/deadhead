//! `:unreferenced` over inline sources across the bundled languages. Ports Dendro.jl's
//! `test/unreferenced.jl`: each case builds a tiny corpus and checks which private
//! definitions the dead-code pass reaches.

use crate::support::digests;

use std::collections::BTreeSet;

use deadhead_core::{
    Band, Finding, FindingKind, cluster_unreferenced, corpus_symbols, resolve_linkage,
};
use deadhead_lua::LuaHost;
use digests::digest;

fn unreferenced_with(spec: &[(&str, &str, &str)], roots: &[String]) -> Vec<Finding> {
    let files = digest(spec);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table);
    cluster_unreferenced(&files, &table, &linkage, roots)
}

fn unreferenced(spec: &[(&str, &str, &str)]) -> Vec<Finding> {
    unreferenced_with(spec, &[])
}

/// The `(file, unit)` sites flagged.
fn sites(spec: &[(&str, &str, &str)]) -> BTreeSet<(String, String)> {
    unreferenced(spec)
        .iter()
        .flat_map(|f| &f.locations)
        .map(|l| (l.file.clone(), l.unit.clone()))
        .collect()
}

fn set(items: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    items
        .iter()
        .map(|&(f, u)| (f.to_owned(), u.to_owned()))
        .collect()
}

// `entry` is public; it calls `helper` within the file, so neither is flagged.
#[test]
fn unreferenced_leaves_a_privately_called_helper_alone() {
    assert_eq!(
        unreferenced(&[(
            "julia",
            "a.jl",
            "export entry\nentry() = helper()\nhelper() = 1\n"
        )]),
        [] as [deadhead_core::Finding; 0]
    );
}

// Declared public, so a root: nothing inside the corpus need reference it.
#[test]
fn unreferenced_leaves_a_public_definition_with_no_caller_alone() {
    assert_eq!(
        unreferenced(&[("julia", "a.jl", "export lonely\nlonely() = 1\n")]),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn unreferenced_leaves_an_exported_typescript_type_alias_alone() {
    assert_eq!(
        unreferenced(&[("typescript", "a.ts", "export type Row = { a: number };\n")]),
        [] as [deadhead_core::Finding; 0]
    );
}

// A generator declaration defines its name: a private one nothing calls is dead, an
// exported one is public.
#[test]
fn unreferenced_reads_a_generator_declaration_ecmascript() {
    for (lang, file) in [("javascript", "a.js"), ("typescript", "a.ts")] {
        let src = "export function* kept() {\n  yield 1;\n}\nfunction* dead() {\n  yield 2;\n}\n";
        assert_eq!(
            sites(&[(lang, file, src)]),
            set(&[(file, "dead")]),
            "{lang}"
        );
    }
}

#[test]
fn unreferenced_flags_a_private_definition_nothing_names() {
    let found = unreferenced(&[("julia", "a.jl", "export keep\nkeep() = 1\ndead() = 2\n")]);
    assert_eq!(found.len(), 1);
    let f = &found[0];
    assert_eq!(f.metric, "unreferenced");
    assert_eq!(f.kind, FindingKind::Flag);
    assert_eq!(f.absolute, Band::High);
    assert_eq!(f.value, None);
    assert!(!f.suppressed);
    assert_eq!(f.locations.len(), 1);
    assert_eq!(f.locations[0].file, "a.jl");
    assert_eq!(f.locations[0].line, 3);
    assert_eq!(f.locations[0].unit, "dead");
}

// `foo` and `bar` reference each other, but no path reaches them from a root.
#[test]
fn unreferenced_flags_a_dead_mutually_recursive_private_cluster() {
    assert_eq!(
        sites(&[(
            "julia",
            "a.jl",
            "export entry\nentry() = 1\nfoo() = bar()\nbar() = foo()\n"
        )]),
        set(&[("a.jl", "foo"), ("a.jl", "bar")])
    );
}

// The mutual recursion crosses the splice; `entry`/`shared` stay live through a cross-file
// edge.
#[test]
fn unreferenced_flags_a_dead_cluster_split_across_files() {
    assert_eq!(
        sites(&[
            ("julia", "mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
            (
                "julia",
                "a.jl",
                "export entry\nentry() = shared()\nfoo() = bar()\n"
            ),
            ("julia", "b.jl", "shared() = 1\nbar() = foo()\n"),
        ]),
        set(&[("a.jl", "foo"), ("b.jl", "bar")])
    );
}

// `entry` names `B.wrapper`, which names `A.callee`: both submodule definitions are live.
#[test]
fn unreferenced_follows_a_reference_qualified_by_its_module() {
    assert!(sites(&[
        (
            "julia",
            "mod.jl",
            "module M\npublic entry\ninclude(\"a.jl\")\ninclude(\"b.jl\")\nentry() = B.wrapper()\nend\n"
        ),
        ("julia", "a.jl", "module A\ncallee() = 1\nend\n"),
        ("julia", "b.jl", "module B\nwrapper() = A.callee()\nend\n"),
    ])
    .is_empty());
}

// Qualified resolution carries liveness to the name written, not to the whole module.
#[test]
fn unreferenced_flags_a_module_nested_definition_nothing_qualifies() {
    assert_eq!(
        sites(&[
            (
                "julia",
                "mod.jl",
                "module M\npublic entry\ninclude(\"a.jl\")\nentry() = A.callee()\nend\n"
            ),
            ("julia", "a.jl", "module A\ncallee() = 1\ndead() = 2\nend\n"),
        ]),
        set(&[("a.jl", "dead")])
    );
}

// A nested module is reached by either the whole path or its innermost name.
#[test]
fn unreferenced_reads_a_full_module_path_as_a_qualifier() {
    assert!(sites(&[
        (
            "julia",
            "mod.jl",
            "module M\npublic entry\ninclude(\"a.jl\")\nentry() = Outer.Inner.deep() + Inner.shallow()\nend\n"
        ),
        (
            "julia",
            "a.jl",
            "module Outer\nmodule Inner\ndeep() = 1\nshallow() = 2\nend\nend\n"
        ),
    ])
    .is_empty());
}

// `helper` joins M's namespace through the splice, so `M.helper` reaches it.
#[test]
fn unreferenced_follows_a_reference_qualified_by_the_module_a_file_splices_into() {
    assert!(sites(&[
        (
            "julia",
            "mod.jl",
            "module M\npublic entry\ninclude(\"a.jl\")\ninclude(\"b.jl\")\nentry() = B.wrapper()\nend\n"
        ),
        ("julia", "a.jl", "helper() = 1\n"),
        ("julia", "b.jl", "module B\nwrapper() = M.helper()\nend\n"),
    ])
    .is_empty());
}

// `SCALE` sits in `M`'s own body and `a.jl` is spliced into `M`, so its bare name reaches it.
#[test]
fn unreferenced_follows_a_bare_reference_back_into_the_module_body() {
    assert!(
        sites(&[
            (
                "julia",
                "mod.jl",
                "module M\npublic entry\nconst SCALE = 2\ninclude(\"a.jl\")\nend\n"
            ),
            ("julia", "a.jl", "entry(x) = x * SCALE\n"),
        ])
        .is_empty()
    );
}

// `y.jl` is spliced into `X`, itself spliced into `M`, so `deep` answers to `X.deep`.
#[test]
fn unreferenced_reads_a_nested_splice_as_the_innermost_module() {
    assert!(
        sites(&[
            (
                "julia",
                "mod.jl",
                "module M\npublic entry\ninclude(\"x.jl\")\nentry() = X.deep()\nend\n"
            ),
            ("julia", "x.jl", "module X\ninclude(\"y.jl\")\nend\n"),
            ("julia", "y.jl", "deep() = 1\n"),
        ])
        .is_empty()
    );
}

// `row.total` reads a field; the same-named definition in another file stays dead.
#[test]
fn unreferenced_does_not_read_a_field_access_as_a_bare_reference() {
    assert_eq!(
        sites(&[
            ("julia", "mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
            ("julia", "a.jl", "total() = 1\n"),
            (
                "julia",
                "b.jl",
                "read_total(row) = row.total\nread_total(nothing)\n"
            ),
        ]),
        set(&[("a.jl", "total")])
    );
}

// The bare `main()` runs unconditionally, so `main` is a root; `work` is reached through it.
#[test]
fn unreferenced_leaves_a_definition_reached_from_top_level_code_alone() {
    assert_eq!(
        unreferenced(&[("julia", "a.jl", "main()\nmain() = work()\nwork() = 1\n")]),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn unreferenced_respects_deadhead_ignore() {
    let found = unreferenced(&[(
        "julia",
        "a.jl",
        "export keep\nkeep() = 1\n# deadhead-ignore: unreferenced\ndead() = 2\n",
    )]);
    assert_eq!(found.len(), 1);
    assert!(found[0].suppressed);
}

// Name resolution cannot tell overloads apart, so reaching one reaches all.
#[test]
fn unreferenced_keeps_every_overload_of_a_referenced_name_alive() {
    assert_eq!(
        unreferenced(&[(
            "julia",
            "a.jl",
            "export entry\nentry() = render(1)\nrender(x::Int) = 1\nrender(x::String) = 2\n"
        )]),
        [] as [deadhead_core::Finding; 0]
    );
}

// The b.jl method is the same function as the a.jl one the call binds to; a same-named
// function in another module, which the call cannot name, stays dead.
#[test]
fn unreferenced_keeps_a_method_defined_in_another_file_of_the_module_alive() {
    let module: [(&str, &str, &str); 3] = [
        (
            "julia",
            "mod.jl",
            "module M\nexport entry\ninclude(\"a.jl\")\ninclude(\"b.jl\")\nend\n",
        ),
        ("julia", "a.jl", "entry() = render(1)\nrender(x::Int) = 1\n"),
        ("julia", "b.jl", "render(x::String) = 2\n"),
    ];
    assert!(sites(&module).is_empty());
    let mut with_other = module.to_vec();
    with_other.push((
        "julia",
        "other.jl",
        "module Other\nrender(x::Float64) = 3\nend\n",
    ));
    assert_eq!(sites(&with_other), set(&[("other.jl", "render")]));
}

// A route macro registers `handler`, so it roots the search, and `helper` lives through it.
#[test]
fn unreferenced_roots_a_macro_consumed_definition() {
    assert_eq!(
        unreferenced(&[(
            "julia",
            "a.jl",
            "@GET \"/x\" function handler(req)\n    helper()\nend\nhelper() = 1\n"
        )]),
        [] as [deadhead_core::Finding; 0]
    );
}

// `@inline` annotates ordinary code, so it does not root.
#[test]
fn unreferenced_flags_a_definition_under_a_transparent_macro() {
    assert_eq!(
        sites(&[(
            "julia",
            "a.jl",
            "export keep\nkeep() = 1\n@inline dead() = 2\n"
        )]),
        set(&[("a.jl", "dead")])
    );
}

// The macro consumes the `begin` block, not the definition inside it.
#[test]
fn unreferenced_does_not_root_a_helper_nested_in_a_macro_block() {
    assert_eq!(
        sites(&[(
            "julia",
            "a.jl",
            "@testitem \"t\" begin\n    inner() = 1\nend\n"
        )]),
        set(&[("a.jl", "inner")])
    );
}

#[test]
fn unreferenced_flags_a_dead_private_type_and_const() {
    assert_eq!(
        sites(&[(
            "julia",
            "a.jl",
            "export keep\nkeep() = 1\nstruct Dead end\nconst GONE = 1\n"
        )]),
        set(&[("a.jl", "Dead"), ("a.jl", "GONE")])
    );
}

// A class body's references belong to the class, so a helper only a dead class uses dies
// with it: a method, a field initialiser, a static and a getter alike.
#[test]
fn unreferenced_reads_a_class_bodys_references_as_the_classs() {
    let ecmascript = "function viaMethod() { return 1; }\nfunction viaField() { return 2; }\n\
                      function viaStatic() { return 3; }\nfunction viaGetter() { return 4; }\n\
                      class Dead {\n  f = viaField();\n  static s = viaStatic();\n\
                      m() { return viaMethod(); }\n  get g() { return viaGetter(); }\n}\n\
                      export const live = 1;\n";
    let expected = |file| {
        set(&[
            (file, "Dead"),
            (file, "viaMethod"),
            (file, "viaField"),
            (file, "viaStatic"),
            (file, "viaGetter"),
        ])
    };
    assert_eq!(
        sites(&[("typescript", "a.ts", ecmascript)]),
        expected("a.ts")
    );
    assert_eq!(
        sites(&[("javascript", "a.js", ecmascript)]),
        expected("a.js")
    );
    assert_eq!(
        sites(&[(
            "python",
            "a.py",
            "def _helper():\n    return 1\nclass _Dead:\n    x = _helper()\n"
        )]),
        set(&[("a.py", "_Dead"), ("a.py", "_helper")])
    );
}

// A module-level `const` is a definition: an unused one is dead, and so is a helper only a
// dead arrow function calls. An exported one, or one another file imports, is alive.
#[test]
fn unreferenced_reads_a_module_level_const_as_a_definition_ecmascript() {
    for (lang, file, user) in [
        ("javascript", "a.js", "u.js"),
        ("typescript", "a.ts", "u.ts"),
    ] {
        let src = "function helperOfDeadArrow() { return 3; }\n\
                   const deadArrow = () => helperOfDeadArrow();\nconst deadTable = [7];\n\
                   export const live = 1;\nconst shared = 2;\nexport { shared };\n\
                   export function f() { const local = 1; return local; }\n";
        let uses = "import { shared } from './a';\nexport const g = () => shared;\n";
        assert_eq!(
            sites(&[(lang, file, src), (lang, user, uses)]),
            set(&[
                (file, "deadArrow"),
                (file, "deadTable"),
                (file, "helperOfDeadArrow")
            ]),
            "{lang}"
        );
    }
}

// An object literal's key names the property it defines and reads nothing, so it never
// keeps a same-named function alive. A shorthand key reads the variable it names.
#[test]
fn unreferenced_reads_an_object_literal_key_as_no_use_ecmascript() {
    for (lang, file) in [("javascript", "a.js"), ("typescript", "a.ts")] {
        let src = "function keyed() { return 1; }\nfunction shorthand() { return 2; }\n\
                   export function f(start) { return start({ keyed: 1, shorthand }); }\n";
        assert_eq!(
            sites(&[(lang, file, src)]),
            set(&[(file, "keyed")]),
            "{lang}"
        );
    }
}

// A const's initializer runs when the module loads, so what it names is reached from
// top-level code even when nothing reads the const. Only a function the const binds is
// its own.
#[test]
fn unreferenced_roots_what_a_consts_initializer_names() {
    let ts = "function handler() { return 1; }\nconst server = createServer(handler);\n\
              export const live = 1;\n";
    assert_eq!(
        sites(&[("typescript", "a.ts", ts)]),
        set(&[("a.ts", "server")])
    );
    let jl = "export keep\nkeep() = 1\nhelper() = 2\nconst TABLE = helper()\n";
    assert_eq!(sites(&[("julia", "a.jl", jl)]), set(&[("a.jl", "TABLE")]));
}

// A type declaration's references are its edges: a live type keeps the types it names
// alive, and a dead one takes them with it.
#[test]
fn unreferenced_reads_a_type_declarations_references_as_its_own() {
    let src = "interface InMember { n: number }\ninterface Extended { n: number }\n\
               type InAlias = { n: number };\ninterface A { m: InMember }\n\
               interface B extends Extended { k: number }\ntype C = InAlias;\n\
               export function keep(b: B): number { return b.k; }\n";
    assert_eq!(
        sites(&[("typescript", "a.ts", src)]),
        set(&[
            ("a.ts", "A"),
            ("a.ts", "InMember"),
            ("a.ts", "C"),
            ("a.ts", "InAlias")
        ])
    );
}

#[test]
fn unreferenced_reads_go_capitalisation_as_the_public_surface() {
    let src = "package m\nfunc Entry() int { return helper() }\nfunc helper() int { return 1 }\nfunc dead() int { return 2 }\n";
    assert_eq!(sites(&[("go", "m.go", src)]), set(&[("m.go", "dead")]));
}

// The runtime calls every package's `init` and package `main`'s `main`; `main` elsewhere, and
// a method of either name, is an ordinary name.
#[test]
fn unreferenced_roots_a_go_init_and_main() {
    let app = "package main\nfunc init() { register(parse) }\nfunc main() { run() }\nfunc init() {}\n\
               func register(f func()) {}\nfunc parse() {}\nfunc run() {}\nfunc dead() {}\n";
    let lib = "package lib\nfunc init() {}\nfunc main() {}\n";
    let methods = "package main\ntype T struct{}\nfunc (T) init() {}\nfunc (T) main() {}\n";
    assert_eq!(
        sites(&[
            ("go", "app/m.go", app),
            ("go", "lib/l.go", lib),
            ("go", "t/t.go", methods)
        ]),
        set(&[
            ("app/m.go", "dead"),
            ("lib/l.go", "main"),
            ("t/t.go", "init"),
            ("t/t.go", "main")
        ])
    );
}

#[test]
fn unreferenced_reads_a_python_leading_underscore_as_private() {
    let src = "def public_fn():\n    return 1\ndef _dead():\n    return 2\n";
    assert_eq!(sites(&[("python", "m.py", src)]), set(&[("m.py", "_dead")]));
}

// The cross-file import edge keeps the underscore-private name alive.
#[test]
fn unreferenced_reaches_a_private_python_name_through_an_import() {
    assert_eq!(
        sites(&[
            ("python", "main.py", "from helper import _used\n_used()\n"),
            (
                "python",
                "helper.py",
                "def _used():\n    return 1\ndef _dead():\n    return 2\n"
            ),
        ]),
        set(&[("helper.py", "_dead")])
    );
}

#[test]
fn unreferenced_reads_a_js_export_list_as_the_public_surface() {
    let src = "export function keep() { return used(); }\nfunction used() { return 1; }\nfunction dead() { return 2; }\n";
    assert_eq!(
        sites(&[("javascript", "m.js", src)]),
        set(&[("m.js", "dead")])
    );
}

// `Shape` is exported and named only in type positions elsewhere; it is public, and the
// reference resolves. A private interface lives through an annotation in its own file.
#[test]
fn unreferenced_reads_an_exported_typescript_interface_as_public() {
    let spec = [
        (
            "typescript",
            "shapes.ts",
            "export interface Shape { size: number }\n",
        ),
        (
            "typescript",
            "use.ts",
            "import type { Shape } from './shapes';\nexport class Box implements Shape { size = 1; }\nexport const all: Array<Shape> = [];\n",
        ),
    ];
    assert!(sites(&spec).is_empty());
    let files = digest(&spec);
    let table = corpus_symbols(&files);
    let reached: BTreeSet<&str> = resolve_linkage(&files, &table)
        .references
        .iter()
        .flat_map(|r| r.candidates.clone())
        .map(|di| table.defs[di].name.as_str())
        .collect();
    assert!(reached.contains("Shape"));

    let local = "interface Options { n: number }\ninterface Unused { m: number }\nexport function make(o: Options): number { return o.n; }\n";
    assert_eq!(
        sites(&[("typescript", "m.ts", local)]),
        set(&[("m.ts", "Unused")])
    );
}

// A property key binds no file-scope name, so it is never judged, and `boot` is live.
#[test]
fn unreferenced_reads_an_object_literal_method_as_a_property() {
    let src = "export const hooks = {\n  start() { boot(); },\n};\nfunction boot() { }\nfunction dead() { }\n";
    assert_eq!(
        sites(&[("typescript", "hooks.ts", src)]),
        set(&[("hooks.ts", "dead")])
    );
}

// `@app.route` hands `_handler` to a route table; `functools.cache` only annotates.
#[test]
fn unreferenced_roots_a_python_definition_a_decorator_registers() {
    let src = "@app.route('/')\ndef _handler():\n    return _helper()\ndef _helper():\n    return 1\n@functools.cache\ndef _dead():\n    return 2\n@register\nclass _Plugin:\n    pass\n";
    assert_eq!(sites(&[("python", "m.py", src)]), set(&[("m.py", "_dead")]));
}

// A lifecycle or injection annotation hands its method to the framework; a `java.lang`
// annotation only annotates.
#[test]
fn unreferenced_roots_a_java_method_or_class_an_annotation_registers() {
    let src = "public class C {\n  @PostConstruct\n  private void init() { }\n  @javax.inject.Inject private void wire(int a) { }\n  @SuppressWarnings(\"x\")\n  private void dead() { }\n}\n@Component\nclass Registered { }\nclass Unused { }\n";
    assert_eq!(
        sites(&[("java", "C.java", src)]),
        set(&[("C.java", "dead"), ("C.java", "Unused")])
    );
}

// Serialization calls its private hooks by name and signature; a method sharing only the
// name is an ordinary one.
#[test]
fn unreferenced_roots_a_java_serialization_hook() {
    let src = "public class C implements java.io.Serializable {\n  private Object writeReplace() { return this; }\n  private Object readResolve() { return this; }\n  private void readObject(java.io.ObjectInputStream in) { }\n  private void writeObject(java.io.ObjectOutputStream out) { }\n  private void readObjectNoData() { }\n  private void dead() { }\n}\n";
    let other = "public class D {\n  private Object readObject() { return null; }\n  private void writeObject(int x) { }\n  private Object writeReplace(int x) { return this; }\n}\n";
    assert_eq!(
        sites(&[("java", "C.java", src), ("java", "D.java", other)]),
        set(&[
            ("C.java", "dead"),
            ("D.java", "readObject"),
            ("D.java", "writeObject"),
            ("D.java", "writeReplace")
        ])
    );
}

// A test runner reaches a test class through its test methods; a class whose methods carry
// other annotations, such as `@Override` or `@Nullable`, is not.
#[test]
fn unreferenced_roots_a_java_class_holding_a_registered_method() {
    let src = "class CTest {\n  @Test\n  void checks() { }\n}\nclass PTest {\n  @org.junit.jupiter.params.ParameterizedTest\n  void each(int a) { }\n}\nclass Plain {\n  @Override\n  public String toString() { return \"\"; }\n}\nclass DeadHelper {\n  @Nullable String get() { return null; }\n}\n";
    assert_eq!(
        sites(&[("java", "CTest.java", src)]),
        set(&[("CTest.java", "Plain"), ("CTest.java", "DeadHelper")])
    );
}

#[test]
fn unreferenced_roots_a_php_method_function_or_class_an_attribute_registers() {
    let src = "<?php\n#[AsCommand('x')]\nclass Cmd {\n  #[Route('/x')]\n  private function handler() { }\n  #[\\Override]\n  private function dead() { }\n}\n";
    assert_eq!(sites(&[("php", "C.php", src)]), set(&[("C.php", "dead")]));
}

// An injector constructs a decorated class by registration, so nothing need name it.
#[test]
fn unreferenced_roots_a_typescript_or_javascript_class_a_decorator_registers() {
    let src = "@injectable()\nclass Service { }\nclass Dead { }\n";
    assert_eq!(
        sites(&[("typescript", "s.ts", src)]),
        set(&[("s.ts", "Dead")])
    );
    assert_eq!(
        sites(&[("javascript", "s.js", src)]),
        set(&[("s.js", "Dead")])
    );
}

// `#[test]` roots `checks` through a further attribute; `#[inline]` only annotates; an
// attribute on one item says nothing about the next.
#[test]
fn unreferenced_roots_a_rust_item_an_attribute_registers() {
    let src = "#[test]\n#[allow(unused)]\nfn checks() { helper(); }\nfn helper() {}\n#[inline]\nfn dead() {}\n#[test]\nfn other() {}\nfn after() {}\n";
    assert_eq!(
        sites(&[("rust", "m.rs", src)]),
        set(&[("m.rs", "dead"), ("m.rs", "after")])
    );
}

// `View#render` overrides `Base#render`; `View#dead` matches nothing in `Base`; `Ext`
// extends a class outside the corpus, so any of its methods may be an override.
#[test]
fn unreferenced_roots_a_ruby_method_its_base_class_plausibly_calls() {
    let src = "class Base\n  def run\n    render\n  end\n  def render\n  end\nend\nclass View < Base\n  private\n  def render\n    1\n  end\n  def dead\n  end\nend\nclass Ext < Outside::Thing\n  private\n  def hook\n  end\nend\n";
    assert_eq!(sites(&[("ruby", "v.rb", src)]), set(&[("v.rb", "dead")]));
}

// A Python, C++, TypeScript, or JavaScript class body is no namespace, so its methods are
// never judged. A Java or PHP private method cannot override, so it is judged.
#[test]
fn unreferenced_leaves_a_subclass_method_alone_where_it_is_no_reachability_node() {
    assert!(
        sites(&[(
            "python",
            "v.py",
            "class V(Base):\n    def render(self):\n        pass\n"
        )])
        .is_empty()
    );
    assert!(
        sites(&[(
            "cpp",
            "v.cpp",
            "class V : public Base {\n  void render() { }\n};\nint main() { V v; return 0; }\n"
        )])
        .is_empty()
    );
    assert!(
        sites(&[(
            "typescript",
            "v.ts",
            "export class V extends Base {\n  render(): void { }\n}\n"
        )])
        .is_empty()
    );
    assert!(
        sites(&[(
            "javascript",
            "v.js",
            "export class V extends Base {\n  render() { }\n}\n"
        )])
        .is_empty()
    );
    assert_eq!(
        sites(&[(
            "java",
            "V.java",
            "public class V extends Base {\n  private void render() { }\n}\n"
        )]),
        set(&[("V.java", "render")])
    );
    assert_eq!(
        sites(&[(
            "php",
            "V.php",
            "<?php\nclass V extends Base {\n  private function render() { }\n}\n"
        )]),
        set(&[("V.php", "render")])
    );
}

// A forward reference names its type in a string. Only a bare quoted name is read.
#[test]
fn unreferenced_reads_a_python_quoted_annotation_as_a_reference() {
    let src = "class _Node:\n    pass\nclass _Dead:\n    pass\ndef run(o: \"_Node\") -> None:\n    pass\n";
    assert_eq!(sites(&[("python", "m.py", src)]), set(&[("m.py", "_Dead")]));
}

#[test]
fn unreferenced_reads_rust_pub_as_the_public_surface() {
    let src = "pub fn entry() -> i32 { used() }\nfn used() -> i32 { 1 }\nfn dead() -> i32 { 2 }\n";
    assert_eq!(sites(&[("rust", "m.rs", src)]), set(&[("m.rs", "dead")]));
}

#[test]
fn unreferenced_reads_a_c_static_function_as_private() {
    let src = "int entry() { return used(); }\nstatic int used() { return 1; }\nstatic int dead() { return 2; }\n";
    assert_eq!(sites(&[("c", "m.c", src)]), set(&[("m.c", "dead")]));
}

#[test]
fn unreferenced_reads_a_cpp_static_function_as_private() {
    let src = "int entry() { return 1; }\nstatic int dead() { return 2; }\n";
    assert_eq!(sites(&[("cpp", "m.cpp", src)]), set(&[("m.cpp", "dead")]));
}

#[test]
fn unreferenced_reads_a_ruby_private_method_as_private() {
    let src = "class C\n  def entry\n    used\n  end\n  private\n  def used\n    1\n  end\n  def dead\n    2\n  end\nend\n";
    assert_eq!(sites(&[("ruby", "m.rb", src)]), set(&[("m.rb", "dead")]));
}

#[test]
fn unreferenced_reads_a_ruby_protected_method_as_private() {
    let src = "class C\n  def entry\n    helper\n  end\n  protected\n  def helper\n    1\n  end\n  def dead\n    2\n  end\nend\n";
    assert_eq!(sites(&[("ruby", "m.rb", src)]), set(&[("m.rb", "dead")]));
}

#[test]
fn unreferenced_reads_a_java_private_method_as_private() {
    let src = "public class C {\n  public int e() { return used(); }\n  private int used() { return 1; }\n  private int dead() { return 2; }\n}\n";
    assert_eq!(
        sites(&[("java", "C.java", src)]),
        set(&[("C.java", "dead")])
    );
}

#[test]
fn unreferenced_reads_a_php_private_method_as_private() {
    let src = "<?php\nclass C {\n  public function e() { return $this->used(); }\n  private function used() { return 1; }\n  private function dead() { return 2; }\n}\n";
    assert_eq!(sites(&[("php", "C.php", src)]), set(&[("C.php", "dead")]));
}

// The `:package` linkage resolves `Helper` without an import.
#[test]
fn unreferenced_resolves_a_java_class_across_its_package() {
    assert_eq!(
        unreferenced(&[
            (
                "java",
                "p/Main.java",
                "package p;\npublic class Main { int run() { return new Helper().work(); } }\n"
            ),
            (
                "java",
                "p/Helper.java",
                "package p;\nclass Helper { public int work() { return 1; } }\n"
            ),
        ]),
        [] as [deadhead_core::Finding; 0]
    );
}

#[test]
fn unreferenced_flags_a_dead_package_private_java_class() {
    assert_eq!(
        sites(&[
            (
                "java",
                "p/Main.java",
                "package p;\npublic class Main { int run() { return 1; } }\n"
            ),
            (
                "java",
                "p/Dead.java",
                "package p;\nclass Dead { public int work() { return 1; } }\n"
            ),
        ]),
        set(&[("p/Dead.java", "Dead")])
    );
}

// The runtime calls `__init__` by name; only that exact name is the runtime's.
#[test]
fn unreferenced_roots_a_modules_init() {
    assert!(
        sites(&[(
            "julia",
            "a.jl",
            "module M\nfunction __init__()\n    setup()\nend\nsetup() = 1\nend\n"
        )])
        .is_empty()
    );
    assert!(
        sites(&[(
            "julia",
            "ext.jl",
            "module FooExt\n__init__() = nothing\nend\n"
        )])
        .is_empty()
    );
    assert_eq!(
        sites(&[("julia", "b.jl", "module M\ninit() = 1\nend\n")]),
        set(&[("b.jl", "init")])
    );
}

const ENTRY_SRC: &str =
    "module M\nconnect() = serve()\nserve() = helper()\nhelper() = 1\ndead() = 2\nend\n";

// `connect` is called from outside the scanned roots, so nothing in the corpus reaches it;
// naming it a root reaches it and everything it reaches.
#[test]
fn unreferenced_roots_the_entry_points_a_config_names() {
    assert_eq!(
        sites(&[("julia", "a.jl", ENTRY_SRC)]),
        set(&[
            ("a.jl", "connect"),
            ("a.jl", "serve"),
            ("a.jl", "helper"),
            ("a.jl", "dead")
        ])
    );
    let flagged = unreferenced_with(&[("julia", "a.jl", ENTRY_SRC)], &["connect".to_owned()]);
    let units: Vec<&str> = flagged
        .iter()
        .map(|f| f.locations[0].unit.as_str())
        .collect();
    assert_eq!(units, ["dead"]);
}

// `analyze` reads the names from `[unreferenced] roots`.
#[test]
fn unreferenced_reads_its_roots_from_the_config_through_analyze() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("a.jl"), ENTRY_SRC).unwrap();
    let cfg = dir.path().join("c.toml");
    std::fs::write(&cfg, "[unreferenced]\nroots = [\"connect\"]\n").unwrap();
    let req = deadhead_core::AnalyzeRequest {
        config: deadhead_core::ConfigChoice::Discover(deadhead_core::ConfigSources {
            global: None,
            toplevel: None,
            explicit: Some(cfg),
        }),
        ..deadhead_core::AnalyzeRequest {
            scripts: Some(LuaHost::builtin()),
            ..deadhead_core::AnalyzeRequest::new(vec![dir.path().to_owned()])
        }
    };
    let found = deadhead_core::analyze(&req, &deadhead_grammars::Registry::new())
        .unwrap()
        .findings;
    let dead: Vec<&str> = found
        .iter()
        .filter(|f| f.metric == "unreferenced")
        .map(|f| f.locations[0].unit.as_str())
        .collect();
    assert_eq!(dead, ["dead"]);
}

// `main` is the binary's entry point; a `main` nested in a function is not.
#[test]
fn unreferenced_roots_a_rust_main() {
    let src = "fn main() { run(); }\nfn run() {}\nfn dead() { fn main() {} }\n";
    assert_eq!(sites(&[("rust", "m.rs", src)]), set(&[("m.rs", "dead")]));
}

// Comments, doc comments included, may sit among an item's attributes.
#[test]
fn unreferenced_roots_a_rust_test_with_comments_among_its_attributes() {
    let src = "#[test]\n#[allow(unused)] // why\nfn checks() {}\n#[bench]\n/// Times it.\nfn times() {}\n";
    assert!(sites(&[("rust", "m.rs", src)]).is_empty());
}

// A trait impl's associated type is consumed through the trait, never named bare.
#[test]
fn unreferenced_leaves_a_rust_associated_type_alone() {
    let src = "pub struct S;\nimpl Iterator for S {\n  type Item = u8;\n  fn next(&mut self) -> Option<u8> { None }\n}\n";
    assert!(sites(&[("rust", "m.rs", src)]).is_empty());
}

// A const named only by a format string's placeholder is used.
#[test]
fn unreferenced_follows_a_rust_format_string_placeholder() {
    let src = "const ODD: &str = \"x\";\npub fn f() -> String { format!(\"{ODD}\") }\n";
    assert!(sites(&[("rust", "m.rs", src)]).is_empty());
}

// A named function expression is a scope, as a declaration is: what it declares inside stays
// local and reaches the file only through it. `forwardRef(function X(props, ref) { ... })`
// holds a whole component that way.
#[test]
fn unreferenced_keeps_a_function_expressions_locals_inside_it() {
    let ts = "const X = forwardRef(function X(props: P, ref: R) {\n  type Uncommon = 'a' | 'b';\n  \
              const common: Omit<P, Uncommon> = props;\n  \
              function helper(a: number) { return far(a) + common.n; }\n  \
              return wrap(() => helper(1));\n});\nfunction far(a: number) { return a; }\n\
              export function Outer() { return X; }\n";
    let found = sites(&[("typescript", "a.ts", ts)]);
    assert!(found.is_empty(), "{found:?}");
    let js = "const X = forwardRef(function X(props, ref) {\n  const common = props;\n  \
              function helper(a) { return far(a) + common.n; }\n  \
              return wrap(() => helper(1));\n});\nfunction far(a) { return a; }\n\
              export function Outer() { return X; }\n";
    let found = sites(&[("javascript", "a.js", js)]);
    assert!(found.is_empty(), "{found:?}");
}

// tree-sitter-typescript reads a tagged template's type argument, `styled.div<P>`...``, as
// two comparisons around a bare identifier. The identifier still names the type.
#[test]
fn unreferenced_reads_a_tagged_templates_type_argument_as_a_use() {
    let src = "interface P { a: number }\nexport const B = styled.div<P>`color: red;`;\n";
    for path in ["a.ts", "a.tsx"] {
        let found = sites(&[("typescript", path, src)]);
        assert!(found.is_empty(), "{path} {found:?}");
    }
}

// A bare name never reaches a Rust field, which is read only through `.`: a call to a
// function sharing a field's name binds the function.
#[test]
fn unreferenced_never_binds_a_bare_rust_name_to_a_field() {
    let src = "struct M { trigrams: u8 }\nfn trigrams(t: u8) -> u8 { t }\n\
               pub fn run(m: M) -> u8 { trigrams(m.trigrams) }\n";
    assert!(sites(&[("rust", "m.rs", src)]).is_empty());
}
