//! Cross-file resolution over the bundled grammars: the corpus symbol table, the references
//! a file leaves unbound, what each linkage model makes visible, and the readings
//! `resolve_linkage` takes off them. Ports Dendro.jl's `test/linkage.jl`.

use crate::support::digests;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use Visibility::{File, Private, Public, Unknown};
use deadhead_core::{
    CorpusPaths, DefKind, FileCandidates, FileDigest, Namespace, Visibility, corpus_symbols,
    corpus_visibility, resolve_linkage, unbound_references,
};
use digests::{digest, digest_in};

/// The names `candidates` lists.
fn names_of(candidates: &FileCandidates) -> BTreeSet<String> {
    match candidates {
        FileCandidates::Flat(names) => names.keys().cloned().collect(),
        FileCandidates::Scoped(scoped) => scoped.names.keys().cloned().collect(),
    }
}

/// The names `files[at]` sees across the file boundary.
fn visible_names(files: &[FileDigest], at: usize) -> BTreeSet<String> {
    names_of(&corpus_visibility(files, &corpus_symbols(files), &[])[at])
}

/// The files holding each definition of `name` that file `at` sees.
fn homes(files: &[FileDigest], at: usize, name: &str) -> Vec<usize> {
    let table = corpus_symbols(files);
    corpus_visibility(files, &table, &[])[at]
        .anywhere(name)
        .into_iter()
        .map(|di| table.defs[di].file)
        .collect()
}

/// Asserts that `files[at]` sees each of `seen` across the file boundary and none of `unseen`.
#[track_caller]
fn assert_sees(files: &[FileDigest], at: usize, seen: &[&str], unseen: &[&str]) {
    let names = visible_names(files, at);
    for name in seen {
        assert!(names.contains(*name), "{name} in {names:?}");
    }
    for name in unseen {
        assert!(!names.contains(*name), "{name} not in {names:?}");
    }
}

#[test]
fn corpus_symbols_record_top_level_defs_with_their_module_path() {
    let files = digest(&[
        (
            "julia",
            "a.jl",
            "module Outer\nconst TAU = 6.28\nf(x) = x\nmodule Inner\ng(y) = y\nend\nend\n",
        ),
        ("julia", "b.jl", "h(z) = z\n"),
    ]);
    let table = corpus_symbols(&files);
    // Module names are namespaces, never symbols; `g` sits two modules deep, `h` at file
    // scope.
    let mut rows: Vec<_> = table
        .defs
        .iter()
        .map(|d| (d.name.as_str(), d.kind, d.module_path.clone()))
        .collect();
    rows.sort();
    let path = |p: &[&str]| p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            ("TAU", DefKind::Const, path(&["Outer"])),
            ("f", DefKind::Function, path(&["Outer"])),
            ("g", DefKind::Function, path(&["Outer", "Inner"])),
            ("h", DefKind::Function, path(&[])),
        ]
    );
}

#[test]
fn corpus_symbols_ignore_locals_inside_a_function_body() {
    let files = digest(&[(
        "julia",
        "f.jl",
        "function f(x)\n    tmp = x + 1\n    tmp\nend\n",
    )]);
    let names: Vec<_> = corpus_symbols(&files)
        .defs
        .iter()
        .map(|d| d.name.clone())
        .collect();
    assert_eq!(names, ["f"]);
}

#[test]
fn corpus_symbols_skip_python_class_methods() {
    let src = "def top():\n    return 1\nclass C:\n    def method(self):\n        return 2\n";
    let files = digest(&[("python", "m.py", src)]);
    let mut names: Vec<_> = corpus_symbols(&files)
        .defs
        .iter()
        .map(|d| d.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["C", "top"]);
}

#[test]
fn corpus_symbols_carry_file_unit_and_line() {
    let files = digest(&[
        ("julia", "a.jl", "x = 1\n"),
        ("julia", "b.jl", "const K = 1\n\nf() = K\n"),
    ]);
    let table = corpus_symbols(&files);
    let f = table.defs.iter().find(|d| d.name == "f").unwrap();
    assert_eq!((f.file, f.line), (1, 3));
    let unit = &files[1].index().units()[f.unit.unwrap()];
    assert_eq!(unit.firstline(), 3);
    // A const outside any callable belongs to no unit.
    let k = table.defs.iter().find(|d| d.name == "K").unwrap();
    assert_eq!((k.file, k.line, k.unit), (1, 1, None));
}

#[test]
fn unbound_references_carry_cross_file_names_and_their_unit() {
    let files = digest(&[(
        "julia",
        "f.jl",
        "helper(x) = x\nf(a) = helper(push!(a, 1))\n",
    )]);
    let refs = unbound_references(&files[0]);
    // `helper` binds in-file; `push!` is the cross-file reference, inside `f` on line 2.
    assert!(refs.iter().all(|r| r.name != "helper"));
    let push = refs.iter().find(|r| r.name == "push!").unwrap();
    assert_eq!(files[0].index().units()[push.unit.unwrap()].firstline(), 2);
}

#[test]
fn unbound_references_keep_an_imported_type() {
    // The type import binds `Row` in the file, but its definition lives in `rows.ts`, so
    // each use stays a cross-file reference, the import's own name included.
    let files = digest(&[(
        "typescript",
        "f.ts",
        "import type { Row } from './rows';\nexport function f(r: Row) { return r; }\n",
    )]);
    let mut units: Vec<_> = unbound_references(&files[0])
        .into_iter()
        .filter(|r| r.name == "Row")
        .map(|r| r.unit)
        .collect();
    units.sort();
    assert_eq!(units, [None, Some(0)]);
}

#[test]
fn unbound_references_carry_the_namespace_a_reference_qualifies() {
    // Only the name side is qualified, by the namespace directly above it.
    let files = digest(&[("julia", "f.jl", "f() = A.callee() + Outer.Inner.deep()\n")]);
    let names: BTreeSet<_> = unbound_references(&files[0])
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert!(names.contains("A.callee"));
    assert!(names.contains("Inner.deep"));
    assert!(names.contains("A"));
    assert!(!names.contains("callee"));
}

#[test]
fn a_module_nested_definition_is_visible_under_its_qualified_name() {
    assert_sees(
        &digest_in(
            "julia",
            &[
                ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
                ("a.jl", "spliced() = 1\nmodule A\nnested() = 2\nend\n"),
                ("b.jl", "f() = 1\n"),
            ],
        ),
        2,
        &["spliced", "A.nested"],
        &["nested"],
    );
}

#[test]
fn a_spliced_definition_is_visible_under_the_module_it_splices_into() {
    assert_sees(
        &digest_in(
            "julia",
            &[
                (
                    "mod.jl",
                    "module M\ninclude(\"a.jl\")\ninclude(\"b.jl\")\nend\n",
                ),
                ("a.jl", "helper() = 1\n"),
                ("b.jl", "f() = 1\n"),
            ],
        ),
        2,
        &["helper", "M.helper"],
        &[],
    );
}

#[test]
fn a_julia_include_through_joinpath_of_literals_splices_the_file() {
    assert_sees(
        &digest_in(
            "julia",
            &[
                (
                    "mod.jl",
                    "include(joinpath(@__DIR__, \"sub\", \"a.jl\"))\n\
             include(joinpath(\"sub\", \"b.jl\"))\n\
             include(joinpath(@__DIR__, dir, \"c.jl\"))\n\
             include(\"d.jl\")\n",
                ),
                ("sub/a.jl", "helper() = 1\n"),
                ("sub/b.jl", "other() = 1\n"),
                ("c.jl", "unseen() = 1\n"),
                ("d.jl", "f() = 1\n"),
            ],
        ),
        4,
        &["helper", "other"],
        &["unseen"],
    );
}

#[test]
fn julia_scripts_sharing_an_include_do_not_see_each_other() {
    let files = digest_in(
        "julia",
        &[
            ("a.jl", "include(\"setup.jl\")\nconst dev = 1\n"),
            ("b.jl", "include(\"setup.jl\")\nf() = dev\n"),
            ("setup.jl", "setup() = 1\n"),
        ],
    );
    assert_sees(&files, 1, &["setup"], &["dev"]);
    assert_sees(&files, 2, &["dev"], &[]);
}

#[test]
fn a_module_body_definition_is_visible_bare_to_the_files_it_splices_in() {
    assert_sees(
        &digest_in(
            "julia",
            &[
                (
                    "mod.jl",
                    "module M\nhelper() = 1\nmodule A\nnested() = 2\nend\ninclude(\"b.jl\")\nend\n",
                ),
                ("b.jl", "f() = 1\n"),
            ],
        ),
        1,
        &["helper", "M.helper", "A.nested"],
        &["nested"],
    );
}

#[test]
fn a_splice_inside_a_submodule_qualifies_under_that_submodule() {
    assert_sees(
        &digest_in(
            "julia",
            &[
                (
                    "mod.jl",
                    "module M\ninclude(\"x.jl\")\ninclude(\"b.jl\")\nend\n",
                ),
                ("x.jl", "module X\ninclude(\"y.jl\")\nend\n"),
                ("y.jl", "deep() = 1\n"),
                ("b.jl", "f() = 1\n"),
            ],
        ),
        3,
        &["X.deep"],
        &["M.deep"],
    );
}

#[test]
fn a_splice_language_that_reaches_no_namespace_keeps_bare_names() {
    let files = digest(&[
        ("c", "main.c", "#include \"a.c\"\n#include \"b.c\"\n"),
        ("c", "a.c", "int helper(void) { return 1; }\n"),
        ("c", "b.c", "int other(void) { return helper(); }\n"),
    ]);
    let names = visible_names(&files, 2);
    assert!(names.contains("helper"));
    assert!(names.iter().all(|n| !n.contains('.')));
}

// Two translation units sharing a header: the linker joins their external functions, but a
// `static` function or a struct stays in the unit defining it.
#[test]
fn a_c_static_stays_in_its_translation_unit() {
    assert_sees(
        &digest_in(
            "c",
            &[
                ("uv.h", "int api(void);\n"),
                (
                    "src/timer.c",
                    "#include \"../uv.h\"\nint start(void) { struct ctx c; cb(); return api(); }\n",
                ),
                (
                    "test/loop.c",
                    "#include \"../uv.h\"\nstatic void cb(void) {}\nstruct ctx { int n; };\nint api(void) { return 1; }\n",
                ),
            ],
        ),
        1,
        &["api"],
        &["cb", "ctx"],
    );
}

// Inclusion reaches every definition of the files a unit includes, transitively, a `static
// inline` and a struct among them; the included header sees nothing of its includer.
#[test]
fn a_c_header_static_reaches_every_file_including_it() {
    let files = digest(&[
        (
            "c",
            "inner.h",
            "static inline int deep(void) { return 0; }\nstruct node { int v; };\n",
        ),
        (
            "c",
            "outer.h",
            "#include \"inner.h\"\nstatic inline int near(void) { struct mine m; return deep() + own(); }\n",
        ),
        (
            "c",
            "main.c",
            "#include \"outer.h\"\nstatic int own(void) { struct node n; return near() + deep(); }\nstruct mine { int v; };\n",
        ),
    ]);
    let main = visible_names(&files, 2);
    for name in ["deep", "near", "node"] {
        assert!(main.contains(name), "{name} in {main:?}");
    }
    let header = visible_names(&files, 1);
    assert!(header.contains("deep"), "{header:?}");
    assert!(!header.contains("own"), "{header:?}");
    assert!(!header.contains("mine"), "{header:?}");
}

// A header compiles inside every file including it, so it sees what that file includes
// before it: `api.h` relies on `main.c` having included `types.h`.
#[test]
fn a_c_header_sees_what_its_includers_reach() {
    let files = digest(&[
        (
            "c",
            "types.h",
            "static inline int one(void) { return two(); }\n",
        ),
        (
            "c",
            "api.h",
            "static inline int two(void) { return one() + own() + theirs(); }\n",
        ),
        (
            "c",
            "main.c",
            "#include \"types.h\"\n#include \"api.h\"\nstatic int own(void) { return 0; }\nint main(void) { return two(); }\n",
        ),
        (
            "c",
            "other.c",
            "#include \"types.h\"\nstatic int theirs(void) { return 0; }\n",
        ),
    ]);
    let header = visible_names(&files, 1);
    assert!(header.contains("one"), "{header:?}");
    assert!(!header.contains("own"), "{header:?}");
    assert!(!header.contains("theirs"), "{header:?}");
    let types = visible_names(&files, 0);
    assert!(types.contains("two"), "{types:?}");
}

// A C file lists only the names it reads or declares, since one inclusion component can join
// thousands of files.
#[test]
fn a_c_file_lists_only_the_names_it_reads_or_declares() {
    let files = digest_in(
        "c",
        &[
            ("h.h", "int used(void);\n"),
            (
                "a.c",
                "#include \"h.h\"\nint used(void) { return 1; }\nint unused(void) { return 2; }\n",
            ),
            ("b.c", "#include \"h.h\"\nint f(void) { return used(); }\n"),
        ],
    );
    assert_eq!(
        visible_names(&files, 2),
        BTreeSet::from(["used".to_owned()])
    );
}

