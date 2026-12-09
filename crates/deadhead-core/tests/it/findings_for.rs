use crate::support;

use std::fmt::Write as _;
use std::sync::Arc;

use deadhead_core::{
    Band, ConceptName, DEFAULT_CUT, Finding, FindingKind, Findings, Measure, Rule, RuleCx,
    RuleKind, RuleSet, Scan, UnitScope, builtin_rules, findings_for, measure_file, suppressions,
};
use deadhead_lua::LuaHost;
use support::indexed::{Indexed, julia, padding, python};
use support::pipeline::{analyze, analyze_one};

/// A user flag rule: every comment holding `BUG`.
struct BugMarker;

impl Rule for BugMarker {
    fn name(&self) -> &'static str {
        "bug_marker"
    }

    fn kind(&self) -> RuleKind {
        RuleKind::Flag {
            severity: Band::Warn,
        }
    }

    fn scope(&self) -> UnitScope {
        UnitScope::Any
    }

    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, deadhead_core::RuleError> {
        let view = cx.view();
        Ok(Measure::Hits(
            view.index[ConceptName::Comment]
                .nodes()
                .iter()
                .copied()
                .filter(|&n| view.flat.text(n, view.source).contains("BUG"))
                .collect(),
        ))
    }
}

fn of<'f>(findings: &'f [Finding], metric: &str) -> Vec<&'f Finding> {
    findings.iter().filter(|f| f.metric == metric).collect()
}

fn active(findings: Vec<Finding>) -> Findings {
    Findings::new(findings, Vec::new()).active()
}

fn guards(name: &str, n: usize) -> String {
    let mut src = format!("function {name}({name}0)\n");
    for i in 1..=n {
        writeln!(src, "    if {name}0 > {i}\n        return {i}\n    end").unwrap();
    }
    src + "    return 0\nend\n"
}

#[test]
fn an_absolute_finding_carries_its_band_and_rank() {
    let i = julia("function f(a, b, c, d, e, f)\n    1\nend\n");
    let pad = julia(&padding(20));
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let findings = analyze(&[("c.jl", &i), ("pad.jl", &pad)], &rules, DEFAULT_CUT);
    let hits: Vec<_> = of(&findings, "parameter_count")
        .into_iter()
        .filter(|f| f.locations[0].unit == "f")
        .collect();
    assert_eq!(hits.len(), 1);
    let hit = hits[0];
    assert_eq!(hit.value, Some(6));
    assert_eq!(hit.absolute, Band::Warn);
    assert_eq!(hit.percentile, Some(1.0));
    assert_eq!(hit.kind, FindingKind::Scalar);
    assert_eq!(hit.locations[0].unit, "f");
    assert_eq!(hit.locations[0].line, 1);
    assert_eq!(hit.locations[0].file, "c.jl");
}

#[test]
fn a_relative_finding_fires_on_its_rank_alone() {
    let i = julia(&guards("g", 3));
    let pad = julia(&padding(20));
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let findings = analyze(&[("g.jl", &i), ("pad.jl", &pad)], &rules, DEFAULT_CUT);
    let hits: Vec<_> = of(&findings, "cyclomatic")
        .into_iter()
        .filter(|f| f.locations[0].unit == "g")
        .collect();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].value, Some(4));
    assert_eq!(hits[0].absolute, Band::Ok);
    assert_eq!(hits[0].percentile, Some(1.0));
}

#[test]
fn without_a_baseline_only_the_band_fires() {
    let i = julia("function g(x)\n    if x > 0\n        1\n    end\nend\n");
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let measures = measure_file(&i.view(), &rules).unwrap();
    let findings = findings_for(&Scan {
        file: "g.jl",
        language: i.language,
        view: i.view(),
        rules: &rules,
        measures: &measures,
        ranking: None,
        within: None,
        directives: &[],
    });
    assert_eq!(
        of(&findings, "cyclomatic"),
        [] as [&deadhead_core::Finding; 0]
    );
}

#[test]
fn flags_fire_on_presence() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let fires = |src: &str, metric: &str| {
        let findings = analyze_one("t.jl", &julia(src), &rules);
        of(&findings, metric).iter().any(|f| {
            f.kind == FindingKind::Flag
                && f.absolute == Band::High
                && f.value.is_none()
                && f.percentile.is_none()
        })
    };
    assert!(fires(
        "function f()\n    try\n        g()\n    catch\n    end\nend\n",
        "empty_catch"
    ));
    assert!(fires(
        "function f()\n    # TODO: finish\n    1\nend\n",
        "stub_marker"
    ));
    assert!(fires("function g()\nend\n", "empty_body"));
}

