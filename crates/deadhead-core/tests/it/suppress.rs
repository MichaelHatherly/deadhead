use crate::support;

use std::collections::BTreeSet;
use std::sync::Arc;

use deadhead_core::{
    ConceptName, Directive, DirectiveScope, Rule, RuleSet, SiteRule, builtin_rules, is_suppressed,
    line_of, site_rule, site_rule_note, suppressions,
};
use deadhead_lua::LuaHost;
use support::indexed::{Indexed, julia};

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|&n| n.to_owned()).collect()
}

fn parse(src: &str) -> (Vec<Directive>, usize) {
    parse_with(&julia(src), &builtin_rules(&LuaHost::default()).unwrap())
}

fn parse_with(i: &Indexed, rules: &RuleSet) -> (Vec<Directive>, usize) {
    let s = suppressions(&i.view(), "x.jl", rules, &[]);
    (s.directives, s.warnings.len())
}

/// The single directive `src` holds, asserting it parsed without a warning.
fn only(src: &str) -> Directive {
    let (mut dirs, warnings) = parse(src);
    assert_eq!(warnings, 0, "{src}");
    assert_eq!(dirs.len(), 1, "{src}");
    dirs.remove(0)
}

#[test]
fn is_suppressed_covers_the_line_and_the_one_below() {
    let line = |metrics| Directive {
        scope: DirectiveScope::Comment { first: 5, last: 5 },
        metrics,
    };
    let dirs = [line(None)];
    assert!(is_suppressed(&dirs, 5, "cyclomatic"));
    assert!(is_suppressed(&dirs, 6, "cyclomatic"), "directly below");
    assert!(!is_suppressed(&dirs, 4, "cyclomatic"));
    assert!(!is_suppressed(&dirs, 7, "cyclomatic"));

    let dirs = [line(Some(set(&["parameter_count"])))];
    assert!(is_suppressed(&dirs, 5, "parameter_count"));
    assert!(!is_suppressed(&dirs, 5, "cyclomatic"));

    // File scope covers every line and, when unscoped, every metric.
    let file = |metrics| Directive {
        scope: DirectiveScope::File,
        metrics,
    };
    let dirs = [file(None)];
    assert!(is_suppressed(&dirs, 1, "cyclomatic"));
    assert!(is_suppressed(&dirs, 999, "empty_catch"));
    let dirs = [file(Some(set(&["cyclomatic"])))];
    assert!(is_suppressed(&dirs, 10, "cyclomatic"));
    assert!(!is_suppressed(&dirs, 10, "parameter_count"));

    assert!(!is_suppressed(&[], 1, "cyclomatic"));

    // A multi-line comment covers every line it spans and the line below its last.
    let dirs = [Directive {
        scope: DirectiveScope::Comment { first: 3, last: 5 },
        metrics: None,
    }];
    assert!(!is_suppressed(&dirs, 2, "cyclomatic"));
    assert!(
        is_suppressed(&dirs, 3, "cyclomatic"),
        "code before the comment opens"
    );
    assert!(
        is_suppressed(&dirs, 6, "cyclomatic"),
        "directly below the comment"
    );
    assert!(!is_suppressed(&dirs, 7, "cyclomatic"));
}

#[test]
fn directives_parse_scope_and_metrics() {
    let d = only("# deadhead-ignore\nfunction f()\nend\n");
    assert_eq!(d.scope, DirectiveScope::Comment { first: 1, last: 1 });
    assert_eq!(d.metrics, None);

    let d = only("# deadhead-ignore: cyclomatic, parameter_count\nfunction f()\nend\n");
    assert_eq!(d.scope, DirectiveScope::Comment { first: 1, last: 1 });
    assert_eq!(d.metrics.unwrap(), set(&["cyclomatic", "parameter_count"]));

    let d = only("# deadhead-ignore-file\nfunction f()\nend\n");
    assert_eq!(d.scope, DirectiveScope::File);
    assert_eq!(d.metrics, None);

    let d = only("# deadhead-ignore-file: cyclomatic\nfunction f()\nend\n");
    assert_eq!(d.scope, DirectiveScope::File);
    assert_eq!(d.metrics.unwrap(), set(&["cyclomatic"]));

    // Case-insensitive, and a directive's line is its comment's.
    let d = only("x = 1\n# Deadhead-Ignore: cyclomatic\nfunction f()\nend\n");
    assert_eq!(d.scope, DirectiveScope::Comment { first: 2, last: 2 });

    assert_eq!(
        parse("# just a comment\nfunction f()\nend\n").0,
        [] as [deadhead_core::Directive; 0]
    );
}

#[test]
fn a_comment_about_the_directive_is_not_a_directive() {
    // A directive is what a comment says first, so prose naming the mechanism does not
    // suppress the code under it.
    let src = "# An inline `deadhead-ignore` naming an unknown metric warns\nfunction f()\nend\n";
    assert_eq!(parse(src).0, [] as [deadhead_core::Directive; 0]);

    // Prose first and directive second in one comment is rejected all the same.
    let src = "# only the suite reads this. deadhead-ignore: unused_local\nfunction f()\nend\n";
    assert_eq!(parse(src).0, [] as [deadhead_core::Directive; 0]);

    // Comment punctuation may precede it, so a block comment carries one as its first word.
    let d = only("#= deadhead-ignore: cyclomatic =#\nfunction f()\nend\n");
    assert_eq!(d.metrics.unwrap(), set(&["cyclomatic"]));
}

