//! The mermaid change view over throwaway git repositories: the graph at a base ref against
//! the graph at the working tree. Ports the git items of Dendro.jl's `test/mermaid.jl`.

use crate::support;

use std::fs;
use std::path::Path;

use deadhead_core::{
    AnalyzeRequest, Config, ConfigChoice, Focus, Granularity, GraphKind, GraphRequest, mermaid,
};
use deadhead_git::GitRepository;
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use support::repo::{commit_all, gitrepo};

fn change(src: &Path, granularity: Granularity) -> String {
    let repo = GitRepository::discover(src).unwrap();
    let request = GraphRequest {
        scan: AnalyzeRequest {
            config: ConfigChoice::Given(Config::default()),
            repository: Some(&repo),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![src.to_owned()])
            }
        },
        kind: GraphKind::Change {
            base: "HEAD".to_owned(),
        },
        granularity,
        focus: Focus::Auto,
        context: 1,
    };
    mermaid(&request, &Registry::new()).unwrap()
}

fn arrows(out: &str) -> Vec<&str> {
    out.lines()
        .filter(|l| l.contains("==>") || l.contains("-.->"))
        .collect()
}

/// The change view at `granularity` of a repository whose `src` held the `base` files,
/// committed, and then took the working-tree `edit`.
fn change_after(
    base: &[(&str, &str)],
    edit: impl FnOnce(&Path),
    granularity: Granularity,
) -> String {
    let (_dir, root, src) = gitrepo();
    for (name, text) in base {
        fs::write(src.join(name), text).unwrap();
    }
    commit_all(&root, "base");
    edit(&src);
    change(&src, granularity)
}

#[test]
fn change_view_reports_a_reference_that_crossed_a_new_file_boundary() {
    let base = [
        ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
        ("a.jl", "export entry\nentry() = 1\n"),
        ("b.jl", "export shared\nshared() = 1\n"),
    ];
    let out = change_after(
        &base,
        |src| {
            // `entry` now reaches into `b.jl`, which is one new file-graph edge.
            fs::write(src.join("a.jl"), "export entry\nentry() = shared()\n").unwrap();
        },
        Granularity::File,
    );
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(out.contains("==>"), "{out}");
    assert!(out.contains("new: shared"), "{out}");
    assert!(out.contains("a.jl"), "{out}");
    assert!(out.contains("b.jl"), "{out}");
}

#[test]
fn change_view_draws_nothing_when_the_corpus_is_untouched() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("mod.jl"), "include(\"a.jl\")\ninclude(\"b.jl\")\n").unwrap();
    fs::write(src.join("a.jl"), "export entry\nentry() = shared()\n").unwrap();
    fs::write(src.join("b.jl"), "export shared\nshared() = 1\n").unwrap();
    commit_all(&root, "base");

    let out = change(&src, Granularity::File);
    assert!(out.starts_with("flowchart LR"), "{out}");
    assert!(arrows(&out).is_empty(), "{out}");
}

#[test]
fn unit_change_view_reports_a_call_added_inside_one_file() {
    let base = [
        ("mod.jl", "include(\"a.jl\")\ninclude(\"b.jl\")\n"),
        ("a.jl", "export run\nrun() = 1\nhelper() = 2\n"),
        ("b.jl", "export other\nother() = 3\n"),
    ];
    let out = change_after(
        &base,
        |src| {
            // `run` now calls `helper`, a binding edge wholly inside `a.jl` that the file
            // graph cannot see.
            fs::write(
                src.join("a.jl"),
                "export run\nrun() = helper()\nhelper() = 2\n",
            )
            .unwrap();
        },
        Granularity::Unit,
    );
    assert!(out.contains("a.jl"), "{out}");
    assert!(out.contains("==>"), "{out}");
    assert!(out.contains("helper"), "{out}");
    // `b.jl` never moved, so it is not drawn at all.
    assert!(!out.contains("b.jl"), "{out}");
}