// A C definition's reach counts the units of every file that could reference it, read or
// not: a linked function's across its component, bar a file whose build links a rival, and a
// `static` one's in the files compiling it.
#[test]
fn a_c_definition_reaches_every_file_that_could_link_it() {
    let files = digest_in(
        "c",
        &[
            (
                "h.h",
                "int api(void);\nstatic inline int inl(void) { return 0; }\n",
            ),
            (
                "a.c",
                "#include \"h.h\"\nint api(void) { return 1; }\nint main(void) { return 0; }\n",
            ),
            (
                "b.c",
                "#include \"h.h\"\nvoid f(void) {}\nvoid g(void) {}\n",
            ),
            (
                "x/c.c",
                "#include \"../h.h\"\nint main(void) { return api(); }\n",
            ),
            ("x/d.c", "#include \"../h.h\"\nvoid k(void) {}\n"),
        ],
    );
    let table = corpus_symbols(&files);
    let reach = resolve_linkage(&files, &table, &[]).reach;
    let units = |f: usize| files[f].index().units().len();
    assert_eq!(
        reach[def_in(&table, 1, "api")],
        units(0) + units(2) + units(3) + units(4)
    );
    assert_eq!(
        reach[def_in(&table, 0, "inl")],
        units(1) + units(2) + units(3) + units(4)
    );
    assert_eq!(
        reach[def_in(&table, 1, "main")],
        units(0) + units(2) + units(3)
    );
}

/// The index of the definition of `name` in `files[file]`.
fn def_in(table: &deadhead_core::SymbolTable, file: usize, name: &str) -> usize {
    table
        .defs
        .iter()
        .position(|d| d.file == file && d.name == name)
        .unwrap()
}

// A driver each test includes keeps the `do_test` of every test including it, since each of
// its translation units compiles one, so a `do_test` elsewhere is out of its reach. Each test
// reaches its sibling's, the closest of the rest.
#[test]
fn a_c_rival_an_includer_defines_keeps_the_others_out_of_reach() {
    let driver = "#include \"../support/drv.c\"\n";
    let files = digest_in(
        "c",
        &[
            (
                "support/drv.c",
                "#include \"check.h\"\nint do_test(void);\nint main(void) { return do_test(); }\n",
            ),
            ("support/check.h", "void check(int ok);\n"),
            (
                "tests/t1.c",
                &format!("int do_test(void) {{ return 0; }}\n{driver}"),
            ),
            (
                "tests/t2.c",
                &format!("int do_test(void) {{ return 0; }}\n{driver}"),
            ),
            (
                "other/o.c",
                "#include \"../support/check.h\"\nint do_test(void) { return 1; }\nvoid use(void) {}\n",
            ),
        ],
    );
    let table = corpus_symbols(&files);
    let reach = resolve_linkage(&files, &table, &[]).reach;
    let units = |f: usize| files[f].index().units().len();
    assert_eq!(reach[def_in(&table, 4, "do_test")], 0);
    assert_eq!(
        reach[def_in(&table, 2, "do_test")],
        units(0) + units(3) + units(4)
    );
}

// A `static` definition a file compiles with wins over a linked one of the same name, so
// the linked one is out of that file's reach and the `static` one in it.
#[test]
fn a_c_static_a_file_compiles_with_keeps_a_linked_rival_out_of_reach() {
    let files = digest_in(
        "c",
        &[
            ("h.h", "static inline int helper(void) { return 0; }\n"),
            (
                "a.c",
                "#include \"h.h\"\nint run(void) { return helper(); }\n",
            ),
            ("b/x.c", "int helper(void) { return 1; }\n"),
        ],
    );
    let table = corpus_symbols(&files);
    let reach = resolve_linkage(&files, &table, &[]).reach;
    let units = |f: usize| files[f].index().units().len();
    assert_eq!(reach[def_in(&table, 0, "helper")], units(1));
    assert_eq!(reach[def_in(&table, 2, "helper")], 0);
}

// C++ overloads let same-named functions coexist, so a C++ file sharing a component with C
// files reaches every definition of a name, where a C file beside it reaches the closest.
#[test]
fn a_cpp_file_in_a_c_component_reaches_every_rival() {
    let header = "#include \"../inc/h.h\"\n";
    let files = digest(&[
        ("c", "inc/h.h", "int run(void);\n"),
        (
            "c",
            "a/one.c",
            &format!("{header}int run(void) {{ return 1; }}\n"),
        ),
        (
            "c",
            "b/two.c",
            &format!("{header}int run(void) {{ return 2; }}\n"),
        ),
        (
            "cpp",
            "a/three.cpp",
            &format!("{header}int go() {{ return 0; }}\n"),
        ),
        ("c", "a/four.c", &format!("{header}void k(void) {{}}\n")),
    ]);
    let table = corpus_symbols(&files);
    let reach = resolve_linkage(&files, &table, &[]).reach;
    let units = |f: usize| files[f].index().units().len();
    assert_eq!(reach[def_in(&table, 2, "run")], units(1) + units(3));
}

// A program links one `main`. Examples sharing a header with the tests are other programs,
// so a call from the tests' startup code reaches the closest `main` by directory.
#[test]
fn a_c_name_defined_by_several_programs_reaches_the_closest() {
    let files = digest_in(
        "c",
        &[
            ("include/uv.h", "int uv_run(void);\n"),
            (
                "test/freertos/startup.c",
                "#include \"uv.h\"\nvoid reset(void) { main(); }\n",
            ),
            (
                "test/run-tests.c",
                "#include \"uv.h\"\nint main(void) { return uv_run(); }\n",
            ),
            (
                "docs/code/idle/main.c",
                "#include \"uv.h\"\nint main(void) { return uv_run(); }\n",
            ),
            (
                "docs/code/timer/main.c",
                "#include \"uv.h\"\nint main(void) { return uv_run(); }\n",
            ),
        ],
    );
    assert_eq!(homes(&files, 1, "main"), [2]);
}

// A driver file each test includes calls the `do_test` of the test it compiles in, never
// that of a test elsewhere sharing only a header with it.
#[test]
fn a_c_file_included_into_its_callers_reaches_their_definitions() {
    let files = digest_in(
        "c",
        &[
            ("support/check.h", "void check(int ok);\n"),
            (
                "support/test-driver.c",
                "#include \"check.h\"\nint do_test(void);\nint main(void) { check(1); return do_test(); }\n",
            ),
            (
                "string/tst-copy.c",
                "int do_test(void) { return 0; }\n#include \"support/test-driver.c\"\n",
            ),
            (
                "stdio/tst-print.c",
                "int do_test(void) { return 0; }\n#include \"support/test-driver.c\"\n",
            ),
            (
                "elf/sprof.c",
                "#include \"support/check.h\"\nint do_test(void) { check(0); return 1; }\n",
            ),
        ],
    );
    assert_eq!(homes(&files, 1, "do_test"), [2, 3]);
}

// A header compiles inside each file including it. One includer defining a name leaves the
// header's other units linking the library's definition, so the header reaches both.
#[test]
fn a_c_header_reaches_past_the_one_includer_defining_a_name() {
    let files = digest_in(
        "c",
        &[
            ("include/uv.h", "void uv_close(void);\n"),
            (
                "test/task.h",
                "#include \"uv.h\"\nstatic inline void done(void) { uv_close(); }\n",
            ),
            ("test/test-idle.c", "#include \"task.h\"\n"),
            (
                "src/rtos/port.c",
                "#include \"task.h\"\nvoid uv_close(void) {}\n",
            ),
            (
                "src/unix/core.c",
                "#include \"uv.h\"\nvoid uv_close(void) {}\n",
            ),
        ],
    );
    assert_eq!(homes(&files, 1, "uv_close"), [3, 4]);
}

// Platform variants are builds of one library: a portable file reaches every platform's
// definition, and a platform file the definitions beside it, never another platform's.
#[test]
fn a_c_name_defined_per_platform_reaches_the_variants_a_build_could_link() {
    let files = digest_in(
        "c",
        &[
            ("include/uv.h", "int uv_run(void);\n"),
            (
                "src/uv-common.c",
                "#include \"uv.h\"\nint uv_loop_close(void) { return uv__loop_close(); }\n",
            ),
            (
                "src/unix/core.c",
                "#include \"uv.h\"\nint uv_run(void) { return uv__io_poll() + uv__loop_close(); }\n",
            ),
            (
                "src/unix/loop.c",
                "#include \"uv.h\"\nint uv__loop_close(void) { return 0; }\n",
            ),
            (
                "src/unix/linux.c",
                "#include \"uv.h\"\nint uv__io_poll(void) { return 0; }\n",
            ),
            (
                "src/unix/kqueue.c",
                "#include \"uv.h\"\nint uv__io_poll(void) { return 0; }\n",
            ),
            (
                "src/win/core.c",
                "#include \"uv.h\"\nint uv__loop_close(void) { return 0; }\nint uv__io_poll(void) { return 0; }\n",
            ),
        ],
    );
    assert_eq!(homes(&files, 1, "uv__loop_close"), [3, 6]);
    assert_eq!(homes(&files, 2, "uv__io_poll"), [4, 5]);
    assert_eq!(homes(&files, 2, "uv__loop_close"), [3]);
}

// Same-named C++ functions in different files are overloads or namespace members, not rival
// builds, so a call reaches every one of them, however far away.
#[test]
fn a_cpp_overload_in_another_directory_stays_visible() {
    let files = digest_in(
        "cpp",
        &[
            (
                "src/emit.h",
                "void emit(int n);\nvoid emit(const char *s);\n",
            ),
            (
                "src/app/main.cpp",
                "#include \"emit.h\"\nint main() { emit(1); emit(\"x\"); return 0; }\n",
            ),
            (
                "src/app/emit_int.cpp",
                "#include \"emit.h\"\nvoid emit(int n) {}\n",
            ),
            (
                "src/fmt/text/emit_str.cpp",
                "#include \"emit.h\"\nvoid emit(const char *s) {}\n",
            ),
        ],
    );
    assert_eq!(homes(&files, 1, "emit"), [2, 3]);
}

// A struct tag in the file's own unit leaves a function of the same name elsewhere visible:
// `struct stat` and `stat()` live in different namespaces.
#[test]
fn a_c_type_in_the_unit_leaves_a_same_named_function_elsewhere_visible() {
    let files = digest_in(
        "c",
        &[
            ("stat.h", "struct stat { int size; };\n"),
            (
                "io/stat.c",
                "#include \"stat.h\"\nint stat(struct stat *s) { return s->size; }\n",
            ),
            (
                "io/fstat.c",
                "#include \"stat.h\"\nint fstat(struct stat *s) { return stat(s); }\n",
            ),
        ],
    );
    assert_eq!(homes(&files, 2, "stat"), [0, 1]);
}

// A compiler finds `"common.h"` on an include path deadhead never sees, so a quoted include
// absent beside its file resolves to any corpus file ending in that path, as libuv's
// `src/unix/internal.h` reaches `src/uv-common.h` under `-Isrc`.
#[test]
fn a_c_include_off_the_relative_path_resolves_by_suffix() {
    assert_sees(
        &digest_in(
            "c",
            &[
                (
                    "src/common.h",
                    "static inline int shared(void) { return 0; }\n",
                ),
                ("src/unix/internal.h", "#include \"common.h\"\n"),
                (
                    "src/unix/core.c",
                    "#include \"internal.h\"\nint f(void) { return shared(); }\n",
                ),
            ],
        ),
        2,
        &["shared"],
        &[],
    );
}

// Catch2 includes its own headers as `<catch2/...>`, off its `-I` paths.
#[test]
fn a_cpp_angle_include_of_a_corpus_header_links() {
    assert_sees(
        &digest_in(
            "cpp",
            &[
                (
                    "src/catch2/catch_tostring.hpp",
                    "static inline int stringify(void) { return 0; }\n",
                ),
                (
                    "tests/t.cpp",
                    "#include <vector>\n#include <catch2/catch_tostring.hpp>\nint f() { return stringify(); }\n",
                ),
            ],
        ),
        1,
        &["stringify"],
        &[],
    );
}

// `<errno.h>` names the system header: no include implies `include/uv` as an include path,
// so libuv's `include/uv/errno.h` is reached only as `"uv/errno.h"`.
#[test]
fn a_c_angle_include_reaches_no_header_off_the_implied_include_paths() {
    let files = digest_in(
        "c",
        &[
            ("include/uv.h", "#include \"uv/errno.h\"\n"),
            (
                "include/uv/errno.h",
                "#include <errno.h>\nstatic inline int uv_err(void) { return 0; }\n",
            ),
            (
                "src/core.c",
                "#include <uv.h>\nint f(void) { return uv_err(); }\n",
            ),
            (
                "test/t.c",
                "#include <errno.h>\nint f(void) { return uv_err(); }\n",
            ),
        ],
    );
    assert_sees(&files, 2, &["uv_err"], &[]);
    assert_sees(&files, 3, &[], &["uv_err"]);
}

// A build names its project's top as an include path, `-I.`, so `<config.h>` from `src/` reaches
// the scan root's `config.h`, also beside an unrelated second root.
#[test]
fn a_c_angle_include_reaches_a_header_at_a_scan_root() {
    let files = digest_in(
        "c",
        &[
            ("p1/config.h", "static inline int cfg(void) { return 0; }\n"),
            (
                "p1/src/main.c",
                "#include <config.h>\nint f(void) { return cfg(); }\n",
            ),
            ("p2/other.c", "int other(void) { return 1; }\n"),
        ],
    );
    let visible = |roots: &[&str]| {
        let roots: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        let table = corpus_symbols(&files);
        names_of(&corpus_visibility(&files, &table, &roots)[1])
    };
    assert!(visible(&["p1", "p2"]).contains("cfg"));
    assert!(visible(&["p1"]).contains("cfg"));
    assert!(!visible(&["."]).contains("cfg"));
}

// `TEST_CASE() { ... }` parses as a function with no type, which C++ allows only for a
// class's constructor, so it is a macro invocation and defines no `TEST_CASE`.
#[test]
fn a_cpp_typeless_function_outside_a_class_defines_no_name() {
    let files = digest(&[
        (
            "cpp",
            "a.cpp",
            "TEST_CASE() {\n}\nint helper() { return 0; }\n",
        ),
        (
            "cpp",
            "b.cpp",
            "struct Foo { Foo() {} int v; };\nFoo::Foo(int) {}\n",
        ),
    ]);
    let mut names: Vec<_> = corpus_symbols(&files)
        .defs
        .iter()
        .filter(|d| d.kind == DefKind::Function)
        .map(|d| d.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["helper"]);
}

