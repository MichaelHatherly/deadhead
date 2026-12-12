//! The files a walk leaves out before parsing: generated and vendored source, which nobody in
//! the repository writes by hand and whose findings are noise, and any file past a byte
//! limit, where the outliers in size and memory live. A file counts as generated when a
//! `.gitattributes` the walk reads marks it `linguist-generated`, or when a comment in its
//! first lines carries a generator's marker, and as vendored when a `.gitattributes` marks it
//! `linguist-vendored`. Every file left out is listed with its reason, never dropped silently. `gitattributes`
//! reads the attributes; this module reads a file's head and size.

use std::borrow::Cow;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::digest_cache::DigestCache;
use crate::profile::LanguageProfile;

/// The byte limit a file is read under unless the config sets `max_file_bytes`.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 5_000_000;

/// How many leading lines are searched for a generated marker, as rustfmt searches for
/// `@generated`.
pub const MARKER_LINES: usize = 5;

/// The most bytes read from a file's head to find those lines.
const MARKER_BYTES: u64 = 4096;

/// What a walk reads: whether generated, vendored and git-ignored files are scanned, and
/// the size past which a file is left out whatever marks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SourceLimits {
    pub scan_generated: bool,
    pub scan_vendored: bool,
    pub scan_gitignored: bool,
    pub max_file_bytes: u64,
}

impl Default for SourceLimits {
    fn default() -> Self {
        Self {
            scan_generated: false,
            scan_vendored: false,
            scan_gitignored: false,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }
}

/// Why a walk left a file out.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum SkipReason {
    /// The `.gitattributes` at `attributes` marks the file `linguist-generated`.
    LinguistGenerated { attributes: PathBuf },
    /// The `.gitattributes` at `attributes` marks the file `linguist-vendored`.
    LinguistVendored { attributes: PathBuf },
    /// A comment on `line`, counted from 1, carries a generator's marker.
    GeneratedMarker { line: usize },
    /// The file holds `bytes`, more than `limit`.
    TooLarge { bytes: u64, limit: u64 },
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LinguistGenerated { attributes } => write!(
                f,
                "generated, marked `linguist-generated` in {}",
                attributes.display()
            ),
            Self::LinguistVendored { attributes } => write!(
                f,
                "vendored, marked `linguist-vendored` in {}",
                attributes.display()
            ),
            Self::GeneratedMarker { line } => write!(f, "generated, marked on line {line}"),
            Self::TooLarge { bytes, limit } => {
                write!(
                    f,
                    "{bytes} bytes, over the {limit}-byte `max_file_bytes` limit"
                )
            }
        }
    }
}

impl SkipReason {
    /// The `.gitattributes` that marks the file, when an attribute is the reason.
    pub fn attributes_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            Self::LinguistGenerated { attributes } | Self::LinguistVendored { attributes } => {
                Some(attributes)
            }
            Self::GeneratedMarker { .. } | Self::TooLarge { .. } => None,
        }
    }
}

/// A file a walk left out, and why.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SkippedFile {
    pub path: PathBuf,
    #[serde(flatten)]
    pub reason: SkipReason,
}

/// Why `path` is left out under `limits` by what it holds: a generated marker in its first
/// lines, read as comments by `syntax`, else its size. `None` reads it, as does a file that
/// cannot be opened, so the read that follows reports the error. `cache` holds the marker
/// verdict by the file's metadata.
pub(crate) fn screen(
    path: &Path,
    syntax: CommentSyntax<'_>,
    limits: &SourceLimits,
    cache: Option<&DigestCache>,
) -> Option<SkipReason> {
    let meta = fs::metadata(path).ok();
    if !limits.scan_generated
        && let Some(line) = cached_marker(path, syntax, meta.as_ref(), cache)
    {
        return Some(SkipReason::GeneratedMarker { line });
    }
    let bytes = meta?.len();
    (bytes > limits.max_file_bytes).then_some(SkipReason::TooLarge {
        bytes,
        limit: limits.max_file_bytes,
    })
}

/// How a language writes a comment: the tokens opening a line comment and the pair around a
/// block comment, as its profile declares them, and the line a file may open with that is no
/// code.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CommentSyntax<'a> {
    pub(crate) line: &'a [Cow<'static, str>],
    pub(crate) block: Option<(&'a str, &'a str)>,
    pub(crate) opener: Option<&'a str>,
}

impl<'a> CommentSyntax<'a> {
    /// The comment syntax `profile` declares, or none for a file no language claims.
    pub(crate) fn of(profile: Option<&'a LanguageProfile>) -> Self {
        profile.map_or_else(Self::default, |p| Self {
            line: &p.line_comments,
            block: p
                .block_comment
                .as_ref()
                .map(|(open, close)| (open.as_ref(), close.as_ref())),
            opener: p.file_opener.as_deref(),
        })
    }

