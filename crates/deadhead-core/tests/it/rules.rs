use crate::support;

use std::sync::Arc;

use deadhead_core::{
    BUILTIN_RULES, Band, ConceptName, FindingKind, Measure, NodeId, OPTIONAL_RULES,
    RELATIONAL_METRICS, Rule, RuleCx, RuleError, RuleKind, UnitScope, applies, builtin_rules,
    cyclomatic, fan_out, measure_file, metric_names, rules_of_kind,
};
use deadhead_lua::LuaHost;
use support::indexed::julia;

/// A user flag rule: every comment holding `BUG`.
struct BugMarker;

impl Rule for BugMarker {
    fn name(&self) -> &'static str {
        "bug_marker"
    }

    fn kind(&self) -> RuleKind {
        RuleKind::Flag {
            severity: Band::High,
        }
    }

    fn scope(&self) -> UnitScope {
        UnitScope::Any
    }

    fn measure(&self, cx: &RuleCx<'_>) -> Result<Measure, RuleError> {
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

/// A scalar rule that measures one value whatever the file holds, so its length is wrong
/// for any file without exactly one unit.
struct OneValue;

impl Rule for OneValue {
    fn name(&self) -> &'static str {
        "one_value"
    }

    fn kind(&self) -> RuleKind {
        RuleKind::Scalar { band: (1, 2) }
    }

    fn scope(&self) -> UnitScope {
        UnitScope::Any
    }

    fn measure(&self, _: &RuleCx<'_>) -> Result<Measure, RuleError> {
        Ok(Measure::Units(vec![0]))
    }
}

#[test]
fn builtin_rules_keep_report_order_and_bands() {
    let names: Vec<&str> = BUILTIN_RULES.iter().map(Rule::name).collect();
    assert_eq!(
        names,
        [
            "cyclomatic",
            "cognitive_complexity",
            "function_length",
            "nesting_depth",
            "parameter_count",
            "boolean_complexity",
            "identical_operands",
            "duplicate_branches",
            "empty_body",
            "empty_catch",
            "stub_marker",
            "return_in_finally",
            "unused_parameter",
            "unused_local",
            "broad_catch",
        ]
    );
    let band = |name: &str| {
        let rule = BUILTIN_RULES
            .iter()
            .chain(&OPTIONAL_RULES)
            .find(|r| r.name() == name)
            .unwrap();
        match rule.kind() {
            RuleKind::Scalar { band } => band,
            RuleKind::Flag { .. } => panic!("{name} is a flag"),
        }
    };
    assert_eq!(band("cyclomatic"), (11, 21));
    assert_eq!(band("cognitive_complexity"), (15, 25));
    assert_eq!(band("function_length"), (50, 100));
    assert_eq!(band("nesting_depth"), (4, 6));
    assert_eq!(band("parameter_count"), (5, 8));
    assert_eq!(band("boolean_complexity"), (4, 6));
    assert_eq!(band("return_count"), (4, 8));
    assert_eq!(band("npath"), (200, 1000));
    assert_eq!(band("local_count"), (10, 15));
    assert_eq!(band("fan_out"), (12, 20));
}

#[test]
fn optional_rules_keep_report_order() {
    let names: Vec<&str> = OPTIONAL_RULES.iter().map(Rule::name).collect();
    assert_eq!(
        names,
        [
            "return_count",
            "trivial_wrapper",
            "unreachable_after_jump",
            "npath",
            "local_count",
            "shadowed_variable",
            "fan_out",
        ]
    );
}

#[test]
fn every_builtin_flag_is_high_and_definition_rules_are_callable() {
    for rule in BUILTIN_RULES.iter().chain(&OPTIONAL_RULES) {
        if let RuleKind::Flag { severity } = rule.kind() {
            assert_eq!(severity, Band::High, "{}", rule.name());
        }
        let callable = matches!(
            rule.name(),
            "function_length" | "parameter_count" | "return_count" | "local_count"
        );
        let expected = if callable {
            UnitScope::Callable
        } else {
            UnitScope::Any
        };
        assert_eq!(rule.scope(), expected, "{}", rule.name());
    }
}