// `struct loop *l` names a struct and `struct loop;` declares one; only a body defines it,
// so a file mentioning a type never competes with the file defining it.
#[test]
fn a_c_struct_without_a_body_defines_nothing() {
    let files = digest(&[
        (
            "c",
            "a.c",
            "struct fwd;\nint f(struct loop *l) { return 0; }\nstruct node { int v; };\n",
        ),
        (
            "cpp",
            "a.cpp",
            "class Fwd;\nstruct Ref;\nint g(Ref *r);\nclass Body { int v; };\n",
        ),
    ]);
    let mut names: Vec<_> = corpus_symbols(&files)
        .defs
        .iter()
        .filter(|d| d.kind != DefKind::Function)
        .map(|d| d.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["Body", "node"]);
}

// glibc's symbol macros end without a semicolon, so tree-sitter-c recovers each as the head
// of a function: `weak_alias (a, b)` before a definition, `attribute_hidden` before the real
// name, `__typeof (x)` after `extern`. Each leaves a parse error between the name it reads and
// the body, or the real head's tokens after the parameters, and defines nothing. Neither does
// `else if (f (x))`, which error recovery can leave at the top level. An error before the
// name, an `#endif` splitting an attribute from its function, or inside a body leaves the
// name defined.
#[test]
fn a_c_definition_with_an_error_in_its_head_defines_nothing() {
    let files = digest_in(
        "c",
        &[
            (
                "alias.c",
                "libc_hidden_def (set_mode)\nweak_alias (set_mode, mode_set)\n\nvoid\nstart (u_long low, u_long high)\n{\n  long int min, max;\n  min = TUNABLE_GET (min, int32_t, NULL);\n  if (max < min)\n    {\n      max = min;\n    }\n}\n",
            ),
            (
                "hidden.c",
                "void\nattribute_hidden\ncheck (bool *seen)\n{\n  *seen = false;\n}\n",
            ),
            (
                "proto.h",
                "int set_affinity (pthread_attr_t *, size_t, const cpu_set_t *);\nlibc_hidden_proto (set_affinity)\nextern __typeof (get_default) __get_default;\nlibc_hidden_proto (__get_default)\nextern int __rwlock_init (pthread_rwlock_t *__restrict __rwlock,\n\t\t\t  const pthread_rwlockattr_t *__restrict\n\t\t\t  __attr);\nextern int __rwlock_destroy (pthread_rwlock_t *__rwlock);\nstatic inline int\nhelper (void)\n{\n  return 0;\n}\n",
            ),
            (
                "trailing.c",
                "int\nset_up (void)\n{\n\treturn (0);\n}\nlibc_hidden_def (set_up)\nweak_alias (set_up, setup)\n\nint\ntear_down (void)\n{\n\treturn (1);\n}\n",
            ),
            (
                "branch.c",
                "#ifdef FE_UNDERFLOW\nelse if (fetestexcept (FE_UNDERFLOW))\n  {\n    puts (\"raises underflow\");\n  }\n#endif\n",
            ),
            (
                "guarded.c",
                "static void init(void) {\n}\n\n#ifdef __MVS__\n__attribute__((destructor))\n#endif\nvoid cleanup(void) {\n  unsigned int i;\n}\n#endif\n",
            ),
            (
                "complex.c",
                "int\nis_real (double _Complex x)\n{\n  return 1;\n}\n",
            ),
            (
                "options.c",
                "int\nlong_opts (int argc, char *__getopt_argv_const *argv)\n{\n  return argc;\n}\n",
            ),
            (
                "attribute.c",
                "void\nstop (void) __attribute__ ((noreturn))\n{\n  for (;;);\n}\n",
            ),
            (
                "kept.c",
                "int\nold (a)\n     int a;\n{\n  return a;\n}\nint\nbroken (void)\n{\n  FOO ( ;\n  return 0;\n}\n",
            ),
        ],
    );
    let mut names: Vec<_> = corpus_symbols(&files)
        .defs
        .iter()
        .filter(|d| d.kind == DefKind::Function)
        .map(|d| d.name.clone())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "broken",
            "cleanup",
            "init",
            "is_real",
            "long_opts",
            "old",
            "set_up",
            "stop"
        ]
    );
}

// A bare name never reaches a struct tag in another file; `struct ctx` does.
#[test]
fn a_c_variable_never_reaches_a_struct_tag_in_another_file() {
    let files = digest_in(
        "c",
        &[
            ("ctx.h", "struct ctx { int v; };\n"),
            (
                "a.c",
                "#include \"ctx.h\"\nint f(int ctx) { return ctx; }\nint g(struct ctx *p) { return p->v; }\n",
            ),
        ],
    );
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table, &[]);
    let reaching_ctx: Vec<_> = linkage
        .references
        .iter()
        .filter(|r| r.reference.name == "ctx")
        .map(|r| (r.file, r.reference.namespace))
        .collect();
    assert_eq!(reaching_ctx, [(1, Namespace::Types)]);
}

// An import specifier names a value or a type, so an import without `type` still reaches an
// interface in another file.
#[test]
fn a_typescript_value_import_reaches_an_interface() {
    let files = digest(&[
        ("typescript", "a.ts", "export interface Row { a: number }\n"),
        (
            "typescript",
            "b.ts",
            "import { Row } from './a';\nexport { Row };\n",
        ),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table, &[]);
    let reaching_row: Vec<_> = linkage
        .references
        .iter()
        .filter(|r| r.reference.name == "Row")
        .map(|r| (r.file, r.candidates.len()))
        .collect();
    assert_eq!(reaching_row, [(1, 1), (1, 1)]);
}

// A C++ constructor's name reaches its class in another file, as a bare name there would.
#[test]
fn a_cpp_constructor_reaches_its_class_in_another_file() {
    let files = digest_in(
        "cpp",
        &[
            ("bar.h", "class Bar { public: Bar(); };\n"),
            ("bar.cpp", "#include \"bar.h\"\nBar::Bar() {}\n"),
        ],
    );
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table, &[]);
    let reaching_bar: Vec<_> = linkage
        .references
        .iter()
        .filter(|r| r.reference.name == "Bar")
        .map(|r| (r.file, r.candidates.len()))
        .collect();
    assert_eq!(reaching_bar, [(1, 1)]);
}

/// Per reference to `name` in `files[at]` that reaches a definition, in source order, each
/// definition it reaches as its file and its namespace-qualified name.
fn reached(files: &[FileDigest], at: usize, name: &str) -> Vec<Vec<(usize, String)>> {
    let table = corpus_symbols(files);
    let linkage = resolve_linkage(files, &table, &[]);
    linkage
        .references
        .iter()
        .filter(|r| r.file == at && r.reference.name == name)
        .map(|r| {
            r.candidates
                .iter()
                .map(|&di| {
                    let d = &table.defs[di];
                    let path = d.module_path.iter().chain([&d.name]);
                    let qualified: Vec<&str> = path.map(String::as_str).collect();
                    (d.file, qualified.join("::"))
                })
                .collect()
        })
        .collect()
}

/// One reached definition per reference, each in file `file`.
fn each_in(file: usize, qualified: &[&str]) -> Vec<Vec<(usize, String)>> {
    qualified
        .iter()
        .map(|q| vec![(file, (*q).to_owned())])
        .collect()
}

/// Asserts that `name` in `use.cpp` reaches the definition in the file `home` alone, over
/// `files` that each include the header `x.hpp`, or `x.h` where that is their first.
#[track_caller]
fn assert_cpp_reaches(files: &[(&str, &str, &str)], name: &str, home: &str) {
    let header = files[0].1;
    let sources: Vec<String> = files
        .iter()
        .map(|&(_, path, source)| {
            if path == header {
                source.to_owned()
            } else {
                format!("#include \"{header}\"\n{source}")
            }
        })
        .collect();
    let spec: Vec<(&str, &str, &str)> = files
        .iter()
        .zip(&sources)
        .map(|(&(lang, path, _), source)| (lang, path, source.as_str()))
        .collect();
    let at = |path: &str| spec.iter().position(|f| f.1 == path).unwrap();
    let homes: Vec<Vec<usize>> = reached(&digest(&spec), at("use.cpp"), name)
        .into_iter()
        .map(|found| found.into_iter().map(|(file, _)| file).collect())
        .collect();
    assert_eq!(homes, [[at(home)]], "{spec:?}");
}

#[test]
fn a_cpp_reference_prefers_a_definition_its_translation_unit_declares() {
    // Nothing declares `N::clampi` to `use.cpp`, so the header's global one answers.
    assert_cpp_reaches(
        &[
            (
                "cpp",
                "x.hpp",
                "static inline int clampi(int a) { return a; }\n",
            ),
            (
                "cpp",
                "lib.cpp",
                "namespace N { int clampi(int a) { return a; } }\n",
            ),
            (
                "cpp",
                "use.cpp",
                "namespace N { int use() { return clampi(1); } }\n",
            ),
        ],
        "clampi",
        "x.hpp",
    );
    // `Y::h` is found only by its argument's namespace, after the declared global `h`.
    assert_cpp_reaches(
        &[
            (
                "cpp",
                "x.hpp",
                "namespace X { struct S {}; }\nint h(int);\n",
            ),
            ("cpp", "lib.cpp", "int h(int n) { return n; }\n"),
            (
                "cpp",
                "use.cpp",
                "namespace Y { int h(X::S s) { return 3; } }\nint use() { return h(1); }\n",
            ),
        ],
        "h",
        "lib.cpp",
    );
}

#[test]
fn a_cpp_reference_reaches_an_external_definition_through_its_real_scope() {
    let declared =
        "namespace N { struct Foo { struct Impl; }; int f(); extern int v; int ext(int); }\n";
    let defined = "namespace N { int ext(int a) { return a; } }\n";
    let inline = "namespace A { inline namespace v1 { int ext(int); } }\n";
    for (header, lib, uses) in [
        (
            declared,
            defined,
            "struct P { int ext() { return N::ext(1); } };\n",
        ),
        (
            declared,
            defined,
            "struct N::Foo::Impl { int run() { return ext(1); } };\n",
        ),
        (
            declared,
            defined,
            "int N::f() { struct L { int m() { return ext(1); } }; return 0; }\n",
        ),
        (declared, defined, "int N::v = ext(1);\n"),
        (
            declared,
            defined,
            "namespace d = N;\nusing namespace d;\nint use() { return ext(1); }\n",
        ),
        (
            inline,
            "namespace A { namespace v1 { int ext(int a) { return a; } } }\n",
            "int use() { return A::ext(1) + 1; }\n",
        ),
        (
            inline,
            "int A::v1::ext(int a) { return a; }\n",
            "int use() { return A::v1::ext(1); }\n",
        ),
        (
            "namespace D { int ext(int); }\nnamespace A { using D::ext; }\n",
            "namespace D { int ext(int a) { return a; } }\n",
            "int use() { return A::ext(1); }\n",
        ),
        (
            "int ext(int);\nnamespace A { using ::ext; }\n",
            "int ext(int a) { return a; }\n",
            "int use() { return A::ext(1); }\n",
        ),
    ] {
        assert_cpp_reaches(
            &[
                ("cpp", "x.hpp", header),
                ("cpp", "lib.cpp", lib),
                ("cpp", "use.cpp", uses),
            ],
            "ext",
            "lib.cpp",
        );
    }
}

// A C parse of a header records no namespace, so a qualified name no C++ file defines reaches
// what such a header defines, except through `std`. A definition of the whole qualified name
// comes first, as the header may hold its declaration.
#[test]
fn a_cpp_qualified_reference_reaches_a_header_parsed_as_c() {
    let header = "static inline int load(int a) { return a; }\n";
    let uses = "int use() { return N::load(1); }\n";
    let unrelated = "int other() { return 1; }\n";
    let exact = "namespace N { int load(int a) { return a; } }\n";
    for (lib, home) in [(unrelated, "x.h"), (exact, "lib.cpp")] {
        assert_cpp_reaches(
            &[
                ("c", "x.h", header),
                ("cpp", "lib.cpp", lib),
                ("cpp", "use.cpp", uses),
            ],
            "load",
            home,
        );
    }
    let files = digest(&[
        ("c", "x.h", header),
        (
            "cpp",
            "use.cpp",
            "#include \"x.h\"\nint use() { return std::load(1); }\n",
        ),
    ]);
    assert_eq!(
        reached(&files, 1, "load"),
        Vec::<Vec<(usize, String)>>::new()
    );
}

/// A C++ corpus of `lib.cpp` and `use.cpp`, linked through the header `x.hpp`.
fn cpp_pair(lib: &str, uses: &str) -> Vec<FileDigest> {
    let lib = format!("#include \"x.hpp\"\n{lib}");
    let uses = format!("#include \"x.hpp\"\n{uses}");
    digest_in(
        "cpp",
        &[
            ("x.hpp", "int declared();\n"),
            ("lib.cpp", &lib),
            ("use.cpp", &uses),
        ],
    )
}

// A function inside `namespace Catch` is reached from another file as `Catch::helper` and
// bare from inside `namespace Catch`, as a top-level one is bare from anywhere.
#[test]
fn a_cpp_namespace_member_is_reached_qualified_or_from_inside_its_namespace() {
    let files = digest_in(
        "cpp",
        &[
            (
                "src/catch2/a.hpp",
                "namespace Catch { int helper(int x); }\nint top(int x);\n",
            ),
            (
                "src/catch2/a.cpp",
                "#include <catch2/a.hpp>\nnamespace Catch { int helper(int x) { return x + 1; } }\nint top(int x) { return x * 2; }\n",
            ),
            (
                "tests/t.cpp",
                "#include <catch2/a.hpp>\nint use1(int y) { return Catch::helper(y); }\nint use2(int y) { return top(y); }\nnamespace Catch { int use3(int y) { return helper(y); } }\n",
            ),
        ],
    );
    assert_eq!(
        reached(&files, 2, "helper"),
        each_in(1, &["Catch::helper", "Catch::helper"])
    );
    assert_eq!(reached(&files, 2, "top"), each_in(1, &["top"]));
}