#[test]
fn unit_change_view_draws_only_the_pair_the_edit_touched() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("mod.jl"), "include(\"a.jl\")\n").unwrap();
    let body = |three: &str| {
        format!(
            "export run\nhelper() = 2\none() = helper()\ntwo() = helper()\n{three}run() = one() \
             + two() + three()\n"
        )
    };
    fs::write(src.join("a.jl"), body("three() = helper()\n")).unwrap();
    commit_all(&root, "base");
    // `three` calls `helper` a second time and nothing else moves. Every other unit is
    // byte-identical across the two revisions, so the diagram has one edge to report.
    fs::write(src.join("a.jl"), body("three() = helper() + helper()\n")).unwrap();

    let out = change(&src, Granularity::Unit);
    let moved = arrows(&out);
    assert_eq!(moved.len(), 1, "{out}");
    assert!(moved[0].contains("|+1|"), "{out}");
    assert!(moved[0].contains("three"), "{out}");
    assert!(moved[0].contains("helper"), "{out}");
}

#[test]
fn unit_change_view_reads_a_rename_as_one_node() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("mod.jl"), "include(\"a.jl\")\n").unwrap();
    fs::write(
        src.join("a.jl"),
        "export run\nrun() = old() + util()\nold() = util() + 7\nutil() = 1\n",
    )
    .unwrap();
    commit_all(&root, "base");
    // `old` is renamed `fresh`, body untouched, and `run` now names `util` once more.
    fs::write(
        src.join("a.jl"),
        "export run\nrun() = fresh() + util() + util()\nfresh() = util() + 7\nutil() = 1\n",
    )
    .unwrap();

    let out = change(&src, Granularity::Unit);
    let moved = arrows(&out);
    assert_eq!(moved.len(), 1, "{out}");
    // Without the rename, `run -> old` would read as gone and `run -> fresh` as new.
    assert!(moved[0].contains("|+1|"), "{out}");
    assert!(moved[0].contains("util"), "{out}");
}

/// Asserts the change view at `granularity` draws no arrow when a repository holding `m.jl`
/// and `b.jl` renames `b.jl` to `c.jl` and rewrites `m.jl` as `renamed_m`.
fn assert_renaming_b_draws_nothing(m: &str, b: &str, renamed_m: &str, granularity: Granularity) {
    let out = change_after(
        &[("m.jl", m), ("b.jl", b)],
        |src| {
            fs::rename(src.join("b.jl"), src.join("c.jl")).unwrap();
            fs::write(src.join("m.jl"), renamed_m).unwrap();
        },
        granularity,
    );
    assert!(arrows(&out).is_empty(), "{out}");
}

#[test]
fn change_view_draws_nothing_for_a_renamed_file_whose_references_held() {
    assert_renaming_b_draws_nothing(
        "include(\"b.jl\")\nrun() = helper() + other()\n",
        "helper() = 1\nother() = 2\n",
        "include(\"c.jl\")\nrun() = helper() + other()\n",
        Granularity::File,
    );
}

#[test]
fn change_view_labels_a_renamed_file_with_its_old_name() {
    let (_dir, root, src) = gitrepo();
    fs::write(src.join("m.jl"), "include(\"b.jl\")\nrun() = helper()\n").unwrap();
    fs::write(src.join("b.jl"), "helper() = 1\nother() = 2\n").unwrap();
    commit_all(&root, "base");
    fs::rename(src.join("b.jl"), src.join("c.jl")).unwrap();
    // The rename keeps `helper`, and `run` now names `other` too.
    fs::write(
        src.join("m.jl"),
        "include(\"c.jl\")\nrun() = helper() + other()\n",
    )
    .unwrap();

    let out = change(&src, Granularity::File);
    let moved = arrows(&out);
    assert_eq!(moved.len(), 1, "{out}");
    assert!(moved[0].contains("|+1 other|"), "{out}");
    assert!(out.contains("c.jl (was b.jl)"), "{out}");
}

#[test]
fn unit_change_view_draws_nothing_for_a_renamed_file_whose_references_held() {
    assert_renaming_b_draws_nothing(
        "include(\"b.jl\")\n",
        "helper() = other()\nother() = 2\n",
        "include(\"c.jl\")\n",
        Granularity::Unit,
    );
}
