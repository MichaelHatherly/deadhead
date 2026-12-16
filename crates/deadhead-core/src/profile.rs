//! What a language is to deadhead: a grammar, the queries that map its node types onto
//! concepts, and the file extensions it claims. A [`GrammarSource`] supplies them.

use std::borrow::Cow;
use std::path::Path;

/// One language deadhead can analyse. `query` is the node-identification query whose
/// captures name concepts; `scopes` drives lexical binding and `imports` the cross-file
/// linkage, each absent for a language that has none. A bundled profile borrows its
/// queries; one a config registers owns the text it read. `line_comments` are the tokens
/// that open a line comment, `//` or `#`, or both in PHP; the first is the one a suggested
/// `deadhead-ignore` directive is written in. `block_comment` is the pair that opens and closes
/// a block comment, `/*` and `*/`. Together they say which of a file's opening lines are
/// comments, where a generated marker is read.
///
/// A `dialect` names a variant of one language its extensions select, TSX beside TypeScript
/// or JSX beside JavaScript: its files report under the language's name, so they share its
/// baseline, clone pools and linkage, while each dialect compiles its queries apart, against
/// its own grammar where it has one. [`Self::id`] is the
/// identity a scan compiles once per.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LanguageProfile {
    pub name: Cow<'static, str>,
    pub extensions: Vec<Cow<'static, str>>,
    pub language: tree_sitter::Language,
    pub query: Cow<'static, str>,
    pub scopes: Option<Cow<'static, str>>,
    pub imports: Option<Cow<'static, str>>,
    pub dialect: Option<Cow<'static, str>>,
    pub line_comments: Vec<Cow<'static, str>>,
    pub block_comment: Option<(Cow<'static, str>, Cow<'static, str>)>,
    /// A line a file may open with that is no code, PHP's `<?php`, read past like a `#!`.
    pub file_opener: Option<Cow<'static, str>>,
}

impl LanguageProfile {
    /// A profile with no scopes or imports query; add them with [`Self::with_scopes`] and
    /// [`Self::with_imports`]. `extensions` are lowercase and carry no leading dot.
    pub fn new(
        name: impl Into<Cow<'static, str>>,
        extensions: &[&'static str],
        language: tree_sitter::Language,
        query: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            name: name.into(),
            extensions: extensions.iter().map(|&e| Cow::Borrowed(e)).collect(),
            language,
            query: query.into(),
            scopes: None,
            imports: None,
            dialect: None,
            line_comments: Vec::new(),
            block_comment: None,
            file_opener: None,
        }
    }

    /// The language name and dialect, distinct for every grammar a registry ships.
    pub fn id(&self) -> (&str, Option<&str>) {
        (&self.name, self.dialect.as_deref())
    }

    #[must_use]
    pub fn with_scopes(mut self, scopes: impl Into<Cow<'static, str>>) -> Self {
        self.scopes = Some(scopes.into());
        self
    }

    #[must_use]
    pub fn with_dialect(mut self, dialect: impl Into<Cow<'static, str>>) -> Self {
        self.dialect = Some(dialect.into());
        self
    }

    /// The token that opens a line comment, the first one declared, which a suggested
    /// directive is written in.
    pub fn line_comment(&self) -> Option<&str> {
        self.line_comments.first().map(AsRef::as_ref)
    }

    /// Adds a token that opens a line comment. The first one added is the one a suggested
    /// directive is written in.
    #[must_use]
    pub fn with_line_comment(mut self, token: impl Into<Cow<'static, str>>) -> Self {
        self.line_comments.push(token.into());
        self
    }

    #[must_use]
    pub fn with_block_comment(
        mut self,
        open: impl Into<Cow<'static, str>>,
        close: impl Into<Cow<'static, str>>,
    ) -> Self {
        self.block_comment = Some((open.into(), close.into()));
        self
    }

    /// C's comment syntax, `//` and `/* */`, which most of the bundled languages share.
    #[must_use]
    pub fn with_c_comments(self) -> Self {
        self.with_line_comment("//").with_block_comment("/*", "*/")
    }