// `namespace A::B` nests as `namespace A { namespace B }` does, and an inline namespace's
// members are members of the namespace around it.
#[test]
fn a_cpp_nested_or_inline_namespace_extends_the_qualified_name() {
    let files = cpp_pair(
        "namespace A::B { int f() { return 1; } }\nnamespace A { namespace B { int g() { return 2; } } inline namespace v1 { int h() { return 3; } } }\n",
        "int u() { return A::B::f() + A::B::g() + A::h(); }\nnamespace A { int w() { return B::f() + h(); } }\nint bare() { return f() + g() + h(); }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["A::B::f", "A::B::f"]));
    assert_eq!(reached(&files, 2, "g"), each_in(1, &["A::B::g"]));
    assert_eq!(reached(&files, 2, "h"), each_in(1, &["A::h", "A::h"]));
}

// `int Catch::helper(int)` defines `helper` in `Catch`, wherever it is written, and its body
// looks names up from `Catch`. `int Catch::Foo::bar()` defines a member of the class `Foo`,
// which no namespace lookup reaches.
#[test]
fn a_cpp_out_of_line_definition_belongs_to_the_namespace_its_declarator_names() {
    let files = cpp_pair(
        "namespace Catch { namespace Detail {} struct Foo { int bar(); int run(); }; }\nint Catch::helper(int x) { return x; }\nnamespace Catch { int Detail::inner() { return 1; } }\nint Catch::Foo::bar() { return 2; }\n",
        "int u() { return Catch::helper(1) + Catch::Detail::inner() + Catch::bar(); }\nnamespace Catch { int w() { return helper(1) + bar(); } }\nint Catch::Foo::run() { return helper(2); }\n",
    );
    assert_eq!(
        reached(&files, 2, "helper"),
        each_in(1, &["Catch::helper", "Catch::helper", "Catch::helper"])
    );
    assert_eq!(
        reached(&files, 2, "inner"),
        each_in(1, &["Catch::Detail::inner"])
    );
    assert_eq!(
        reached(&files, 2, "bar"),
        Vec::<Vec<(usize, String)>>::new()
    );
    let table = corpus_symbols(&files);
    assert!(
        table
            .defs
            .iter()
            .all(|d| d.name != "bar" && d.name != "run")
    );
}

// `X::f` names only the `f` of namespace `X`, and `::f` only the global one, even inside an
// `X` declaring its own `f`.
#[test]
fn a_cpp_qualified_reference_reaches_the_definition_of_that_qualified_name() {
    let files = cpp_pair(
        "int f() { return 0; }\nnamespace X { int f() { return 1; } }\nnamespace Y { int f() { return 2; } }\n",
        "int a() { return X::f(); }\nnamespace X { int b() { return ::f(); } }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f", "f"]));
}

// A bare name inside namespace `X` finds `X`'s own definition first, which hides the global
// one, and the global one from a namespace declaring none.
#[test]
fn a_cpp_bare_reference_looks_through_its_namespaces_then_the_global_one() {
    let files = cpp_pair(
        "int f() { return 0; }\nnamespace X { int f() { return 1; } }\nnamespace Y { int f() { return 2; } }\n",
        "namespace X { int b() { return f(); } }\nint c() { return f(); }\nnamespace Z { int d() { return f(); } }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f", "f", "f"]));
}

// `using namespace X;` opens `X` from where it stands to the end of its scope, a file, a
// namespace or a block. `using Y::f;` declares `f` in its scope, hiding what an outer one
// opens.
#[test]
fn a_cpp_using_opens_a_namespace_or_one_name_for_the_rest_of_its_scope() {
    let files = cpp_pair(
        "namespace X { int f() { return 1; } int g() { return 2; } }\nnamespace Y { int f() { return 3; } int h() { return 4; } }\n",
        "int before() { return g(); }\nusing namespace X;\nint a() { return f() + g(); }\nnamespace N { using Y::f; int b() { return f(); } }\nint c() { using namespace Y; return h(); }\nint d() { return h(); }\n",
    );
    assert_eq!(
        reached(&files, 2, "f"),
        each_in(1, &["X::f", "Y::f", "Y::f"])
    );
    assert_eq!(reached(&files, 2, "g"), each_in(1, &["X::g"]));
    assert_eq!(reached(&files, 2, "h"), each_in(1, &["Y::h"]));
}

// An anonymous namespace gives its members internal linkage, as `static` does: only the
// files including their own reach them.
#[test]
fn a_cpp_anonymous_namespace_member_stays_in_its_translation_unit() {
    let files = digest_in(
        "cpp",
        &[
            ("x.hpp", "namespace { int hidden() { return 1; } }\n"),
            (
                "lib.cpp",
                "#include \"x.hpp\"\nnamespace { int secret() { return 2; } }\nint api() { return secret(); }\n",
            ),
            (
                "use.cpp",
                "#include \"x.hpp\"\nint u() { return hidden() + secret(); }\n",
            ),
        ],
    );
    assert_eq!(reached(&files, 2, "hidden"), each_in(0, &["hidden"]));
    assert_eq!(
        reached(&files, 2, "secret"),
        Vec::<Vec<(usize, String)>>::new()
    );
}

// `namespace fs = A::B;` makes `fs::f` name `A::B::f`, in a file or a block.
#[test]
fn a_cpp_namespace_alias_names_the_namespace_it_binds() {
    let files = cpp_pair(
        "namespace A { namespace B { int f() { return 1; } } }\nint top() { return 0; }\n",
        "namespace fs = A::B;\nint u() { return fs::f() + ::top(); }\nint v() { namespace g = A; return g::B::f(); }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["A::B::f", "A::B::f"]));
    assert_eq!(reached(&files, 2, "top"), each_in(1, &["top"]));
}

// A `using` in an anonymous namespace holds past it, as the namespace's members do.
#[test]
fn a_cpp_using_in_an_anonymous_namespace_holds_after_it() {
    let files = cpp_pair(
        "namespace X { int f() { return 1; } }\n",
        "namespace { using namespace X; }\nint u() { return f(); }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f"]));
}

// A call with arguments also searches the namespaces of its arguments' types, which deadhead
// does not read, so a call that ordinary lookup finds nothing for reaches every namespace's
// function of that name. One without arguments, or a name ordinary lookup finds, does not.
#[test]
fn a_cpp_call_ordinary_lookup_misses_reaches_any_namespace_by_its_arguments() {
    let files = digest_in(
        "cpp",
        &[
            (
                "x.hpp",
                "namespace X { struct S {}; int f(S s); int g(); }\nint h(int n);\nnamespace Y { int h(X::S s); }\n",
            ),
            (
                "lib.cpp",
                "#include \"x.hpp\"\nnamespace X { int f(S s) { return 1; } int g() { return 2; } }\nint h(int n) { return n; }\nnamespace Y { int h(X::S s) { return 3; } }\n",
            ),
            (
                "use.cpp",
                "#include \"x.hpp\"\nint u(X::S s) { return f(s) + g() + h(1); }\n",
            ),
        ],
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f"]));
    assert_eq!(reached(&files, 2, "g"), Vec::<Vec<(usize, String)>>::new());
    assert_eq!(reached(&files, 2, "h"), each_in(1, &["h"]));
}

// Argument-dependent lookup searches only namespaces the translation unit declares: a
// function neither defined nor declared in a file the caller's includes reach is out of
// sight, as `tls::read` is for a call to POSIX `read`.
#[test]
fn a_cpp_call_ordinary_lookup_misses_reaches_only_what_its_includes_declare() {
    let files = digest_in(
        "cpp",
        &[
            ("common.hpp", "int common();\n"),
            (
                "net.hpp",
                "#include \"common.hpp\"\nnamespace tls { struct Conn {}; int read(Conn c, int n); int write(Conn c, int n); }\n",
            ),
            (
                "net.cpp",
                "#include \"net.hpp\"\nnamespace tls { int read(Conn c, int n) { return n; } int write(Conn c, int n) { return n; } }\n",
            ),
            (
                "use.cpp",
                "#include \"common.hpp\"\nnamespace app { int u(int fd, char* b) { return read(fd, b, 3); } }\n",
            ),
            (
                "send.cpp",
                "#include \"net.hpp\"\nnamespace app { int s(tls::Conn c) { return write(c, 3); } }\n",
            ),
        ],
    );
    assert_eq!(
        reached(&files, 3, "read"),
        Vec::<Vec<(usize, String)>>::new()
    );
    assert_eq!(reached(&files, 4, "write"), each_in(2, &["tls::write"]));
}

// Inside a member function a bare call may name a member of the class, which hides every
// namespace from argument-dependent lookup, so it reaches no other namespace's function.
#[test]
fn a_cpp_call_in_a_member_function_reaches_no_namespace_by_its_arguments() {
    let files = digest_in(
        "cpp",
        &[
            ("z.hpp", "namespace Z { struct V {}; int Render(V v); }\n"),
            (
                "z.cpp",
                "#include \"z.hpp\"\nnamespace Z { int Render(V v) { return 1; } }\n",
            ),
            (
                "use.cpp",
                "#include \"z.hpp\"\nstruct R {\n    int Render(Z::V v);\n    int inside(Z::V v) { return Render(v); }\n    int go(Z::V v);\n};\nint R::go(Z::V v) { return Render(v); }\n",
            ),
        ],
    );
    assert_eq!(
        reached(&files, 2, "Render"),
        Vec::<Vec<(usize, String)>>::new()
    );
}

// Only a callee or a type in a parse error reads as a name: the grammar recovers the rest
// as identifiers, parameters and locals among them, which reach nothing. `::value` names
// the global `value` there as anywhere.
#[test]
fn a_cpp_name_in_a_parse_error_reaches_namespace_members_only_as_a_callee_or_a_type() {
    let files = digest_in(
        "cpp",
        &[
            (
                "x.hpp",
                "namespace X { int value(); int f(int v); template <typename U> int g(int v) { return v; } struct T {}; }\n",
            ),
            (
                "x.cpp",
                "#include \"x.hpp\"\nnamespace X { int value() { return 1; } int f(int v) { return v; } }\n",
            ),
            (
                "use.cpp",
                "#include \"x.hpp\"\nTEMPLATE_CASE(\"name\", float) {\n    T t;\n    CHECK( f(value) == 1 && g<T>(value) == 2 && ::value() == 3 );\n}\n",
            ),
        ],
    );
    assert_eq!(
        reached(&files, 2, "value"),
        Vec::<Vec<(usize, String)>>::new()
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f"]));
    assert_eq!(reached(&files, 2, "g"), each_in(0, &["X::g"]));
    assert_eq!(reached(&files, 2, "T"), each_in(0, &["X::T"]));
}

// A `using` at namespace scope in a header holds in each file including it, a directive
// written inside a namespace only within that namespace.
#[test]
fn a_cpp_using_in_a_header_holds_in_its_includers() {
    let files = digest_in(
        "cpp",
        &[
            (
                "lib.hpp",
                "namespace X { int g(); int h(); int k(); }\nnamespace W { int m(); }\n",
            ),
            (
                "lib.cpp",
                "#include \"lib.hpp\"\nnamespace X { int g() { return 1; } int h() { return 2; } int k() { return 3; } }\nnamespace W { int m() { return 4; } }\n",
            ),
            (
                "mid.hpp",
                "#include \"lib.hpp\"\nusing namespace X;\nnamespace Y { using X::h; }\nnamespace Q { using namespace W; }\n",
            ),
            (
                "use.cpp",
                "#include \"mid.hpp\"\nint u() { return g() + m(); }\nnamespace Y { int w() { return h(); } }\nnamespace Q { int q() { return m(); } }\n",
            ),
        ],
    );
    assert_eq!(reached(&files, 3, "g"), each_in(1, &["X::g"]));
    assert_eq!(reached(&files, 3, "h"), each_in(1, &["X::h"]));
    assert_eq!(reached(&files, 3, "m"), each_in(1, &["W::m"]));
}

// A directive in a namespace holds wherever that namespace is reopened later in the file,
// and a qualified name looks through the directives of the namespace it names, as an
// unqualified one does through those of the namespaces it searches, one opening another.
#[test]
fn a_cpp_using_directive_follows_its_namespace_and_other_directives() {
    let files = cpp_pair(
        "namespace B { int f() { return 1; } }\nnamespace X { int g() { return 2; } }\nnamespace C { int k() { return 3; } }\n",
        "namespace A { using namespace B; }\nint u() { return A::f(); }\nnamespace N { using namespace X; }\nnamespace N { int v() { return g(); } }\nnamespace D { using namespace C; }\nnamespace E { using namespace D; int w() { return k(); } }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["B::f"]));
    assert_eq!(reached(&files, 2, "g"), each_in(1, &["X::g"]));
    assert_eq!(reached(&files, 2, "k"), each_in(1, &["C::k"]));
}

// A name C++ lookup finds in its own file stays there, as one the scope walk binds does,
// and reaches no same-named function another file defines.
#[test]
fn a_cpp_name_found_in_its_own_file_reaches_no_other_file() {
    let files = cpp_pair(
        "namespace N { int helper() { return 2; } }\n",
        "namespace N { int helper() { return 1; } }\nnamespace N { int a() { return helper(); } }\n",
    );
    assert_eq!(
        reached(&files, 2, "helper"),
        Vec::<Vec<(usize, String)>>::new()
    );
}

// An inline namespace's members are members of the namespace around it, so a qualifier
// naming the inline namespace as well reaches them.
#[test]
fn a_cpp_qualifier_through_an_inline_namespace_reaches_its_members() {
    let files = cpp_pair(
        "namespace A { inline namespace v1 { int f(int x) { return x; } } }\n",
        "int u() { return A::v1::f(1); }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["A::f"]));
}

// `std::size` names `std`'s `size`, never a global one, in a macro body as in code.
#[test]
fn a_cpp_macro_body_reads_the_qualifier_written_before_a_name() {
    let files = cpp_pair(
        "int size(int x) { return x; }\nnamespace X { int g(int x) { return x; } }\n",
        "#define SZ(v) std::size(v)\n#define G(v) X::g(v)\n#define H(v) ::size(v)\n",
    );
    assert_eq!(reached(&files, 2, "size"), each_in(1, &["size"]));
    assert_eq!(reached(&files, 2, "g"), each_in(1, &["X::g"]));
}

// A qualified name the scope walk bound to a same-named function of its own file names
// what its qualifier names, here a function in another file.
#[test]
fn a_cpp_qualified_name_reaches_past_a_same_named_function_in_its_file() {
    let files = cpp_pair(
        "namespace X { int f() { return 1; } }\n",
        "static int f() { return 2; }\nint u() { return X::f() + f(); }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f"]));
}

// A `::` the parse inserted, between a macro and a function's name, qualifies nothing: the
// function is defined where it is written.
#[test]
fn a_cpp_definition_after_a_macro_belongs_to_the_namespace_around_it() {
    let files = cpp_pair(
        "DUCKDB_C_API DUCKDB_V2_ERROR duckdb_v2_free(int env) { return 1; }\n",
        "int u() { return duckdb_v2_free(1); }\n",
    );
    assert_eq!(
        reached(&files, 2, "duckdb_v2_free"),
        each_in(1, &["duckdb_v2_free"])
    );
}

// A name inside a parse error has no reliable place, here a macro invocation the grammar
// reads as a call, so it reaches every namespace's definition of that name its qualifier,
// read in place, could name.
#[test]
fn a_cpp_name_in_a_parse_error_reaches_namespace_members_unqualified() {
    let files = cpp_pair(
        "namespace X { int f() { return 1; } }\n",
        "TEMPLATE_CASE(\"name\", float, double) {\n    CHECK( f() == 1 && X::f() == 1 && Y::f() == 2 );\n}\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f", "X::f"]));
}