// A doc comment above a definition is where a directive naturally goes, and the definition
// sits under the comment's last line, whichever line the directive is on.
#[test]
fn a_block_comment_carries_a_directive_on_any_line() {
    let src = "#=\nNotes.\n  deadhead-ignore: cyclomatic\n=#\nfunction f()\nend\n";
    let d = only(src);
    assert_eq!(d.scope, DirectiveScope::Comment { first: 1, last: 4 });
    assert!(is_suppressed(std::slice::from_ref(&d), 5, "cyclomatic"));
    assert_eq!(d.metrics.unwrap(), set(&["cyclomatic"]));
}

#[test]
fn a_relational_metric_validates() {
    // The metric is emitted by a corpus pass, so its name must be in the validated set even
    // though no rule carries it.
    let d = only("# deadhead-ignore: reimplementation\nfunction f()\nend\n");
    assert_eq!(d.metrics.unwrap(), set(&["reimplementation"]));
}

#[test]
fn an_unknown_name_warns_and_is_dropped() {
    let i = julia("# deadhead-ignore: cyclomatc\nfunction f()\nend\n");
    let s = suppressions(
        &i.view(),
        "x.jl",
        &builtin_rules(&LuaHost::default()).unwrap(),
        &[],
    );
    assert_eq!(s.warnings.len(), 1);
    let w = &s.warnings[0];
    assert_eq!(
        (w.file.as_str(), w.line, w.token.as_str()),
        ("x.jl", 1, "cyclomatc")
    );
    assert!(w.to_string().contains("cyclomatc"), "{w}");
    // The directive stays, suppressing nothing.
    assert_eq!(s.directives.len(), 1);
    assert_eq!(s.directives[0].metrics, Some(set(&[])));
}

#[test]
fn a_reason_ends_the_metric_list() {
    // A reason after `--` is ignored, with no warning.
    let d = only("# deadhead-ignore: cyclomatic -- it is a dispatch table\nfunction f()\nend\n");
    assert_eq!(d.metrics.unwrap(), set(&["cyclomatic"]));

    // A recognised metric still applies when stray prose follows it; the prose warns.
    let (dirs, warnings) = parse("# deadhead-ignore: cyclomatic generated\nfunction f()\nend\n");
    assert_eq!(warnings, 1);
    assert!(dirs[0].metrics.as_ref().unwrap().contains("cyclomatic"));
}

#[test]
fn a_user_rule_is_nameable_in_a_directive() {
    struct BugMarker;
    impl Rule for BugMarker {
        fn name(&self) -> &'static str {
            "bug_marker"
        }
        fn kind(&self) -> deadhead_core::RuleKind {
            deadhead_core::RuleKind::Flag {
                severity: deadhead_core::Band::High,
            }
        }
        fn scope(&self) -> deadhead_core::UnitScope {
            deadhead_core::UnitScope::Any
        }
        fn measure(
            &self,
            _: &deadhead_core::RuleCx<'_>,
        ) -> Result<deadhead_core::Measure, deadhead_core::RuleError> {
            Ok(deadhead_core::Measure::Hits(Vec::new()))
        }
    }
    let i = julia("# deadhead-ignore: bug_marker\nfunction f()\nend\n");
    let mut rules = builtin_rules(&LuaHost::default()).unwrap();
    rules.push(Arc::new(BugMarker));
    let (dirs, warnings) = parse_with(&i, &rules);
    assert_eq!(warnings, 0);
    assert_eq!(dirs[0].metrics, Some(set(&["bug_marker"])));
    // Without the rule, the same name is unknown and warns.
    assert_eq!(
        parse_with(&i, &builtin_rules(&LuaHost::default()).unwrap()).1,
        1
    );
}

#[test]
fn line_of_is_one_based() {
    let i = julia("x = 1\n# note\n");
    let comment = i.index[ConceptName::Comment].nodes()[0];
    assert_eq!(line_of(&i.flat, comment), 2);
}

// A cycle is one structure whose listed sites move with edits elsewhere in it, so any one of
// them carries the directive; each copy of a clone is its own edit, so every one does; a
// per-file finding has one anchor, its first site.
#[test]
fn a_multi_site_finding_names_where_its_directive_goes() {
    assert_eq!(site_rule("dependency_cycle"), SiteRule::Any);
    assert_eq!(site_rule("reimplementation"), SiteRule::Any);
    assert_eq!(site_rule("hub"), SiteRule::First);
    assert_eq!(site_rule("duplicate"), SiteRule::Every);
    assert_eq!(site_rule("near_duplicate"), SiteRule::Every);
    assert_eq!(
        site_rule_note("dependency_cycle"),
        "a directive at any one of its sites accepts a dependency_cycle finding"
    );
    assert_eq!(
        site_rule_note("hub"),
        "a directive at its first site accepts a hub finding"
    );
}
