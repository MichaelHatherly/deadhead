//! A language's concept, scopes and imports queries compiled into one query, so a file's
//! tree is walked once for all three. A query cursor's walk costs about the same whatever
//! patterns it carries, so three walks cost close to three times one. Each match goes to the
//! reading of the query its pattern came from, in the order the walk yields it, which is the
//! order that query's own walk yields it in.

use std::ops::Range;

use tree_sitter::{
    CaptureQuantifier, Language, Query, QueryCursor, QueryError, QueryErrorKind, StreamingIterator,
};

use crate::bindings::{self, ScopeCaptures, ScopeCollector};
use crate::flat_tree::ParsedFile;
use crate::linkage::{self, LinkageCaptures, LinkageCollector};
use crate::predicates::{PredicateRegistry, TreePredicates, compile_query, compile_roles};
use crate::query_index::{
    ConceptQuery, ConceptTags, QueryIndexError, Slot, concept_role, unsupported_concept_predicate,
};

/// The concept query's patterns, then the scopes query's, then the imports query's, compiled
/// as one query. Each capture index reads the way the query its pattern came from reads it.
#[derive(Debug)]
pub(crate) struct FileQuery {
    query: Query,
    /// Per pattern of `query`, the query it came from.
    parts: Vec<Part>,
    has_scopes: bool,
    has_imports: bool,
    slots: Vec<Slot>,
    scope_roles: Vec<bindings::Role>,
    import_roles: Vec<linkage::Role>,
    predicates: TreePredicates,
}

/// The query a pattern of a [`FileQuery`] came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Concepts,
    Scopes,
    Imports,
}

/// What one walk of a [`FileQuery`] read off a file's tree: the concept tags, the scope
/// captures when the language has a scopes query, and the linkage, empty when it has no
/// imports query.
pub(crate) struct FileCaptures {
    pub(crate) concepts: ConceptTags,
    pub(crate) scopes: Option<ScopeCaptures>,
    pub(crate) linkage: LinkageCaptures,
}

impl FileQuery {
    /// The query texts `concepts`, `scopes` and `imports` compiled for `language` as one,
    /// each checked as it would be compiled alone. A query that is wrong on its own reports
    /// the error compiling it alone gives, positions counted in its own text.
    pub(crate) fn new(
        language: &Language,
        concepts: &str,
        scopes: Option<&str>,
        imports: Option<&str>,
    ) -> Result<Self, QueryIndexError> {
        Self::compile(language, concepts, scopes, imports).map_err(|combined| {
            ConceptQuery::new(language, concepts)
                .err()
                .or_else(|| part_error(language, scopes, bindings::Role::from_capture))
                .or_else(|| part_error(language, imports, linkage::Role::from_capture))
                .unwrap_or(combined)
        })
    }

    fn compile(
        language: &Language,
        concepts: &str,
        scopes: Option<&str>,
        imports: Option<&str>,
    ) -> Result<Self, QueryIndexError> {
        let (text, spans) = combined_text(concepts, scopes, imports);
        let (query, any_text) = compile_query(language, &text)?;
        let parts = (0..query.pattern_count())
            .map(|i| pattern_part(&query, &text, &spans, i))
            .collect::<Result<Vec<_>, _>>()?;
        let within =
            |part| -> Vec<usize> { (0..parts.len()).filter(|&i| parts[i] == part).collect() };
        if let Some(name) = unsupported_concept_predicate(&query, &any_text, within(Part::Concepts))
        {
            return Err(QueryIndexError::UnsupportedPredicate(name));
        }
        let predicates = TreePredicates::new(&query, &any_text, &PredicateRegistry::builtin())?;
        Ok(Self {
            slots: roles(&query, &within(Part::Concepts), concept_role, Slot::Helper)?,
            scope_roles: roles(
                &query,
                &within(Part::Scopes),
                bindings::Role::from_capture,
                bindings::Role::Helper,
            )?,
            import_roles: roles(
                &query,
                &within(Part::Imports),
                linkage::Role::from_capture,
                linkage::Role::Ignored,
            )?,
            has_scopes: scopes.is_some(),
            has_imports: imports.is_some(),
            parts,
            predicates,
            query,
        })
    }

    /// Walks `file` once and reads each match by the query its pattern came from.
    pub(crate) fn run(&self, file: ParsedFile<'_>) -> FileCaptures {
        let ParsedFile { tree, flat, source } = file;
        let mut concepts = ConceptTags::default();
        let mut scopes = ScopeCollector::default();
        let mut linkage = LinkageCollector::default();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&self.query, tree.root_node(), source.as_bytes());
        while let Some(m) = matches.next() {
            let part = self.parts[m.pattern_index];
            // A concept query holds only the text predicates tree-sitter evaluates itself.
            if part != Part::Concepts && !self.predicates.builtin_holds(m, flat, source) {
                continue;
            }
            let captures = m.captures();
            match part {
                Part::Concepts => concepts.add(captures, &self.slots, flat),
                Part::Scopes => scopes.add(captures, &self.scope_roles, flat, source),
                Part::Imports => linkage.add(captures, &self.import_roles, flat, source),
            }
        }
        let scopes = self
            .has_scopes
            .then(|| ScopeCaptures::gathered(scopes, &concepts.recoveries(flat), flat, source));
        FileCaptures {
            concepts,
            scopes,
            linkage: if self.has_imports {
                linkage.finish(flat, source)
            } else {
                LinkageCaptures::default()
            },
        }
    }
}