// `s.size()` names a member of `s`'s class, never a function at namespace scope.
#[test]
fn a_cpp_member_access_reaches_no_namespace_function() {
    let files = cpp_pair(
        "namespace X { int size() { return 1; } }\nint len() { return 0; }\n",
        "struct S { int size(); int len(); };\nint u(S s) { return s.size() + s.len(); }\n",
    );
    assert_eq!(
        reached(&files, 2, "size"),
        Vec::<Vec<(usize, String)>>::new()
    );
    assert_eq!(
        reached(&files, 2, "len"),
        Vec::<Vec<(usize, String)>>::new()
    );
}

// A macro body expands wherever the macro is used, so the names in it reach a namespace's
// members whatever namespace the definition sits in.
#[test]
fn a_cpp_macro_body_reaches_namespace_members_unqualified() {
    let files = cpp_pair(
        "namespace X { int f() { return 1; } }\n",
        "#define CALL() X::f()\n#define BARE() f()\nint u() { return 0; }\n",
    );
    assert_eq!(reached(&files, 2, "f"), each_in(1, &["X::f", "X::f"]));
}

// `export default Row` names a value or a type, so it reaches an imported interface.
#[test]
fn a_typescript_default_export_reaches_an_interface() {
    let files = digest(&[
        ("typescript", "a.ts", "export interface Row { a: number }\n"),
        (
            "typescript",
            "b.ts",
            "import { Row } from './a';\nexport default Row;\n",
        ),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table, &[]);
    let reaching_row: Vec<_> = linkage
        .references
        .iter()
        .filter(|r| r.reference.name == "Row")
        .map(|r| (r.file, r.candidates.len()))
        .collect();
    assert_eq!(reaching_row, [(1, 1), (1, 1)]);
}

#[test]
fn a_ruby_module_body_stays_invisible_across_a_require() {
    assert_sees(
        &digest_in(
            "ruby",
            &[
                ("main.rb", "require_relative 'a'\nrequire_relative 'b'\n"),
                (
                    "a.rb",
                    "def spliced\n  1\nend\nmodule A\n  def nested\n    2\n  end\nend\n",
                ),
                ("b.rb", "def f\n  1\nend\n"),
            ],
        ),
        2,
        &["spliced"],
        &["nested", "A.nested"],
    );
}

#[test]
fn a_directory_model_language_keeps_bare_names() {
    let files = digest(&[
        (
            "go",
            "p/a.go",
            "package p\n\nfunc Helper() int { return 1 }\n",
        ),
        ("go", "p/b.go", "package p\n\nfunc F() int { return 2 }\n"),
        (
            "go",
            "q/c.go",
            "package q\n\nfunc Other() int { return 3 }\n",
        ),
    ]);
    let names = visible_names(&files, 1);
    assert!(names.contains("Helper"));
    assert!(!names.contains("Other"));
    assert!(names.iter().all(|n| !n.contains('.')));
}

/// Whether `b.{ext}`, written as `importer`, sees the `helper` that `a.{ext}`, written as
/// `exporter`, exports.
fn imports_helper(lang: &str, ext: &str, exporter: &str, importer: &str) -> bool {
    let (a, b) = (format!("a.{ext}"), format!("b.{ext}"));
    let files = digest(&[(lang, &a, exporter), (lang, &b, importer)]);
    visible_names(&files, 1).contains("helper")
}

#[test]
fn a_typescript_import_resolves_a_js_specifier_to_its_source_file() {
    assert!(imports_helper(
        "typescript",
        "ts",
        "export function helper(): number {\n  return 1;\n}\n",
        "import { helper } from './a.js';\nexport function f(): number {\n  return helper();\n}\n",
    ));
}

#[test]
fn a_javascript_import_still_resolves_a_bare_relative_specifier() {
    assert!(imports_helper(
        "javascript",
        "js",
        "export function helper() {\n  return 1;\n}\n",
        "import { helper } from './a';\nexport function f() {\n  return helper();\n}\n",
    ));
}

#[test]
fn an_import_sees_only_the_names_it_brings_in_and_the_module_exports() {
    let files = digest(&[
        (
            "typescript",
            "a.ts",
            "export function shown() { return 1; }\nexport function other() { return 2; }\nfunction hidden() { return 3; }\n",
        ),
        (
            "typescript",
            "b.ts",
            "import { shown, hidden } from './a';\nexport function f() { return shown() + hidden(); }\n",
        ),
    ]);
    assert_eq!(
        visible_names(&files, 1),
        BTreeSet::from(["shown".to_owned()])
    );
}

#[test]
fn an_exported_generator_declaration_is_visible_to_an_importer_ecmascript() {
    for (lang, ext) in [("javascript", "js"), ("typescript", "ts")] {
        let files = digest(&[
            (
                lang,
                &format!("a.{ext}"),
                "export function* gen() {\n  yield 1;\n}\n",
            ),
            (
                lang,
                &format!("b.{ext}"),
                "import { gen } from './a';\nexport function f() {\n  return gen();\n}\n",
            ),
        ]);
        assert!(visible_names(&files, 1).contains("gen"), "{lang}");
    }
}

#[test]
fn a_python_relative_import_resolves_against_the_importing_package() {
    assert_sees(
        &digest_in(
            "python",
            &[
                ("pkg/util.py", "def helper():\n    return 1\n"),
                ("pkg/__init__.py", "def init_helper():\n    return 2\n"),
                (
                    "pkg/sub/mod.py",
                    "from ..util import helper\nfrom .. import init_helper\n\ndef f():\n    return helper() + init_helper()\n",
                ),
            ],
        ),
        2,
        &["helper", "init_helper"],
        &[],
    );
}

#[test]
fn a_rust_use_resolves_its_module_path_by_suffix() {
    assert_sees(
        &digest_in(
            "rust",
            &[
                ("src/a/b.rs", "pub fn item() {}\npub fn other() {}\n"),
                ("src/c/mod.rs", "pub fn star() {}\n"),
                (
                    "src/main.rs",
                    "use crate::a::b::item;\nuse crate::c::*;\nfn main() { item(); star(); }\n",
                ),
            ],
        ),
        2,
        &["item", "star"],
        &["other"],
    );
}

#[test]
fn a_java_file_sees_its_package_types_and_its_imports() {
    // A method is reached through a receiver, never a bare same-package name.
    assert_sees(
        &digest_in(
            "java",
            &[
                (
                    "com/a/Same.java",
                    "package com.a;\npublic class Same { void m() {} }\n",
                ),
                (
                    "com/b/Other.java",
                    "package com.b;\npublic class Other {}\n",
                ),
                (
                    "com/a/User.java",
                    "package com.a;\nimport com.b.Other;\npublic class User { Same s; Other o; }\n",
                ),
            ],
        ),
        2,
        &["Same", "Other"],
        &["m"],
    );
}

/// Asserts the `(file, name, visibility)` of each definition in `files`, sorted.
#[track_caller]
fn assert_visibilities(files: &[FileDigest], expected: &[(usize, &str, Visibility)]) {
    let table = corpus_symbols(files);
    let mut rows: Vec<_> = table
        .defs
        .iter()
        .map(|d| (d.file, d.name.as_str(), d.visibility))
        .collect();
    rows.sort();
    assert_eq!(rows, expected);
}

#[test]
fn visibility_reads_each_languages_declared_modifier() {
    let files = digest(&[
        ("rust", "a.rs", "pub fn open() {}\nfn closed() {}\n"),
        (
            "c",
            "a.c",
            "static int closed(void) { return 1; }\nint open(void) { return 2; }\n",
        ),
        (
            "ruby",
            "a.rb",
            "class K\n  def open\n  end\n  private\n  def closed\n  end\nend\n",
        ),
        (
            "java",
            "A.java",
            "public class A {\n  private void closed() {}\n  void open() {}\n}\nclass B {}\n",
        ),
        (
            "php",
            "a.php",
            "<?php\nclass K {\n  private function closed() {}\n  public function open() {}\n}\n",
        ),
        ("python", "a.py", "def f():\n    return 1\n"),
    ]);
    assert_visibilities(
        &files,
        &[
            (0, "closed", Private),
            (0, "open", Public),
            (1, "closed", Private),
            (1, "open", Public),
            (2, "K", Public),
            (2, "closed", Private),
            (2, "open", Public),
            (3, "A", Public),
            (3, "B", Private),
            (3, "closed", Private),
            (3, "open", Public),
            (4, "K", Public),
            (4, "closed", Private),
            (4, "open", Public),
            (5, "f", Unknown),
        ],
    );
}

const LUA_MODULE: &str = "local M = {}\nfunction M.helper() return 1 end\nM.other = function() return 2 end\nlocal function hidden() return 3 end\nfunction M:method() return hidden() end\nreturn M\n";

// A Lua module is the table it returns, so a requiring file reaches its members through
// the local it binds the table to, never by bare name, and never the module's locals.
#[test]
fn a_lua_require_sees_the_module_members_under_its_alias() {
    let files = digest_in(
        "lua",
        &[
            ("lib/util.lua", LUA_MODULE),
            (
                "main.lua",
                "local util = require(\"lib.util\")\nreturn util.helper()\n",
            ),
        ],
    );
    assert_eq!(
        visible_names(&files, 1),
        BTreeSet::from(["util.helper", "util.method", "util.other"].map(str::to_owned))
    );
}

// `require "x"` passes its string without parentheses, and a package directory's module is
// its `init.lua`, as Lua's default search path reads them. A `<const>` attribute on the
// local binds the module all the same.
#[test]
fn a_lua_require_resolves_a_bare_string_and_a_package_init() {
    let files = digest_in(
        "lua",
        &[
            ("lib/init.lua", LUA_MODULE),
            (
                "main.lua",
                "local lib <const> = require \"lib\"\nreturn lib.helper()\n",
            ),
        ],
    );
    assert_sees(
        &files,
        1,
        &["lib.helper"],
        &["helper", "hidden", "lib.hidden"],
    );
}

#[test]
fn a_lua_local_is_private_and_a_table_member_public() {
    let files = digest_in(
        "lua",
        &[(
            "a.lua",
            "local M = {}\nlocal function closed() end\nfunction M.open() end\nfunction open_global() end\nreturn M\n",
        )],
    );
    assert_visibilities(
        &files,
        &[
            (0, "M", Private),
            (0, "closed", Private),
            (0, "open", Public),
            (0, "open_global", Public),
        ],
    );
}

const ZIG_MODULE: &str = "pub fn helper() i32 { return hidden(); }\nfn hidden() i32 { return 3; }\npub const limit = 4;\npub const S = struct {\n    pub fn get(self: S) i32 { _ = self; return 1; }\n};\n";

// A Zig file is a struct, so an importing file reaches its `pub` declarations through the
// name its `@import` binds, never by bare name, and never a private one or a struct's
// method.
#[test]
fn a_zig_import_sees_the_pub_declarations_under_its_alias() {
    let files = digest_in(
        "zig",
        &[
            ("src/lib/util.zig", ZIG_MODULE),
            (
                "src/main.zig",
                "const std = @import(\"std\");\nconst util = @import(\"lib/util.zig\");\npub fn main() void { _ = util.helper(); }\n",
            ),
        ],
    );
    assert_eq!(
        visible_names(&files, 1),
        BTreeSet::from(["util.S", "util.helper", "util.limit"].map(str::to_owned))
    );
}

// An import path is relative to the importing file. A declaration taken off the import,
// `const helper = @import("util.zig").helper`, is seen under its own name.
#[test]
fn a_zig_import_resolves_beside_its_file_and_brings_a_named_declaration() {
    let files = digest_in(
        "zig",
        &[
            ("src/util.zig", ZIG_MODULE),
            (
                "src/cmd/run.zig",
                "const helper = @import(\"../util.zig\").helper;\npub fn run() i32 { return helper(); }\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["helper"], &["hidden", "limit", "util.helper"]);
}

#[test]
fn a_zig_declaration_is_private_unless_pub() {
    let files = digest_in(
        "zig",
        &[(
            "a.zig",
            "pub fn open() void {}\nfn closed() void {}\npub const shown = 1;\nconst kept = 2;\n",
        )],
    );
    assert_visibilities(
        &files,
        &[
            (0, "closed", Private),
            (0, "kept", Private),
            (0, "open", Public),
            (0, "shown", Public),
        ],
    );
}

const ELIXIR_MODULE: &str =
    "defmodule A.B do\n  def f(x), do: g(x)\n  defp g(x), do: x\n  defmacro m(ast), do: ast\nend\n";

// An Elixir module is named in its source, wherever its file sits, so any file reaches its
// public functions by that name. A private one, or a bare name, stays out of reach.
#[test]
fn an_elixir_file_sees_a_module_by_its_declared_name() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/anywhere.ex", ELIXIR_MODULE),
            (
                "lib/c.ex",
                "defmodule C do\n  def run(x), do: A.B.f(x) + A.B.g(x) + f(x)\nend\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["A.B.f"], &["A.B.g", "f", "B.f"]);
}

// `alias A.B` binds `B`, `alias A.B, as: Q` binds `Q` alone, and `alias A.{B, E}` binds each
// of `B` and `E`.
#[test]
fn an_elixir_alias_binds_the_module_under_its_last_name_or_its_as() {
    let other = "defmodule A.E do\n  def h(x), do: x\nend\n";
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_MODULE),
            ("lib/a/e.ex", other),
            (
                "lib/c.ex",
                "defmodule C do\n  alias A.B\n  def run(x), do: B.f(x)\nend\n",
            ),
            (
                "lib/d.ex",
                "defmodule D do\n  alias A.B, as: Q\n  def run(x), do: Q.f(x)\nend\n",
            ),
            (
                "lib/e.ex",
                "defmodule G do\n  alias A.{B, E}\n  def run(x), do: B.f(x) + E.h(x)\nend\n",
            ),
        ],
    );
    assert_sees(&files, 2, &["B.f", "B.m"], &["B.g", "f"]);
    assert_sees(&files, 3, &["Q.f"], &["B.f", "Q.g"]);
    assert_sees(&files, 4, &["B.f", "E.h"], &["A.f", "h"]);
}

// An alias reaches the modules nested under the one it names, `B.Inner.f` after `alias A.B`,
// and a later alias may start from it, `alias B.Inner`.
#[test]
fn an_elixir_alias_reaches_modules_nested_under_it() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/a/b.ex",
                "defmodule A.B do\n  def f(x), do: x\n  defmodule Inner do\n    def deep(x), do: x\n  end\nend\n",
            ),
            (
                "lib/c.ex",
                "defmodule C do\n  alias A.B\n  def run(x), do: B.Inner.deep(x)\nend\n",
            ),
            (
                "lib/d.ex",
                "defmodule D do\n  alias A.B\n  alias B.Inner\n  def run(x), do: Inner.deep(x)\nend\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["B.f", "B.Inner.deep"], &["Inner.deep"]);
    assert_sees(&files, 2, &["Inner.deep", "B.Inner.deep"], &["deep"]);
}