    /// Whether each of `lines` is a comment, following block comments across lines. A `#!`
    /// first line is read as one, since it opens a script in any language, and so is a first
    /// line holding only the language's file opener.
    fn comment_lines(self, lines: &[&str]) -> Vec<bool> {
        let mut open = false;
        let mut comments = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim();
            let mut comment = open || (i == 0 && self.opens_file(t)) || self.opens_line_comment(t);
            if let Some((start, end)) = self.block {
                if open {
                    open = !t.contains(end);
                } else if let Some(rest) = t.strip_prefix(start) {
                    comment = true;
                    open = !rest.contains(end);
                }
            }
            comments.push(comment && !t.is_empty());
        }
        comments
    }

    /// Whether `line`, trimmed, may open a file without being code: a `#!` or the file opener.
    fn opens_file(self, line: &str) -> bool {
        line.starts_with("#!") || self.opener == Some(line)
    }

    fn opens_line_comment(self, line: &str) -> bool {
        self.line.iter().any(|l| line.starts_with(l.as_ref()))
    }
}

/// [`generated_marker`], read back from `cache` when it holds the verdict for the file's
/// metadata, and written to it otherwise. A file whose head cannot be read is not cached.
fn cached_marker(
    path: &Path,
    syntax: CommentSyntax<'_>,
    meta: Option<&fs::Metadata>,
    cache: Option<&DigestCache>,
) -> Option<usize> {
    let (Some(cache), Some(meta)) = (cache, meta) else {
        return generated_marker(path, syntax).ok().flatten();
    };
    let key = cache.screen_key(path, syntax, meta);
    if let Some(line) = cache.load_screen(&key) {
        return usize::try_from(line).ok().filter(|&l| l > 0);
    }
    let line = generated_marker(path, syntax).ok()?;
    cache.store_screen(&key, line.and_then(|l| u32::try_from(l).ok()).unwrap_or(0));
    line
}

/// The line, counted from 1, of the generated marker in the file's head, if it has one.
fn generated_marker(path: &Path, syntax: CommentSyntax<'_>) -> io::Result<Option<usize>> {
    let mut head = Vec::new();
    File::open(path)?
        .take(MARKER_BYTES)
        .read_to_end(&mut head)?;
    Ok(marker_line(&String::from_utf8_lossy(&head), syntax))
}

/// The line, counted from 1, of a generator's marker in `head`, whose comments `syntax`
/// reads: a comment carrying one among the first [`MARKER_LINES`], or anywhere in the
/// comments that open the file. There a note may also span one comment block, `generated`
/// on one line and, on a later one, a warning not to edit the file itself, since a
/// generator's note often sits below a license block and wraps.
fn marker_line(head: &str, syntax: CommentSyntax<'_>) -> Option<usize> {
    let lines: Vec<&str> = head.trim_start_matches('\u{feff}').lines().collect();
    let comments = syntax.comment_lines(&lines);
    let marked = |i: usize| comments[i] && marks_generated(lines[i]);
    if let Some(i) = (0..lines.len().min(MARKER_LINES)).find(|&i| marked(i)) {
        return Some(i + 1);
    }
    opening_note(&lines, &comments)
}

/// The line, counted from 1, of a marker in the comments that open the file, or of a note
/// spanning one comment block: `generated` on one line and a warning not to edit the file
/// on a later one. The search ends at the first line of code.
fn opening_note(lines: &[&str], comments: &[bool]) -> Option<usize> {
    let mut noted: Option<usize> = None;
    for (i, (line, &comment)) in lines.iter().zip(comments).enumerate() {
        if !comment {
            if !line.trim().is_empty() {
                return None;
            }
            noted = None;
            continue;
        }
        let lower = line.to_lowercase();
        if marks_generated(line) || (noted.is_some() && forbids_editing_the_file(&lower)) {
            return Some(noted.unwrap_or(i) + 1);
        }
        if noted.is_none() && lower.contains("generated") {
            noted = Some(i);
        }
    }
    None
}

/// Whether `line`, a comment, carries a marker: Meta's and rustfmt's `@generated`, .NET's
/// `<auto-generated>`, or `generated` followed by `do not edit`, `modify` or `change`, which
/// covers Go's `// Code generated ... DO NOT EDIT.` and most generators' own phrasing. Only
/// a comment counts, so Julia's `@generated` macro and a generator's string literal do not.
fn marks_generated(line: &str) -> bool {
    if line.contains("@generated") {
        return true;
    }
    let lower = line.to_lowercase();
    if lower.contains("<auto-generated") || lower.contains("<autogenerated") {
        return true;
    }
    lower
        .find("generated")
        .is_some_and(|i| !forbidden_edits(&lower[i..]).is_empty())
}

/// What follows each `do not edit`, `do not modify` or `do not change` in `lower`, a
/// lowercased line.
fn forbidden_edits(lower: &str) -> Vec<&str> {
    ["do not edit", "do not modify", "do not change"]
        .iter()
        .flat_map(|p| lower.match_indices(p).map(|(i, _)| &lower[i + p.len()..]))
        .collect()
}

/// Whether `lower`, a lowercased line, tells the reader not to edit the file itself: the
/// warning ends the sentence or names the file (`this file`, `it`, `manually`, `by hand`),
/// where `do not change the order of these includes` speaks of something in it.
fn forbids_editing_the_file(lower: &str) -> bool {
    forbidden_edits(lower).into_iter().any(|rest| {
        let rest = rest.trim_start();
        let word = rest
            .split(|c: char| !c.is_alphanumeric())
            .next()
            .unwrap_or_default();
        match word {
            "" | "this" | "it" | "manually" | "directly" | "by" => true,
            "the" => rest["the".len()..].trim_start().starts_with("file"),
            _ => false,
        }
    })
}