/// The error compiling the scopes or imports query `source` alone gives, read by `role`.
fn part_error<R>(
    language: &Language,
    source: Option<&str>,
    role: fn(&str) -> Option<R>,
) -> Option<QueryIndexError> {
    compile_roles(language, source?, role).err()
}

/// Per capture index of `query`, how one part reads it through `role`: an error for a name
/// one of the part's `patterns` captures and `role` does not read, and `foreign` for a name
/// none of them captures, which no match of the part carries.
fn roles<R: Copy>(
    query: &Query,
    patterns: &[usize],
    role: fn(&str) -> Option<R>,
    foreign: R,
) -> Result<Vec<R>, QueryIndexError> {
    let captured = |c: usize| {
        patterns
            .iter()
            .any(|&i| query.capture_quantifiers(i)[c] != CaptureQuantifier::Zero)
    };
    query
        .capture_names()
        .iter()
        .enumerate()
        .map(|(c, &name)| match role(name) {
            Some(r) => Ok(r),
            None if captured(c) => Err(QueryIndexError::UnknownCapture(name.to_owned())),
            None => Ok(foreign),
        })
        .collect()
}

/// The given query texts joined in part order, each followed by a newline, with the span of
/// the combined text each part fills.
fn combined_text(
    concepts: &str,
    scopes: Option<&str>,
    imports: Option<&str>,
) -> (String, Vec<(Part, Range<usize>)>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    for (part, source) in [
        (Part::Concepts, Some(concepts)),
        (Part::Scopes, scopes),
        (Part::Imports, imports),
    ] {
        if let Some(source) = source {
            spans.push((part, text.len()..text.len() + source.len()));
            text.push_str(source);
            text.push('\n');
        }
    }
    (text, spans)
}

/// The part pattern `i` of `query` belongs to, read off where it starts in `text`. A pattern
/// running on past its part's text is an error at its start.
fn pattern_part(
    query: &Query,
    text: &str,
    spans: &[(Part, Range<usize>)],
    i: usize,
) -> Result<Part, QueryIndexError> {
    // A pattern's end counts the blank lines and comments after it, which may sit in the
    // next query's text; anything else there means the pattern runs on into it.
    let start = query.start_byte_for_pattern(i);
    let (part, span) = spans
        .iter()
        .find(|(_, span)| span.contains(&start))
        .expect("every pattern starts in one of the texts it was compiled from");
    let end = query.end_byte_for_pattern(i);
    let overhang = text.get(span.end.min(end)..end).unwrap_or_default();
    let trivia = overhang
        .lines()
        .map(str::trim)
        .all(|l| l.is_empty() || l.starts_with(';'));
    if trivia {
        Ok(*part)
    } else {
        Err(crossing(text, start))
    }
}

/// A pattern starting at byte `offset` of `text` that runs on into the next query's text,
/// which leaves one of the two unbalanced alone.
fn crossing(text: &str, offset: usize) -> QueryIndexError {
    let before = &text[..offset];
    let row = before.matches('\n').count();
    QueryIndexError::Query(QueryError {
        row,
        column: offset - before.rfind('\n').map_or(0, |n| n + 1),
        offset,
        message: "a pattern runs on into the next query".to_owned(),
        kind: QueryErrorKind::Syntax,
    })
}

#[cfg(test)]
mod tests {
    use tree_sitter::{Language, Parser};

    use super::*;
    use crate::bindings::ScopesQuery;
    use crate::flat_tree::FlatTree;
    use crate::query_index::{ConceptQuery, QueryIndex};