// `import A.B` brings the module's public functions in under their own names.
#[test]
fn an_elixir_import_brings_public_functions_in_bare() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_MODULE),
            (
                "lib/c.ex",
                "defmodule C do\n  import A.B\n  def run(x), do: f(x)\nend\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["f", "m"], &["g", "B.f"]);
}

// A module inside another is named by both, so `C` inside `A` is `A.C`.
#[test]
fn an_elixir_nested_module_is_named_by_its_enclosing_modules() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/a.ex",
                "defmodule A do\n  defmodule C do\n    def f(x), do: x\n  end\nend\n",
            ),
            (
                "lib/d.ex",
                "defmodule D do\n  def run(x), do: A.C.f(x) + C.f(x)\nend\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["A.C.f"], &["C.f"]);
}

/// The cross-file references of `files[at]` that reach a definition, as (line, name).
fn resolved_at(files: &[FileDigest], at: usize) -> Vec<(usize, String)> {
    let table = corpus_symbols(files);
    let file = &files[at];
    resolve_linkage(files, &table, &[])
        .references
        .into_iter()
        .filter(|r| r.file == at)
        .map(|r| {
            let start = file.view().flat.byte_range(r.reference.id).start;
            let line = file.source()[..start].matches('\n').count() + 1;
            (line, r.reference.name)
        })
        .collect()
}

const ELIXIR_NESTED: &str = "defmodule A.B do\n  def f(x), do: x\n  defmodule Inner do\n    def deep(x), do: x\n  end\nend\n";

// An alias or import holds in the module that declares it, so in a file defining several
// modules it reaches neither the others' calls nor their aliases.
#[test]
fn an_elixir_alias_or_import_holds_only_in_its_own_module() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_NESTED),
            (
                "lib/c.ex",
                "defmodule X do\n  alias A.B\n  import A.B\n  def p(x), do: B.f(x) + f(x)\nend\n\
                 defmodule Y do\n  alias B.Inner\n  def r(x), do: B.f(x) + f(x) + Inner.deep(x)\nend\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["B.f", "f"], &["Inner.deep"]);
    assert_eq!(
        resolved_at(&files, 1),
        [(4, "B.f".to_owned()), (4, "f".to_owned())]
    );
}

// A module nested in another inherits the aliases in force where it starts.
#[test]
fn an_elixir_nested_module_inherits_the_enclosing_alias() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_NESTED),
            (
                "lib/c.ex",
                "defmodule X do\n  alias A.B\n  defmodule Z do\n    def r(x), do: B.f(x)\n  end\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 1), [(4, "B.f".to_owned())]);
}

// An alias holds from where it is written, so a call before it reaches nothing.
#[test]
fn an_elixir_alias_holds_only_after_it() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_NESTED),
            (
                "lib/c.ex",
                "defmodule X do\n  def p(x), do: B.f(x)\n  alias A.B\n  def r(x), do: B.f(x)\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 1), [(4, "B.f".to_owned())]);
}

// An alias inside a function holds to the end of that function.
#[test]
fn an_elixir_alias_in_a_function_holds_only_there() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_NESTED),
            (
                "lib/c.ex",
                "defmodule X do\n  def p(x) do\n    alias A.B\n    B.f(x)\n  end\n  def r(x), do: B.f(x)\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 1), [(4, "B.f".to_owned())]);
}

/// The files holding the candidates of each cross-file reference on `line` of `files[at]`.
fn reached_from(files: &[FileDigest], at: usize, line: usize) -> Vec<Vec<usize>> {
    let table = corpus_symbols(files);
    let file = &files[at];
    resolve_linkage(files, &table, &[])
        .references
        .into_iter()
        .filter(|r| {
            let start = file.view().flat.byte_range(r.reference.id).start;
            r.file == at && file.source()[..start].matches('\n').count() + 1 == line
        })
        .map(|r| r.candidates.iter().map(|&di| table.defs[di].file).collect())
        .collect()
}

/// [`resolved_at`] for `lib/c.ex` written after [`ELIXIR_NESTED`].
fn resolved_in(source: &str) -> Vec<(usize, String)> {
    let files = digest_in(
        "elixir",
        &[("lib/a/b.ex", ELIXIR_NESTED), ("lib/c.ex", source)],
    );
    resolved_at(&files, 1)
}

// Each part of a call starts from the aliases in force before the call, so one written in
// the `do` part holds in none of `else`, `rescue`, `catch` or `after`.
#[test]
fn an_elixir_alias_in_a_do_part_stays_out_of_the_else_part() {
    assert_eq!(
        resolved_in(
            "defmodule X do\n  def p(x) do\n    if x do\n      alias A.B\n      B.f(x)\n    else\n      B.f(x)\n    end\n  end\nend\n"
        ),
        [(5, "B.f".to_owned())]
    );
}

#[test]
fn an_elixir_alias_in_a_try_stays_out_of_its_rescue() {
    assert_eq!(
        resolved_in(
            "defmodule X do\n  def p(x) do\n    try do\n      alias A.B\n      B.f(x)\n    rescue\n      e -> B.f(e)\n    after\n      B.f(x)\n    end\n  end\nend\n"
        ),
        [(5, "B.f".to_owned())]
    );
}

#[test]
fn an_elixir_alias_in_a_with_stays_out_of_its_else() {
    assert_eq!(
        resolved_in(
            "defmodule X do\n  def p(x) do\n    with {:ok, y} <- x do\n      alias A.B\n      B.f(y)\n    else\n      _ -> B.f(x)\n    end\n  end\nend\n"
        ),
        [(5, "B.f".to_owned())]
    );
}

#[test]
fn an_elixir_alias_in_a_case_arm_holds_only_in_that_arm() {
    assert_eq!(
        resolved_in(
            "defmodule X do\n  def p(x) do\n    case x do\n      1 ->\n        alias A.B\n        B.f(x)\n      _ ->\n        B.f(x)\n    end\n  end\nend\n"
        ),
        [(6, "B.f".to_owned())]
    );
}

#[test]
fn an_elixir_alias_in_a_fn_holds_only_in_that_fn() {
    assert_eq!(
        resolved_in(
            "defmodule X do\n  def p(x) do\n    g = fn y ->\n      alias A.B\n      B.f(y)\n    end\n    B.f(g)\n  end\nend\n"
        ),
        [(5, "B.f".to_owned())]
    );
}

#[test]
fn an_elixir_alias_in_an_if_holds_to_the_end_of_its_do_part() {
    assert_eq!(
        resolved_in(
            "defmodule X do\n  def p(x) do\n    if x do\n      alias A.B\n      B.f(x)\n    end\n    B.f(x)\n  end\nend\n"
        ),
        [(5, "B.f".to_owned())]
    );
}

#[test]
fn an_elixir_alias_with_as_or_braces_in_a_function_holds_only_there() {
    let other = "defmodule A.E do\n  def h(x), do: x\nend\n";
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_NESTED),
            ("lib/a/e.ex", other),
            (
                "lib/c.ex",
                "defmodule X do\n  def p(x) do\n    alias A.B, as: Q\n    alias A.{B, E}\n    Q.f(x) + B.f(x) + E.h(x)\n  end\n  def r(x), do: Q.f(x) + B.f(x) + E.h(x)\nend\n",
            ),
        ],
    );
    assert_eq!(
        resolved_at(&files, 2),
        [
            (5, "Q.f".to_owned()),
            (5, "B.f".to_owned()),
            (5, "E.h".to_owned())
        ]
    );
}

// A later alias of the same name hides the earlier one where both hold.
#[test]
fn an_elixir_alias_rebinding_a_name_hides_the_earlier_one() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/foo.ex", "defmodule Foo.B do\n  def f(x), do: x\nend\n"),
            ("lib/bar.ex", "defmodule Bar.B do\n  def f(x), do: x\nend\n"),
            (
                "lib/c.ex",
                "defmodule X do\n  alias Foo.B\n  def p(x) do\n    alias Bar.B\n    B.f(x)\n  end\n  def q(x), do: B.f(x)\nend\n",
            ),
        ],
    );
    assert_eq!(reached_from(&files, 2, 5), [vec![1]]);
    assert_eq!(reached_from(&files, 2, 7), [vec![0]]);
}

// `require A.B, as: Q` binds `Q` as an alias would.
#[test]
fn an_elixir_require_with_as_binds_an_alias() {
    assert_eq!(
        resolved_in("defmodule X do\n  require A.B, as: Q\n  def p(x), do: Q.f(x)\nend\n"),
        [(3, "Q.f".to_owned())]
    );
}

// A module defined inside `M` as `A.C` binds `A` to `M.A` from where it starts, for calls
// and for a later alias alike.
#[test]
fn an_elixir_nested_module_binds_its_first_name_in_the_enclosing_module() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/m/a/b.ex",
                "defmodule M.A.B do\n  def f(x), do: x\nend\n",
            ),
            ("lib/a/b.ex", "defmodule A.B do\n  def f(x), do: x\nend\n"),
            (
                "lib/m.ex",
                "defmodule M do\n  def p(x), do: A.B.f(x)\n  defmodule A.C do\n    def g(x), do: A.B.f(x)\n  end\n  alias A.B\n  def r(x), do: A.B.f(x) + B.f(x)\nend\n",
            ),
        ],
    );
    assert_eq!(reached_from(&files, 2, 2), [vec![1]]);
    assert_eq!(reached_from(&files, 2, 4), [vec![0]]);
    assert_eq!(reached_from(&files, 2, 7), [vec![0], vec![0]]);
}

// `only:` keeps the listed functions of an import and `except:` drops them.
#[test]
fn an_elixir_import_reads_its_only_and_except_lists() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_MODULE),
            (
                "lib/c.ex",
                "defmodule X do\n  import A.B, only: [f: 1]\n  def p(x), do: f(x) + m(x)\nend\n\
                 defmodule Y do\n  import A.B, except: [f: 1]\n  def p(x), do: f(x) + m(x)\nend\n",
            ),
        ],
    );
    assert_eq!(
        resolved_at(&files, 1),
        [(3, "f".to_owned()), (7, "m".to_owned())]
    );
}

