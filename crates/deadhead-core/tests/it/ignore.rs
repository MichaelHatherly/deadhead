use deadhead_core::IgnoreSet;

fn set(patterns: &[&str]) -> IgnoreSet {
    IgnoreSet::new(patterns).unwrap()
}

#[test]
fn a_leading_slash_anchors_to_root() {
    let pats = set(&["/root.jl"]);
    assert!(pats.is_ignored("root.jl", false));
    assert!(!pats.is_ignored("a/root.jl", false));
}

#[test]
fn a_middle_slash_anchors_to_root() {
    let pats = set(&["vendor/x.jl"]);
    assert!(pats.is_ignored("vendor/x.jl", false));
    assert!(!pats.is_ignored("a/vendor/x.jl", false));
}

#[test]
fn a_bare_name_matches_at_any_depth() {
    let pats = set(&["build"]);
    assert!(pats.is_ignored("build", true));
    assert!(pats.is_ignored("a/b/build", true));
}

#[test]
fn an_unanchored_glob_matches_at_any_depth() {
    let pats = set(&["*.generated.jl"]);
    assert!(pats.is_ignored("x.generated.jl", false));
    assert!(pats.is_ignored("a/b/x.generated.jl", false));
}

#[test]
fn a_trailing_slash_matches_directories_only() {
    let pats = set(&["vendor/"]);
    assert!(pats.is_ignored("vendor", true));
    assert!(!pats.is_ignored("vendor", false));
}

#[test]
fn a_star_stops_at_a_separator() {
    let pats = set(&["gen/*.jl"]);
    assert!(pats.is_ignored("gen/a.jl", false));
    assert!(!pats.is_ignored("gen/sub/a.jl", false));
}

#[test]
fn a_question_mark_matches_one_non_separator_char() {
    let pats = set(&["v?.jl"]);
    assert!(pats.is_ignored("va.jl", false));
    assert!(!pats.is_ignored("vab.jl", false));
    assert!(!set(&["a?b"]).is_ignored("a/b", false));
}

#[test]
fn a_leading_double_star_spans_directories() {
    let pats = set(&["**/gen/a.jl"]);
    assert!(pats.is_ignored("gen/a.jl", false));
    assert!(pats.is_ignored("x/y/gen/a.jl", false));
}

#[test]
fn a_trailing_double_star_matches_everything_inside() {
    let pats = set(&["gen/**"]);
    assert!(pats.is_ignored("gen/a.jl", false));
    assert!(pats.is_ignored("gen/sub/a.jl", false));
    assert!(!pats.is_ignored("gen", true));
}

#[test]
fn negation_re_includes_and_the_last_match_wins() {
    let pats = set(&["*.jl", "!keep.jl"]);
    assert!(pats.is_ignored("a.jl", false));
    assert!(!pats.is_ignored("keep.jl", false));
}

#[test]
fn blank_patterns_are_dropped() {
    let pats = set(&["", "!", "/"]);
    assert!(pats.is_empty());
    assert!(!pats.is_ignored("a.jl", false));
}

#[test]
fn a_backslash_path_matches_as_slashes() {
    assert!(set(&["vendor/x.jl"]).is_ignored("vendor\\x.jl", false));
}

#[test]
fn braces_are_literal_and_brackets_a_class_as_gitignore_reads_them() {
    let braces = set(&["{a,b}.jl"]);
    assert!(braces.is_ignored("{a,b}.jl", false));
    assert!(!braces.is_ignored("a.jl", false));
    let class = set(&["[ab].jl"]);
    assert!(class.is_ignored("b.jl", false));
    assert!(!class.is_ignored("c.jl", false));
}
