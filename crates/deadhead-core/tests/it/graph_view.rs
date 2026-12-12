//! The one parser every frontend reads a graph view name and granularity through.

use deadhead_core::{Granularity, GraphKind};

#[test]
fn each_view_name_parses_to_its_graph() {
    assert_eq!(
        GraphKind::from_view("coupling", None),
        Ok(GraphKind::Coupling)
    );
    assert_eq!(
        GraphKind::from_view("reachability", None),
        Ok(GraphKind::Reachability)
    );
    assert_eq!(GraphKind::from_view("clones", None), Ok(GraphKind::Clones));
    assert_eq!(
        GraphKind::from_view("change", Some("main".into())),
        Ok(GraphKind::Change {
            base: "main".into()
        })
    );
}

/// Asserts the view `name`, given no base, is refused with `message`.
fn assert_refused(name: &str, message: &str) {
    let e = GraphKind::from_view(name, None).unwrap_err();
    assert_eq!(e.to_string(), message, "{name}");
}

#[test]
fn the_change_view_without_a_base_is_refused() {
    assert_refused(
        "change",
        "the change view needs a `base` git ref to compare against",
    );
}

#[test]
fn an_unknown_view_names_the_choices() {
    assert_refused(
        "bogus",
        "unknown graph kind `bogus`: choose coupling, reachability, clones or change",
    );
}

#[test]
fn granularity_names_parse_and_an_unknown_one_names_the_choices() {
    assert_eq!(Granularity::from_name("file"), Ok(Granularity::File));
    assert_eq!(Granularity::from_name("unit"), Ok(Granularity::Unit));
    let e = Granularity::from_name("dir").unwrap_err();
    assert_eq!(
        e.to_string(),
        "unknown granularity `dir`: choose file or unit"
    );
}

#[test]
fn a_diagram_past_mermaids_default_limits_is_measured() {
    use deadhead_core::{RenderLoad, render_load};
    use std::fmt::Write as _;
    let small = "flowchart LR\n  f1[\"a.rs\"]\n  f2[\"b.rs\"]\n  f1 -->|2| f2\n";
    assert_eq!(render_load(small), None);

    let mut links = String::from("flowchart LR\n");
    for i in 0..501 {
        let next = i + 1;
        let _ = write!(
            links,
            "  c{i} --- c{next}\n  u{i} -.->|move| u{next}\n  class c{i} exact\n  \
             c{i}[\"f @ a.rs:{i} --- x\"]\n"
        );
    }
    assert_eq!(
        render_load(&links),
        Some(RenderLoad {
            chars: links.chars().count(),
            links: 1002
        })
    );

    let wide = format!("flowchart LR\n  f1[\"{}\"]\n", "×".repeat(50_000));
    assert_eq!(
        render_load(&wide),
        Some(RenderLoad {
            chars: wide.chars().count(),
            links: 0
        })
    );
    let (head, tail) = ("flowchart LR\n  f1[\"", "\"]\n");
    let edge = format!(
        "{head}{}{tail}",
        "x".repeat(50_000 - head.len() - tail.len())
    );
    assert_eq!(edge.chars().count(), 50_000);
    assert_eq!(render_load(&edge), None);
}