// `only: []` lists no function, so the import brings in none.
#[test]
fn an_elixir_import_with_an_empty_only_list_brings_in_nothing() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a/b.ex", ELIXIR_MODULE),
            (
                "lib/c.ex",
                "defmodule X do\n  import A.B, only: []\n  def p(x), do: f(x) + m(x)\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 1), []);
}

// `__MODULE__` in an alias or import names the module holding it.
#[test]
fn an_elixir_directive_reads_module_as_the_enclosing_module() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/x/inner.ex",
                "defmodule X.Inner do\n  def deep(x), do: x\nend\n",
            ),
            (
                "lib/y/inner.ex",
                "defmodule Y.Inner do\n  def low(x), do: x\nend\n",
            ),
            (
                "lib/x.ex",
                "defmodule X do\n  alias __MODULE__.Inner\n  def p(x), do: Inner.deep(x)\nend\n\
                 defmodule Y do\n  import __MODULE__.Inner\n  def q(x), do: low(x)\nend\n",
            ),
        ],
    );
    assert_eq!(
        resolved_at(&files, 2),
        [(3, "Inner.deep".to_owned()), (7, "low".to_owned())]
    );
}

// An alias replaces a name's first component wherever it holds, so an alias to a module
// outside the corpus hides an earlier alias of that name and the module the name spells.
#[test]
fn an_elixir_alias_to_an_outside_module_still_hides_the_name() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/foo_b.ex",
                "defmodule Foo.B do\n  def f(x), do: x\nend\n",
            ),
            ("lib/a_b.ex", "defmodule A.B do\n  def g(x), do: x\nend\n"),
            (
                "lib/x.ex",
                "defmodule X do\n  alias Foo.B\n  def p(x) do\n    alias Ext.B\n    B.f(x)\n  end\nend\n\
                 defmodule Y do\n  alias Ext.A\n  def q(x), do: A.B.g(x)\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 2), []);
}

// The alias a nested `defmodule A.C` binds hides `A.B` even where `M.A.B` defines nothing.
#[test]
fn an_elixir_nested_module_alias_hides_the_full_name() {
    let files = digest_in(
        "elixir",
        &[
            ("lib/a_b.ex", "defmodule A.B do\n  def g(x), do: x\nend\n"),
            (
                "lib/m.ex",
                "defmodule M do\n  defmodule A.C do\n    def z(y), do: y\n  end\n  def r(x), do: A.B.g(x)\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 1), []);
}

// The alias a `defmodule` in a `do` part binds stays out of the `else` part.
#[test]
fn an_elixir_nested_module_alias_stays_out_of_the_else_part() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/m_a_b.ex",
                "defmodule M.A.B do\n  def k(x), do: x\nend\n",
            ),
            (
                "lib/m.ex",
                "defmodule M do\n  def p(x) do\n    if x do\n      defmodule A.C do\n        def z(y), do: y\n      end\n    else\n      A.B.k(x)\n    end\n  end\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 1), []);
}

// `except:` drops only the arity it lists, so `two/2` stays imported past `except: [two: 1]`.
#[test]
fn an_elixir_import_except_drops_only_the_listed_arity() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/m_q.ex",
                "defmodule M.Q do\n  def two(x, y), do: x + y\n  def two(x), do: x\n  def spawn(f), do: f\n  def spawn(m, f, a), do: {m, f, a}\nend\n",
            ),
            (
                "lib/n.ex",
                "defmodule N do\n  import M.Q, except: [two: 1, spawn: 3]\n  def r(x), do: two(x, x) + spawn(fn -> x end)\nend\n",
            ),
        ],
    );
    let table = corpus_symbols(&files);
    let lines: Vec<usize> = resolve_linkage(&files, &table, &[])
        .references
        .iter()
        .filter(|r| r.file == 1)
        .flat_map(|r| r.candidates.iter().map(|&di| table.defs[di].line))
        .collect();
    assert_eq!(lines, [2, 4]);
}

// `alias __MODULE__.Inner, as: I` binds `I` to the module's own `Inner`.
#[test]
fn an_elixir_alias_of_a_module_path_takes_an_as_name() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/m_inner.ex",
                "defmodule M.Inner do\n  def f(x), do: x\nend\n",
            ),
            (
                "lib/m.ex",
                "defmodule M do\n  alias __MODULE__.Inner, as: I\n  def p(x), do: I.f(x)\nend\n",
            ),
        ],
    );
    assert_eq!(resolved_at(&files, 1), [(3, "I.f".to_owned())]);
}

// A call through `__MODULE__` names the module holding it, not a module named in full.
#[test]
fn an_elixir_call_through_module_reaches_the_enclosing_modules_child() {
    let files = digest_in(
        "elixir",
        &[
            (
                "lib/m_inner.ex",
                "defmodule M.Inner do\n  def f(x), do: x\nend\n",
            ),
            (
                "lib/inner.ex",
                "defmodule Inner do\n  def f(x), do: x\nend\n",
            ),
            (
                "lib/m.ex",
                "defmodule M do\n  def p(x), do: __MODULE__.Inner.f(x)\nend\n",
            ),
        ],
    );
    assert_eq!(reached_from(&files, 2, 2), [vec![0]]);
}

// An import quoted for `use` belongs to the module using it, not the file defining it.
#[test]
fn an_elixir_import_inside_a_quote_holds_not_in_its_own_file() {
    assert_eq!(
        resolved_in(
            "defmodule X do\n  defmacro __using__(_) do\n    quote do\n      import A.B\n    end\n  end\n  def p(x), do: f(x)\nend\n"
        ),
        []
    );
}

#[test]
fn an_elixir_defp_is_private_and_a_def_public() {
    let files = digest_in(
        "elixir",
        &[(
            "a.ex",
            "defmodule A do\n  def open(x), do: x\n  defp closed(x), do: x\n  defmacro shown(x), do: x\n  defmacrop hidden(x), do: x\n  defguard is_kept(x) when x > 0\n  defguardp is_held(x) when x > 0\nend\n",
        )],
    );
    assert_visibilities(
        &files,
        &[
            (0, "closed", Private),
            (0, "hidden", Private),
            (0, "is_held", Private),
            (0, "is_kept", Public),
            (0, "open", Public),
            (0, "shown", Public),
        ],
    );
}

#[test]
fn external_roots_come_from_the_query_and_the_julia_hook() {
    let files = digest(&[
        (
            "julia",
            "a.jl",
            "@GET function h(req)\n  1\nend\n@inline g() = 1\nfunction __init__()\nend\nplain() = 1\n",
        ),
        (
            "python",
            "a.py",
            "@app.route('/')\ndef index():\n    return 1\n\n@property\ndef p():\n    return 2\n",
        ),
    ]);
    let table = corpus_symbols(&files);
    let mut roots: Vec<_> = table
        .defs
        .iter()
        .filter(|d| d.external_root)
        .map(|d| d.name.as_str())
        .collect();
    roots.sort_unstable();
    assert_eq!(roots, ["__init__", "h", "index"]);
}

#[test]
fn a_method_carries_the_base_its_class_extends() {
    let files = digest(&[(
        "ruby",
        "a.rb",
        "class K < Base\n  def m\n  end\nend\nclass L\n  def n\n  end\nend\n",
    )]);
    let table = corpus_symbols(&files);
    let base = |name: &str| {
        table
            .defs
            .iter()
            .find(|d| d.name == name)
            .unwrap()
            .base
            .clone()
    };
    assert_eq!(base("m"), "Base");
    assert_eq!(base("n"), "");
}

