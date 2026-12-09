use crate::support::indexer;

use deadhead_core::{
    FileView, GrammarSource, builtin_rules, directive_example, is_suppressed, suppressions,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use indexer::Indexer;

#[test]
fn a_directive_reads_any_languages_comment() {
    let registry = Registry::new();
    let cases = [
        (
            "javascript",
            "// deadhead-ignore: parameter_count\nfunction f(a, b, c, d, e, f) {\n  return 1;\n}\n",
        ),
        (
            "c",
            "/* deadhead-ignore: parameter_count */\nint f(int a, int b) { return 1; }\n",
        ),
        (
            "ruby",
            "# deadhead-ignore: parameter_count\ndef f(a, b)\n  1\nend\n",
        ),
    ];
    for (lang, src) in cases {
        let (tree, index) = Indexer::new(registry.language(lang).unwrap()).index(src);
        let s = suppressions(
            &FileView::new(&tree, &index, src),
            "p",
            &builtin_rules(&LuaHost::default()).unwrap(),
            &[],
        );
        assert!(s.warnings.is_empty(), "{lang}");
        assert!(is_suppressed(&s.directives, 2, "parameter_count"), "{lang}");
        assert!(!is_suppressed(&s.directives, 2, "cyclomatic"), "{lang}");
    }
}

// The example a hook or `explain` shows an agent is written in the language's own line
// comment, so every bundled language must read it back as a directive, in each line-comment
// token it declares.
#[test]
fn every_languages_directive_example_is_a_directive() {
    let registry = Registry::new();
    for profile in registry.profiles() {
        let id = profile.id();
        assert!(profile.line_comment().is_some(), "{id:?}");
        for token in &profile.line_comments {
            let example = directive_example("parameter_count", Some(token));
            // A PHP file is markup until its opening tag, where the comment would be text.
            let prelude = if profile.name == "php" { "<?php\n" } else { "" };
            let src = format!("{prelude}{example}\n");
            let line = prelude.lines().count() + 2;
            let (tree, index) = Indexer::new(profile).index(&src);
            let s = suppressions(
                &FileView::new(&tree, &index, &src),
                "p",
                &builtin_rules(&LuaHost::default()).unwrap(),
                &[],
            );
            assert!(s.warnings.is_empty(), "{id:?}");
            assert!(
                is_suppressed(&s.directives, line, "parameter_count"),
                "{id:?}: {example}"
            );
        }
    }
}