#[test]
fn a_flag_on_a_function_is_labelled_with_its_name() {
    let findings = analyze_one(
        "e.jl",
        &julia("x = 1\nfunction g()\nend\n"),
        &builtin_rules(&LuaHost::default()).unwrap(),
    );
    let hit = of(&findings, "empty_body")[0];
    assert_eq!(
        (hit.locations[0].line, hit.locations[0].unit.as_str()),
        (2, "g")
    );
    let findings = analyze_one(
        "s.jl",
        &julia("function f()\n    # TODO: finish\n    1\nend\n"),
        &builtin_rules(&LuaHost::default()).unwrap(),
    );
    assert_eq!(of(&findings, "stub_marker")[0].locations[0].unit, "");
}

// A hit that is a binding's name, a parameter or a local, names it and says where on the
// line it starts, so a reader with several parameters on one line knows which one.
#[test]
fn a_flag_on_a_binding_name_is_labelled_with_it() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let findings = analyze_one(
        "u.jl",
        &julia("function f(x, label)\n    unused = 2\n    return x\nend\n"),
        &rules,
    );
    let param = &of(&findings, "unused_parameter")[0].locations[0];
    assert_eq!(
        (
            param.line,
            param.column,
            param.unit.as_str(),
            param.label.as_str()
        ),
        (1, 15, "", "label")
    );
    let local = &of(&findings, "unused_local")[0].locations[0];
    assert_eq!(
        (local.line, local.column, local.label.as_str()),
        (2, 5, "unused")
    );
    let catch = analyze_one(
        "c.jl",
        &julia("function f()\n    try\n        g()\n    catch\n    end\nend\n"),
        &rules,
    );
    let site = &of(&catch, "empty_catch")[0].locations[0];
    assert_eq!(
        (site.column, site.label.as_str()),
        (5, ""),
        "no name to give"
    );
}

// A flag says which function it sits in and what it is about, so a reader of one line of
// text, an agent's diagnostic, can act on it: the caught variable a handler drops, and the
// callable holding a parameter. The unit stays empty, since it is the finding's identity.
#[test]
fn a_flag_names_the_callable_holding_it_and_a_handler_its_variable() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let source = "function f(x, label)\n    try\n        g()\n    catch err\n    end\n    \
                  return x\nend\n";
    let findings = analyze_one("c.jl", &julia(source), &rules);
    let catch = &of(&findings, "empty_catch")[0].locations[0];
    assert_eq!(
        (
            catch.unit.as_str(),
            catch.within.as_str(),
            catch.label.as_str()
        ),
        ("", "f", "err")
    );
    let param = &of(&findings, "unused_parameter")[0].locations[0];
    assert_eq!(
        (param.within.as_str(), param.label.as_str()),
        ("f", "label")
    );
    let python = analyze_one(
        "c.py",
        &python("def f():\n    try:\n        g()\n    except ValueError as e:\n        pass\n"),
        &rules,
    );
    let catch = &of(&python, "empty_catch")[0].locations[0];
    assert_eq!((catch.within.as_str(), catch.label.as_str()), ("f", "e"));
}

#[test]
fn a_user_rule_fires_at_its_own_severity() {
    let i = julia("function f()\n    # BUG: broken\n    return 1\nend\n");
    assert_eq!(
        of(
            &analyze_one("p.jl", &i, &builtin_rules(&LuaHost::default()).unwrap()),
            "bug_marker"
        ),
        [] as [&deadhead_core::Finding; 0]
    );
    let mut rules = builtin_rules(&LuaHost::default()).unwrap();
    rules.push(Arc::new(BugMarker));
    let findings = analyze_one("p.jl", &i, &rules);
    let hits = of(&findings, "bug_marker");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].absolute, Band::Warn);
    assert_eq!(hits[0].locations[0].line, 2);
}

#[test]
fn a_user_rule_is_suppressible() {
    let i = julia(
        "function f()\n    # deadhead-ignore: bug_marker\n    # BUG: broken\n    return 1\nend\n",
    );
    let mut rules = builtin_rules(&LuaHost::default()).unwrap();
    rules.push(Arc::new(BugMarker));
    let findings = analyze_one("p.jl", &i, &rules);
    assert!(of(&findings, "bug_marker").iter().any(|f| f.suppressed));
    assert!(active(findings).iter().all(|f| f.metric != "bug_marker"));
}

#[test]
fn a_directive_suppresses_only_its_metric() {
    let i = julia("# deadhead-ignore: parameter_count\nfunction f(a, b, c, d, e, f)\n    1\nend\n");
    let findings = analyze_one("p.jl", &i, &builtin_rules(&LuaHost::default()).unwrap());
    assert_eq!(findings.iter().filter(|f| f.suppressed).count(), 1);
    let pc = of(&findings, "parameter_count");
    assert_eq!(pc.len(), 1);
    assert!(pc[0].suppressed);
    let active = active(findings);
    assert!(active.iter().all(|f| f.metric != "parameter_count"));
    assert!(!active.is_empty(), "other findings on the function survive");
}