#[test]
fn references_carry_every_candidate_a_name_reaches() {
    // Two spliced files both define `helper`; a call names both, since picking one would
    // need dispatch.
    let files = digest(&[
        (
            "julia",
            "mod.jl",
            "include(\"a.jl\")\ninclude(\"b.jl\")\ninclude(\"c.jl\")\n",
        ),
        ("julia", "a.jl", "helper(x::Int) = 1\n"),
        ("julia", "b.jl", "helper(x::String) = 2\n"),
        ("julia", "c.jl", "use() = helper(1)\n"),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table, &[]);
    let r = linkage
        .references
        .iter()
        .find(|r| r.file == 3 && r.reference.name == "helper")
        .unwrap();
    let owners: Vec<_> = r.candidates.iter().map(|&di| table.defs[di].file).collect();
    assert_eq!(owners, [1, 2]);
    assert!((r.share() - 0.5).abs() < f64::EPSILON);
}

#[test]
fn a_bare_name_never_reaches_a_method_in_another_file() {
    // The parameter `run` names no method, though `a.go` and `b.go` each declare one; the
    // selector in `c.go` reaches both.
    let files = digest(&[
        (
            "go",
            "p/a.go",
            "package p\n\ntype S struct{}\n\nfunc (s *S) run() int { return 1 }\n\n\
             func use(run func() int) int { return run() }\n",
        ),
        (
            "go",
            "p/b.go",
            "package p\n\ntype T struct{}\n\nfunc (t *T) run() int { return 2 }\n",
        ),
        (
            "go",
            "p/c.go",
            "package p\n\nfunc call(s *S) int { return s.run() }\n",
        ),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table, &[]);
    let files_reaching_run: Vec<_> = linkage
        .references
        .iter()
        .filter(|r| r.reference.name == "run")
        .map(|r| (r.file, r.candidates.len()))
        .collect();
    assert_eq!(files_reaching_run, [(2, 2)]);
}

#[test]
fn a_php_variable_never_reaches_a_class_in_another_file() {
    // `$Fmt` names a variable, not the class `App/Fmt.php` declares; the import and
    // `new Fmt` reach it.
    let files = digest(&[
        (
            "php",
            "App/Fmt.php",
            "<?php\nnamespace App;\nclass Fmt {}\n",
        ),
        (
            "php",
            "b.php",
            "<?php\nuse App\\Fmt;\nfunction keep($Fmt) { return $Fmt; }\n\
             function make() { return new Fmt(); }\n",
        ),
    ]);
    let table = corpus_symbols(&files);
    let linkage = resolve_linkage(&files, &table, &[]);
    let reaching_fmt: Vec<_> = linkage
        .references
        .iter()
        .filter(|r| r.reference.name == "Fmt")
        .map(|r| (r.file, r.reference.namespace))
        .collect();
    assert_eq!(
        reaching_fmt,
        [(1, Namespace::Values), (1, Namespace::Values)]
    );
}

#[test]
fn consumers_name_the_files_referencing_each_definition() {
    let files = digest(&[
        (
            "julia",
            "mod.jl",
            "include(\"f.jl\")\ninclude(\"x.jl\")\ninclude(\"y.jl\")\n",
        ),
        ("julia", "f.jl", "fa() = 1\nfb() = 2\n"),
        ("julia", "x.jl", "x1() = fa() + fb()\n"),
        ("julia", "y.jl", "y1() = fa()\n"),
    ]);
    let table = corpus_symbols(&files);
    let consumers = &resolve_linkage(&files, &table, &[]).consumers[1];
    let by_name: Vec<_> = consumers
        .iter()
        .map(|(&di, users)| {
            (
                table.defs[di].name.as_str(),
                users.iter().copied().collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(by_name, [("fa", vec![2, 3]), ("fb", vec![2])]);
}

#[test]
fn the_public_surface_of_a_splice_is_its_components_exports() {
    let files = digest(&[
        (
            "julia",
            "mod.jl",
            "module M\nexport fa\ninclude(\"f.jl\")\nend\n",
        ),
        ("julia", "f.jl", "fa() = 1\nfb() = 2\n"),
        ("typescript", "t.ts", "export function t() { return 1; }\n"),
        ("julia", "lone.jl", "z() = 1\n"),
    ]);
    let surface = resolve_linkage(&files, &corpus_symbols(&files), &[]).surface;
    let names = |i: usize| surface[i].iter().cloned().collect::<Vec<_>>();
    assert_eq!(names(0), ["fa"]);
    assert_eq!(names(1), ["fa"]);
    assert_eq!(names(2), ["t"]);
    assert!(surface[3].is_empty());
}

#[test]
fn resolved_targets_map_each_declared_statement_to_corpus_paths() {
    let files = digest(&[
        ("python", "pkg/a.py", "def helper():\n    return 1\n"),
        (
            "python",
            "pkg/b.py",
            "import os\nfrom .a import helper\nfrom missing import x\n",
        ),
    ]);
    let corpus = CorpusPaths::from_files(&files, &[]);
    let targets: Vec<_> = deadhead_core::resolved_targets(&files[1], &corpus)
        .into_iter()
        .map(|(i, line)| (corpus.path(i).to_owned(), line))
        .collect();
    assert_eq!(targets, [("pkg/a.py".to_owned(), 2)]);
}

#[test]
fn resolution_is_identical_at_any_thread_count() {
    let mut sources = Vec::new();
    let mut includes = String::new();
    for i in 0..24 {
        let next = (i + 1) % 24;
        sources.push((
            format!("f{i}.jl"),
            format!("a{i}(x) = b{next}(x)\nb{i}(x) = x\n"),
        ));
        writeln!(includes, "include(\"f{i}.jl\")").unwrap();
    }
    let mut spec: Vec<(&str, &str, &str)> = vec![("julia", "mod.jl", &includes)];
    spec.extend(
        sources
            .iter()
            .map(|(p, s)| ("julia", p.as_str(), s.as_str())),
    );
    let files = digest(&spec);
    let run = |threads| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let table = corpus_symbols(&files);
            let l = resolve_linkage(&files, &table, &[]);
            format!(
                "{:?}|{:?}|{:?}|{:?}",
                l.visible, l.references, l.consumers, l.surface
            )
        })
    };
    let one = run(1);
    for threads in [2, 4, 8] {
        assert_eq!(run(threads), one);
    }
}

/// Writes `configs` under a fresh directory and digests `sources` at their paths there, so
/// the corpus finds each file's nearest `tsconfig.json` on disk.
fn aliased(
    configs: &[(&str, &str)],
    sources: &[(&str, &str)],
) -> (tempfile::TempDir, Vec<FileDigest>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    for (rel, text) in configs {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let paths: Vec<String> = sources
        .iter()
        .map(|(rel, _)| root.join(rel).to_string_lossy().into_owned())
        .collect();
    let spec: Vec<(&str, &str, &str)> = sources
        .iter()
        .zip(&paths)
        .map(|((_, src), path)| ("typescript", path.as_str(), *src))
        .collect();
    (dir, digest(&spec))
}

const HELPER: &str = "export function helper(): number {\n  return 1;\n}\n";

/// Whether the file at `importer`, importing `helper` from `specifier`, sees the `helper`
/// that the file at `exporter` exports, under the tsconfig files `configs`.
fn alias_reaches_helper(
    configs: &[(&str, &str)],
    exporter: &str,
    importer: &str,
    specifier: &str,
) -> bool {
    let source = format!(
        "import {{ helper }} from '{specifier}';\nexport function f(): number {{\n  return helper();\n}}\n"
    );
    let (_dir, files) = aliased(configs, &[(exporter, HELPER), (importer, &source)]);
    visible_names(&files, 1).contains("helper")
}

#[test]
fn a_typescript_import_resolves_through_a_paths_alias() {
    let config = "{\n  // aliases\n  \"compilerOptions\": {\n    \"paths\": { \"@/*\": [\"./src/*\"] },\n  },\n}\n";
    assert!(alias_reaches_helper(
        &[("tsconfig.json", config)],
        "src/lib/a.ts",
        "src/app/b.ts",
        "@/lib/a",
    ));
}

#[test]
fn a_typescript_import_resolves_from_the_base_url() {
    let config = "{ \"compilerOptions\": { \"baseUrl\": \"src\" } }\n";
    assert!(alias_reaches_helper(
        &[("tsconfig.json", config)],
        "src/lib/a.ts",
        "src/app/b.ts",
        "lib/a",
    ));
}

// `paths` in an extended config resolve against the directory of the config that sets them.
#[test]
fn a_typescript_alias_from_an_extended_config_resolves() {
    let base =
        "{ \"compilerOptions\": { \"paths\": { \"~lib/*\": [\"./packages/app/src/lib/*\"] } } }\n";
    assert!(alias_reaches_helper(
        &[
            ("tsconfig.base.json", base),
            (
                "packages/app/tsconfig.json",
                "{ \"extends\": \"../../tsconfig.base.json\" }\n",
            ),
        ],
        "packages/app/src/lib/a.ts",
        "packages/app/src/b.ts",
        "~lib/a",
    ));
}

#[test]
fn a_bare_typescript_specifier_without_a_config_names_a_package() {
    assert!(!alias_reaches_helper(
        &[],
        "src/lib/a.ts",
        "src/b.ts",
        "lib/a"
    ));
}

// A C# file sees the types of the namespace it declares, of the namespaces enclosing it, of
// the global namespace, and of each namespace a `using` opens, its own or a `global using`
// in any file. A namespace names no directory, so a type is found wherever its file sits.
// A type's members and the types nested in it are reached through it, never by bare name.
// `Far` is left unread: a name no namespace reaches resolves anywhere in the corpus.
#[test]
fn a_csharp_file_sees_the_types_of_its_namespaces_and_its_usings() {
    let files = digest_in(
        "csharp",
        &[
            (
                "Lib/Shapes/Circle.cs",
                "namespace Acme.Shapes;\npublic class Circle { public void Draw() {} class Inner {} }\ninternal struct Hidden {}\n",
            ),
            ("Lib/Root.cs", "namespace Acme { interface IRoot {} }\n"),
            ("Lib/Global.cs", "enum Everywhere { A }\n"),
            (
                "Lib/Util/Tool.cs",
                "namespace Acme.Util { record Tool(int X); }\n",
            ),
            (
                "Lib/Other/Thing.cs",
                "namespace Acme.Other { class Thing {} }\n",
            ),
            ("Lib/Far.cs", "namespace Acme.Elsewhere { class Far {} }\n"),
            ("App/Globals.cs", "global using Acme.Other;\n"),
            (
                "App/Painter.cs",
                "using Acme.Util;\nnamespace Acme.Shapes.Draw;\nclass Painter {\n  object[] all = { Circle, Hidden, Everywhere, IRoot, Tool, Thing, Inner, Draw };\n}\n",
            ),
        ],
    );
    assert_eq!(
        visible_names(&files, 7),
        BTreeSet::from(
            ["Circle", "Everywhere", "Hidden", "IRoot", "Thing", "Tool"].map(str::to_owned)
        )
    );
}

// A namespace block nested in another adds its name to the enclosing one's.
#[test]
fn a_csharp_nested_namespace_block_joins_its_names() {
    let files = digest_in(
        "csharp",
        &[
            (
                "a.cs",
                "namespace A { namespace B.C { class Deep {} } class Shallow {} }\n",
            ),
            (
                "b.cs",
                "namespace A.B.C;\nclass User { Deep d; Shallow s; }\n",
            ),
            (
                "c.cs",
                "namespace B.C;\nclass Stranger { Deep d; Shallow s; }\n",
            ),
            ("d.cs", "namespace B.C { class Deep {} }\n"),
        ],
    );
    assert_eq!(homes(&files, 1, "Deep"), [0]);
    assert_eq!(homes(&files, 1, "Shallow"), [0]);
    assert_eq!(homes(&files, 2, "Deep"), [3]);
}

// The parts of a partial class share their members, private ones included, across files of
// one namespace.
#[test]
fn a_csharp_partial_class_sees_its_other_parts_members() {
    let files = digest_in(
        "csharp",
        &[
            (
                "a.cs",
                "namespace N;\npartial class P { private void Helper() {} }\n",
            ),
            (
                "b.cs",
                "namespace N;\npartial class P { void Run() { Helper(); } }\n",
            ),
            (
                "c.cs",
                "namespace M;\npartial class P { void Run() { Helper(); } }\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["Helper"], &[]);
    assert_sees(&files, 2, &[], &["Helper"]);
}

// A type or member without an access modifier takes its default: `internal` for a type in
// a namespace, `private` for a class or struct member and a nested type. An interface
// member, an explicit interface implementation and an `internal` or `protected` member are
// reached from outside the file, through a receiver deadhead does not type.
#[test]
fn a_csharp_declaration_is_private_unless_reached_from_outside() {
    let files = digest_in(
        "csharp",
        &[(
            "a.cs",
            "public class Open {\n  void closed() {}\n  private void hidden() {}\n  internal void shared() {}\n  protected void inherited() {}\n  public void open() {}\n  void IDisposable.Dispose() {}\n  class Nested {}\n}\nclass Closed {}\ninterface IShape { double Area(); }\n",
        )],
    );
    assert_visibilities(
        &files,
        &[
            (0, "Area", Public),
            (0, "Closed", Private),
            (0, "Dispose", Public),
            (0, "IShape", Private),
            (0, "Nested", Private),
            (0, "Open", Public),
            (0, "closed", Private),
            (0, "hidden", Private),
            (0, "inherited", Public),
            (0, "open", Public),
            (0, "shared", Public),
        ],
    );
}

// A project file can open a namespace in every file, `<Using Include="A.B" />`, which
// deadhead never reads. A type name no namespace rule reaches resolves to the same-named
// types anywhere in the corpus, and only for a name the file reads. A name a namespace rule
// reaches keeps to the types it reaches.
#[test]
fn a_csharp_type_name_no_namespace_reaches_resolves_across_the_corpus() {
    let files = digest_in(
        "csharp",
        &[
            (
                "Lib/Helper.cs",
                "namespace Lib.Utils;\nstatic class Helper {}\n",
            ),
            ("X/Dup.cs", "namespace X;\nclass Dup {}\n"),
            ("Y/Dup.cs", "namespace Y;\nclass Dup {}\n"),
            (
                "App/User.cs",
                "namespace Y;\nclass User { Dup d; void F() { Helper.Run(); } }\n",
            ),
            ("App/Other.cs", "namespace App;\nclass Other {}\n"),
        ],
    );
    assert_sees(&files, 4, &[], &["Helper"]);
    assert_eq!(homes(&files, 3, "Helper"), [0]);
    assert_eq!(homes(&files, 3, "Dup"), [2]);
}

// A file sees only the names it reads or declares, so a namespace many files share costs
// each of them its own names and not the namespace's.
#[test]
fn a_csharp_file_sees_only_the_names_it_reads_or_declares() {
    let files = digest_in(
        "csharp",
        &[
            (
                "a.cs",
                "namespace N;\nclass A {}\nclass B {}\npartial class P {}\n",
            ),
            ("b.cs", "namespace N;\npartial class P { B b; }\n"),
        ],
    );
    assert_eq!(
        visible_names(&files, 1),
        BTreeSet::from(["B", "P"].map(str::to_owned))
    );
}

// A C# type's reach counts the units of every file opening its namespace, whether or not
// the file reads it, so a type read from a few of many files stays a dependency and not a
// cross-cutting one. A member's reach counts the units of its type's other parts.
#[test]
fn a_csharp_definition_reaches_every_file_opening_its_namespace() {
    let files = digest_in(
        "csharp",
        &[
            (
                "a.cs",
                "namespace N;\nclass T {}\npartial class P { void Help() {} }\n",
            ),
            (
                "b.cs",
                "namespace N;\nclass U { void F() {} void G() {} }\n",
            ),
            ("c.cs", "namespace N;\nclass V { void H() { new T(); } }\n"),
            ("d.cs", "namespace N;\npartial class P { void K() {} }\n"),
            ("e.cs", "namespace M;\nclass W { void L() {} }\n"),
        ],
    );
    let table = corpus_symbols(&files);
    let reach = resolve_linkage(&files, &table, &[]).reach;
    let units = |f: usize| files[f].index().units().len();
    let def = |name: &str| table.defs.iter().position(|d| d.name == name).unwrap();
    assert_eq!(reach[def("T")], units(1) + units(2) + units(3));
    assert_eq!(reach[def("Help")], units(3));
}

// A Swift file sees every top-level declaration of its module, a function or a constant as
// well as a type, without an import. A SwiftPM target's module is its directory under
// `Sources` or `Tests`; `import` opens another's public declarations. A name no module it
// opens declares stays unresolved, with no corpus-wide fallback.
#[test]
fn a_swift_file_sees_its_modules_top_level_declarations() {
    let files = digest_in(
        "swift",
        &[
            (
                "Sources/Core/Shapes/Circle.swift",
                "struct Circle {}\nfunc area() -> Int { 0 }\nlet unit = 1\n",
            ),
            ("Sources/Core/Pi.swift", "let pi = 3.14\n"),
            (
                "Sources/Util/Tool.swift",
                "public struct Tool {}\nstruct Hidden {}\n",
            ),
            ("Sources/Far/Far.swift", "struct Far {}\n"),
            (
                "Sources/Core/User.swift",
                "import Util\nstruct User { let all: [Any] = [Circle(), area(), unit, pi, Tool(), Hidden(), Far()] }\n",
            ),
        ],
    );
    assert_eq!(
        visible_names(&files, 4),
        BTreeSet::from(["Circle", "Tool", "area", "pi", "unit"].map(str::to_owned))
    );
}

// An extension declares no type: it adds members to one, so it sees the members the type's
// other parts in its module declare, as a C# partial class does.
#[test]
fn a_swift_extension_sees_its_types_members_across_files() {
    let files = digest_in(
        "swift",
        &[
            (
                "Sources/App/Point.swift",
                "struct Point { func helper() -> Int { 1 } }\n",
            ),
            (
                "Sources/App/Point+Twice.swift",
                "extension Point { func twice() -> Int { helper() * 2 } }\n",
            ),
            (
                "Sources/App/Other.swift",
                "struct Other { func run() -> Int { helper() } }\n",
            ),
        ],
    );
    assert_sees(&files, 1, &["helper"], &[]);
    assert_sees(&files, 2, &[], &["helper"]);
}

// A type, function or constant without a modifier is `internal`, private to its module; a
// member is reached through a receiver deadhead does not type, so only `private` and
// `fileprivate` keep it in its file, as does a `private` extension around it. A member of a
// `private` type may satisfy the type's conformances, so it stays public. A protocol
// requirement is reached through the protocol.
#[test]
fn a_swift_declaration_is_private_unless_reached_from_outside() {
    let table = corpus_symbols(&digest_in(
        "swift",
        &[(
            "Sources/App/a.swift",
            "public struct Open {\n  func member() {}\n  private func hidden() {}\n  fileprivate func near() {}\n}\n\
             struct Closed {}\nfunc helper() {}\npublic func api() {}\nopen class Base {}\n\
             protocol Shape { func area() -> Double }\nprivate func local() {}\n\
             private extension Open {\n  func inner() {}\n}\nfileprivate struct Near {\n  func deep() {}\n}\n",
        )],
    ));
    let visibility = |name: &str| {
        table
            .defs
            .iter()
            .find(|d| d.name == name)
            .unwrap()
            .visibility
    };
    assert_eq!(visibility("Open"), Public);
    assert_eq!(visibility("member"), Public);
    assert_eq!(visibility("hidden"), File);
    assert_eq!(visibility("near"), File);
    assert_eq!(visibility("Closed"), Private);
    assert_eq!(visibility("helper"), Private);
    assert_eq!(visibility("api"), Public);
    assert_eq!(visibility("Base"), Public);
    assert_eq!(visibility("area"), Public);
    assert_eq!(visibility("local"), File);
    assert_eq!(visibility("inner"), File);
    assert_eq!(visibility("Near"), File);
    assert_eq!(visibility("deep"), Public);
}
