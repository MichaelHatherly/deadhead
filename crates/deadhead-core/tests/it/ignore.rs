use deadhead_core::IgnoreSet;

fn set(patterns: &[&str]) -> IgnoreSet {
    IgnoreSet::new(patterns).unwrap()
}

/// Asserts whether `pattern` ignores each `(path, is_dir, ignored)` case.
fn assert_matches(pattern: &str, cases: &[(&str, bool, bool)]) {
    let pats = set(&[pattern]);
    for &(path, is_dir, ignored) in cases {
        assert_eq!(
            pats.is_ignored(path, is_dir),
            ignored,
            "{pattern} on {path} (dir: {is_dir})"
        );
    }
}

#[test]
fn a_leading_slash_anchors_to_root() {
    assert_matches(
        "/root.jl",
        &[("root.jl", false, true), ("a/root.jl", false, false)],
    );
}

#[test]
fn a_middle_slash_anchors_to_root() {
    assert_matches(
        "vendor/x.jl",
        &[
            ("vendor/x.jl", false, true),
            ("a/vendor/x.jl", false, false),
        ],
    );
}

#[test]
fn a_bare_name_matches_at_any_depth() {
    assert_matches("build", &[("build", true, true), ("a/b/build", true, true)]);
}

#[test]
fn an_unanchored_glob_matches_at_any_depth() {
    assert_matches(
        "*.generated.jl",
        &[
            ("x.generated.jl", false, true),
            ("a/b/x.generated.jl", false, true),
        ],
    );
}

#[test]
fn a_trailing_slash_matches_directories_only() {
    assert_matches(
        "vendor/",
        &[("vendor", true, true), ("vendor", false, false)],
    );
}

#[test]
fn a_star_stops_at_a_separator() {
    assert_matches(
        "gen/*.jl",
        &[("gen/a.jl", false, true), ("gen/sub/a.jl", false, false)],
    );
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
    assert_matches(
        "**/gen/a.jl",
        &[("gen/a.jl", false, true), ("x/y/gen/a.jl", false, true)],
    );
}

#[test]
fn a_trailing_double_star_matches_everything_inside() {
    assert_matches(
        "gen/**",
        &[
            ("gen/a.jl", false, true),
            ("gen/sub/a.jl", false, true),
            ("gen", true, false),
        ],
    );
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