    #[must_use]
    pub fn with_file_opener(mut self, opener: impl Into<Cow<'static, str>>) -> Self {
        self.file_opener = Some(opener.into());
        self
    }

    #[must_use]
    pub fn with_imports(mut self, imports: impl Into<Cow<'static, str>>) -> Self {
        self.imports = Some(imports.into());
        self
    }
}

/// Where a scan finds its languages: by name, or by the file a path names.
pub trait GrammarSource {
    fn language(&self, name: &str) -> Option<&LanguageProfile>;
    /// The profile of the dialect named `name`.
    fn dialect(&self, name: &str) -> Option<&LanguageProfile>;
    fn for_path(&self, path: &Path) -> Option<&LanguageProfile>;

    /// Why a file no language claims is skipped with a warning rather than silently, for
    /// an extension deadhead recognises but no grammar it ships can parse.
    fn unparseable_reason(&self, _path: &Path) -> Option<&str> {
        None
    }
}

/// A grammar source with registered languages laid over another, as a config's
/// `[languages]` tables lay theirs over the bundled ones. A registered language replaces a
/// base one of the same name, keeping the extensions the base one claims, and claims its
/// own extensions over any base language's. The base is never changed, so one scan's
/// registrations cannot leak into the next.
#[derive(Debug)]
pub struct Profiles<'a, G: ?Sized> {
    base: &'a G,
    overlay: Vec<LanguageProfile>,
}

impl<'a, G: GrammarSource + ?Sized> Profiles<'a, G> {
    pub fn new(base: &'a G, overlay: Vec<LanguageProfile>) -> Self {
        Self { base, overlay }
    }

    fn registered(&self, name: &str) -> Option<&LanguageProfile> {
        self.overlay.iter().find(|p| p.name == name)
    }

    fn claiming(&self, ext: &str) -> Option<&LanguageProfile> {
        self.overlay
            .iter()
            .find(|p| p.extensions.iter().any(|e| *e == ext))
    }
}

impl<G: GrammarSource + ?Sized> GrammarSource for Profiles<'_, G> {
    fn language(&self, name: &str) -> Option<&LanguageProfile> {
        self.registered(name).or_else(|| self.base.language(name))
    }

    /// A base dialect that still reads a file: one whose language no registered language
    /// replaces, with an extension no registered language claims.
    fn dialect(&self, name: &str) -> Option<&LanguageProfile> {
        self.base.dialect(name).filter(|p| {
            self.registered(&p.name).is_none()
                && p.extensions.iter().any(|e| self.claiming(e).is_none())
        })
    }

    fn for_path(&self, path: &Path) -> Option<&LanguageProfile> {
        if let Some(ext) = path_extension(path)
            && let Some(p) = self.claiming(&ext)
        {
            return Some(p);
        }
        let base = self.base.for_path(path)?;
        self.registered(&base.name).or(Some(base))
    }

    fn unparseable_reason(&self, path: &Path) -> Option<&str> {
        if self.for_path(path).is_some() {
            return None;
        }
        self.base.unparseable_reason(path)
    }
}

/// A path's extension as an extension table keys it: lowercase, without the dot. A
/// leading-dot name such as `.bashrc` has none.
pub fn path_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_extension_is_lowercase_without_the_dot() {
        assert_eq!(
            path_extension(Path::new("a/b/Main.CPP")).as_deref(),
            Some("cpp")
        );
        assert_eq!(
            path_extension(Path::new("archive.tar.gz")).as_deref(),
            Some("gz")
        );
        assert_eq!(path_extension(Path::new(".bashrc")), None);
        assert_eq!(path_extension(Path::new("Makefile")), None);
    }

    #[test]
    fn profile_builder_sets_the_optional_queries() {
        let julia = tree_sitter::Language::new(tree_sitter_julia::LANGUAGE);
        let p = LanguageProfile::new("julia", &["jl"], julia, "(identifier) @x")
            .with_scopes("(identifier) @y");
        assert_eq!(p.scopes.as_deref(), Some("(identifier) @y"));
        assert_eq!(p.imports, None);
        let mut parser = tree_sitter::Parser::new();
        assert!(parser.set_language(&p.language).is_ok());
    }
}