#[test]
fn a_same_line_directive_suppresses_a_flag() {
    let i = julia(
        "function f()\n    try\n        g()\n    catch  # deadhead-ignore: empty_catch\n    end\nend\n",
    );
    let findings = analyze_one("c.jl", &i, &builtin_rules(&LuaHost::default()).unwrap());
    assert!(of(&findings, "empty_catch").iter().any(|f| f.suppressed));
    assert!(active(findings).iter().all(|f| f.metric != "empty_catch"));
}

#[test]
fn a_file_directive_empties_active() {
    let i = julia("# deadhead-ignore-file\nfunction f(a, b, c, d, e, f)\n    1\nend\n");
    let findings = analyze_one("f.jl", &i, &builtin_rules(&LuaHost::default()).unwrap());
    assert_ne!(findings, [] as [deadhead_core::Finding; 0]);
    assert!(active(findings).is_empty());
}

#[test]
fn unused_bindings_are_suppressible() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let cases = [
        (
            "# deadhead-ignore: unused_parameter\nfunction f(x, y)\n    return x\nend\n",
            "unused_parameter",
        ),
        (
            "function f()\n    x = g()  # deadhead-ignore: unused_local\n    return 1\nend\n",
            "unused_local",
        ),
    ];
    for (src, metric) in cases {
        let findings = analyze_one("p.jl", &julia(src), &rules);
        assert!(of(&findings, metric).iter().any(|f| f.suppressed), "{src}");
        assert!(active(findings).iter().all(|f| f.metric != metric), "{src}");
    }
}

#[test]
fn suppression_reads_a_python_comment() {
    let i = python("# deadhead-ignore: parameter_count\ndef f(a, b, c, d, e, f):\n    return 1\n");
    let findings = analyze_one("p.py", &i, &builtin_rules(&LuaHost::default()).unwrap());
    assert!(of(&findings, "parameter_count")[0].suppressed);
}

#[test]
fn a_sparse_metric_reports_on_its_band_alone() {
    // Twenty functions with no boolean operators, one with a single `&&`. The single `&&`
    // would sit above the cut, but the rank is withheld on a corpus of almost all zeros.
    let mut sources: Vec<(String, Indexed)> = (1..=20)
        .map(|k| {
            (
                format!("f{k}.jl"),
                julia(&format!("function f{k}(x)\n    return x\nend\n")),
            )
        })
        .collect();
    sources.push((
        "g.jl".into(),
        julia("function g(x)\n    return x > 1 && x < 9\nend\n"),
    ));
    let files: Vec<(&str, &Indexed)> = sources.iter().map(|(p, i)| (p.as_str(), i)).collect();
    let findings = analyze(&files, &builtin_rules(&LuaHost::default()).unwrap(), 0.95);
    assert_eq!(
        of(&findings, "boolean_complexity"),
        [] as [&deadhead_core::Finding; 0]
    );
}

#[test]
fn a_dense_metric_still_ranks() {
    let mut sources: Vec<(String, Indexed)> = (1..=20)
        .map(|k| {
            (
                format!("f{k}.jl"),
                julia(&guards(&format!("f{k}"), k % 4 + 1)),
            )
        })
        .collect();
    sources.push(("big.jl".into(), julia(&guards("big", 9))));
    let files: Vec<(&str, &Indexed)> = sources.iter().map(|(p, i)| (p.as_str(), i)).collect();
    let findings = analyze(&files, &builtin_rules(&LuaHost::default()).unwrap(), 0.95);
    let hit: Vec<_> = of(&findings, "cyclomatic")
        .into_iter()
        .filter(|f| f.locations[0].unit == "big")
        .collect();
    assert_eq!(hit.len(), 1);
    assert!(hit[0].percentile.unwrap() >= 0.95);
    // Below the high band, so this finding exists only because the rank survived the guard.
    assert_ne!(hit[0].absolute, Band::High);
}

#[test]
fn a_diff_scope_reports_only_touched_units_and_lines() {
    let src = "function f(a, b, c, d, e, f)\n    1\nend\nfunction g()\nend\n";
    let i = julia(src);
    let rules: RuleSet = builtin_rules(&LuaHost::default()).unwrap();
    let measures = measure_file(&i.view(), &rules).unwrap();
    let directives = suppressions(&i.view(), "d.jl", &rules, &[]).directives;
    let scan = |within: &[std::ops::RangeInclusive<usize>]| {
        findings_for(&Scan {
            file: "d.jl",
            language: i.language,
            view: i.view(),
            rules: &rules,
            measures: &measures,
            ranking: None,
            within: Some(within),
            directives: &directives,
        })
    };
    let metrics = |fs: Vec<Finding>| fs.into_iter().map(|f| f.metric).collect::<Vec<_>>();
    assert_eq!(metrics(scan(&[2..=2])), ["parameter_count"]);
    assert_eq!(metrics(scan(&[4..=4])), ["empty_body"]);
    // A unit overlapping the change is reported, but a flag only on a changed line.
    assert_eq!(metrics(scan(&[5..=9])), Vec::<String>::new());
    assert_eq!(scan(&[]), [] as [deadhead_core::Finding; 0]);
}
