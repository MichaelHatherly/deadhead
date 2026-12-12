//! A parsed and indexed source for the Julia and Python fixtures, the setup the rule,
//! baseline, suppression and finding tests share.

#![allow(dead_code, reason = "each test binary uses a different part")]

use std::fmt::Write as _;
use std::sync::LazyLock;

use super::queries as Q;
use deadhead_core::{FileView, FlatTree, ParsedFile, QueryIndex};

pub const JULIA_QUERY: &str = include_str!("../../../../deadhead-grammars/queries/julia.scm");
pub const JULIA_SCOPES: &str =
    include_str!("../../../../deadhead-grammars/queries/julia.scopes.scm");
pub const PYTHON_QUERY: &str = include_str!("../../../../deadhead-grammars/queries/python.scm");
pub const PYTHON_SCOPES: &str =
    include_str!("../../../../deadhead-grammars/queries/python.scopes.scm");

pub struct Indexed {
    pub language: &'static str,
    pub flat: FlatTree,
    pub index: QueryIndex,
    pub source: String,
}

impl Indexed {
    pub fn view(&self) -> FileView<'_> {
        FileView::new(&self.flat, &self.index, &self.source)
    }
}

/// A language and the queries a source is indexed with.
struct Grammar<'q> {
    name: &'static str,
    language: tree_sitter::Language,
    query: &'q str,
    scopes: Option<&'q str>,
}

impl Grammar<'_> {
    fn index(&self, source: &str) -> Indexed {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&self.language).unwrap();
        let tree = parser.parse(source, None).unwrap();
        let flat = FlatTree::from_tree(&tree);
        let query = Q::concept(&self.language, self.query);
        let scopes = self.scopes.map(|s| Q::scopes(&self.language, s));
        let index = QueryIndex::build(
            ParsedFile {
                tree: &tree,
                flat: &flat,
                source,
            },
            query,
            scopes,
        );
        Indexed {
            language: self.name,
            flat,
            index,
            source: source.to_owned(),
        }
    }
}

/// `source` parsed in `language` and indexed with `query`, with no scopes query.
pub fn index(
    name: &'static str,
    language: &tree_sitter::Language,
    query: &str,
    source: &str,
) -> Indexed {
    let grammar = Grammar {
        name,
        language: language.clone(),
        query,
        scopes: None,
    };
    grammar.index(source)
}

static JULIA: LazyLock<Grammar<'static>> = LazyLock::new(|| Grammar {
    name: "julia",
    language: tree_sitter_julia::LANGUAGE.into(),
    query: JULIA_QUERY,
    scopes: Some(JULIA_SCOPES),
});

static PYTHON: LazyLock<Grammar<'static>> = LazyLock::new(|| Grammar {
    name: "python",
    language: tree_sitter_python::LANGUAGE.into(),
    query: PYTHON_QUERY,
    scopes: Some(PYTHON_SCOPES),
});

/// `source` indexed with the bundled Julia queries.
pub fn julia(source: &str) -> Indexed {
    JULIA.index(source)
}

/// `source` indexed with the bundled Python queries.
pub fn python(source: &str) -> Indexed {
    PYTHON.index(source)
}

/// Julia source for `n` small functions of one to three parameters, each holding one
/// decision per parameter, so a scan holds enough per-unit readings to rank, spread out
/// rather than tied at one value. Pads of one size copy one shape, so each accepts the
/// `duplicate` finding a whole scan would otherwise report.
pub fn padding(n: usize) -> String {
    (1..=n).fold(String::new(), |mut out, i| {
        let params = &["x", "y", "z"][..=i % 3];
        let body = params
            .iter()
            .enumerate()
            .rev()
            .fold("1".to_owned(), |e, (j, p)| {
                format!("({p} > {} ? {e} : {j})", i + j)
            });
        let _ = writeln!(
            out,
            "# deadhead-ignore: duplicate\npad{i}({}) = {body}",
            params.join(", ")
        );
        out
    })
}