#[test]
fn rules_of_kind_keeps_order() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let scalars: Vec<&str> = rules_of_kind(&rules, FindingKind::Scalar)
        .map(|r| r.name())
        .collect();
    assert_eq!(scalars[0], "cyclomatic");
    let flags = rules_of_kind(&rules, FindingKind::Flag).count();
    assert!(flags > 0);
    assert_eq!(scalars.len() + flags, rules.len());
}

#[test]
fn a_callable_rule_does_not_apply_to_top_level_code() {
    let src = "function f(x)\n    x\nend\na = 1\nb = 2\n";
    let i = julia(src);
    let view = i.view();
    let units = view.units();
    assert_eq!(units.len(), 2);
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let length = rules
        .iter()
        .find(|r| r.name() == "function_length")
        .unwrap();
    let cyc = rules.iter().find(|r| r.name() == "cyclomatic").unwrap();
    assert!(applies(length.as_ref(), &view, &units[0]));
    assert!(!applies(length.as_ref(), &view, &units[1]));
    assert!(applies(cyc.as_ref(), &view, &units[1]));
}

#[test]
fn metric_names_are_the_active_rules_and_the_relational_metrics() {
    let rules = builtin_rules(&LuaHost::default()).unwrap();
    let names = metric_names(&rules);
    assert!(names.contains(&"cyclomatic"));
    assert!(names.contains(&"reimplementation"));
    assert!(names.contains(&"divisible_package"));
    assert!(!names.contains(&"npath"), "an inactive optional rule");
    assert_eq!(names.len(), rules.len() + RELATIONAL_METRICS.len());
}

#[test]
fn measuring_a_file_reads_each_scalar_per_unit() {
    let src = "function f(x)\n    if x > 0\n        a(x)\n    end\nend\nfunction g(y)\n    b(y)\n    c(y)\nend\n";
    let i = julia(src);
    let view = i.view();
    let rules: Vec<Arc<dyn Rule>> = BUILTIN_RULES
        .iter()
        .chain(&OPTIONAL_RULES)
        .map(|r| r.resolve(Some(LuaHost::builtin())).unwrap())
        .collect();
    let measures = measure_file(&view, &rules).unwrap();
    let at = |name: &str| {
        let k = rules.iter().position(|r| r.name() == name).unwrap();
        match &measures[k] {
            Measure::Units(values) => values.clone(),
            Measure::Hits(_) => panic!("{name} is a flag"),
        }
    };
    let expected: Vec<usize> = view.units().iter().map(|u| cyclomatic(&view, u)).collect();
    assert_eq!(at("cyclomatic"), expected);
    // The per-file context computes callees once and agrees with the per-unit metric.
    let expected: Vec<usize> = view.units().iter().map(|u| fan_out(&view, u)).collect();
    assert_eq!(at("fan_out"), expected);
    assert_eq!(at("fan_out"), [1, 2]);
}

#[test]
fn a_user_rule_measures_like_a_builtin_flag() {
    let i = julia("function f()\n    # BUG: broken\n    return 1\nend\n");
    let view = i.view();
    let mut rules = builtin_rules(&LuaHost::default()).unwrap();
    rules.push(Arc::new(BugMarker));
    let measures = measure_file(&view, &rules).unwrap();
    let Measure::Hits(hits) = &measures[rules.len() - 1] else {
        panic!("a flag measures hits");
    };
    let hits: Vec<NodeId> = hits.clone();
    assert_eq!(hits.len(), 1);
    assert!(metric_names(&rules).contains(&"bug_marker"));
}

#[test]
fn a_scalar_rule_measuring_the_wrong_unit_count_errors() {
    let i = julia("a = 1\nfunction f()\n    1\nend\n");
    let rules: Vec<Arc<dyn Rule>> = vec![Arc::new(OneValue)];
    let err = measure_file(&i.view(), &rules).unwrap_err();
    assert!(matches!(err, RuleError::Shape { .. }), "{err}");
}