    /// A language's three query texts and the fixture sources to run them over.
    struct Case {
        language: Language,
        concepts: &'static str,
        scopes: Option<&'static str>,
        imports: Option<&'static str>,
        sources: &'static [&'static str],
    }

    fn julia(scopes: bool, imports: bool) -> Case {
        Case {
            language: tree_sitter_julia::LANGUAGE.into(),
            concepts: include_str!("../../deadhead-grammars/queries/julia.scm"),
            scopes: scopes.then_some(include_str!(
                "../../deadhead-grammars/queries/julia.scopes.scm"
            )),
            imports: imports.then_some(include_str!(
                "../../deadhead-grammars/queries/julia.imports.scm"
            )),
            sources: &[
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/julia/clean.jl"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/julia/cohesion.jl"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/julia/complexity.jl"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/julia/flags.jl"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/julia/vocabulary.jl"),
                "module A\nusing B: c\nexport f\ninclude(\"x.jl\")\nf(x) = c(x)\nend\n",
            ],
        }
    }

    fn python() -> Case {
        Case {
            language: tree_sitter_python::LANGUAGE.into(),
            concepts: include_str!("../../deadhead-grammars/queries/python.scm"),
            scopes: Some(include_str!(
                "../../deadhead-grammars/queries/python.scopes.scm"
            )),
            imports: Some(include_str!(
                "../../deadhead-grammars/queries/python.imports.scm"
            )),
            sources: &[
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/python/clean.py"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/python/cohesion.py"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/python/complexity.py"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/python/envious.py"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/python/flags.py"),
                include_str!("../../deadhead-grammars/tests/fixtures/corpus/python/home.py"),
            ],
        }
    }

    // One walk of the combined query reads what each query reads walking the tree alone,
    // with or without the optional scopes and imports queries.
    #[test]
    fn one_walk_reads_what_each_query_reads_alone() {
        for case in [
            julia(true, true),
            julia(false, true),
            julia(true, false),
            python(),
        ] {
            assert_one_walk_reads_as_alone(&case);
        }
    }

    fn assert_one_walk_reads_as_alone(case: &Case) {
        let concepts = ConceptQuery::new(&case.language, case.concepts).unwrap();
        let scopes = case
            .scopes
            .map(|q| ScopesQuery::new(&case.language, q).unwrap());
        let file =
            FileQuery::new(&case.language, case.concepts, case.scopes, case.imports).unwrap();
        // The imports query walked with no other pattern beside it.
        let alone = FileQuery::new(&case.language, "", None, case.imports).unwrap();
        let mut parser = Parser::new();
        parser.set_language(&case.language).unwrap();
        for source in case.sources {
            let tree = parser.parse(source, None).unwrap();
            let flat = FlatTree::from_tree(&tree);
            let parsed = ParsedFile {
                tree: &tree,
                flat: &flat,
                source,
            };
            let read = file.run(parsed);
            for bind in [true, false] {
                let alone = if bind {
                    QueryIndex::build(parsed, &concepts, scopes.as_ref())
                } else {
                    QueryIndex::build_unbound(parsed, &concepts, scopes.as_ref())
                };
                let together = QueryIndex::from_captures(
                    parsed,
                    read.concepts.clone(),
                    read.scopes.clone(),
                    bind,
                );
                assert_eq!(together, alone);
            }
            assert_eq!(read.linkage, alone.run(parsed).linkage);
        }
    }

    // A query that is wrong on its own reports the error compiling it alone gives, with
    // positions in its own text, whichever of the three it is and wherever it breaks.
    #[test]
    fn a_wrong_query_reports_the_error_it_gives_alone() {
        let julia = julia(true, true);
        for (concepts, scopes, imports, alone) in wrong_queries(&julia) {
            let got = FileQuery::new(&julia.language, concepts, scopes, imports).unwrap_err();
            assert_eq!(got.to_string(), alone);
        }
    }

    /// Concepts, scopes and imports texts, and the error the wrong one gives compiled alone.
    type WrongQuery = (
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
        String,
    );

    /// `case`'s three query texts with one of them wrong, each beside its error alone.
    fn wrong_queries(case: &Case) -> [WrongQuery; 6] {
        let (language, concepts) = (&case.language, case.concepts);
        let (scopes, imports) = (case.scopes, case.imports);
        let scopes_alone = |q| compile_roles(language, q, bindings::Role::from_capture).map(|_| ());
        let imports_alone = |q| compile_roles(language, q, linkage::Role::from_capture).map(|_| ());
        let cases = [
            (
                "(identifier) @widget",
                scopes,
                imports,
                ConceptQuery::new(language, "(identifier) @widget").map(|_| ()),
            ),
            (
                "((identifier) @name (#nope? @name))",
                scopes,
                imports,
                ConceptQuery::new(language, "((identifier) @name (#nope? @name))").map(|_| ()),
            ),
            (
                concepts,
                Some("\n\n  (identifier"),
                imports,
                scopes_alone("\n\n  (identifier"),
            ),
            (
                concepts,
                Some("(identifier) @widget"),
                imports,
                scopes_alone("(identifier) @widget"),
            ),
            (
                concepts,
                scopes,
                Some("((identifier) @import (#nope? @import))"),
                imports_alone("((identifier) @import (#nope? @import))"),
            ),
            // One pattern opened in the scopes text and closed in the imports text.
            (
                concepts,
                Some("((identifier) @scope"),
                Some(")"),
                scopes_alone("((identifier) @scope"),
            ),
        ];
        cases.map(|(concepts, scopes, imports, alone)| {
            (concepts, scopes, imports, alone.unwrap_err().to_string())
        })
    }
}
