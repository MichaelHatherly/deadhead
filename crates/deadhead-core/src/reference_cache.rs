//! Where a parsed [`ReferenceIndex`] is kept between scans. Indexing a dependency set is the
//! dominant cost of a cross-corpus scan and a dependency set changes rarely, so this is what
//! keeps the library passes usable on every CI run.
//!
//! A cache is an optimisation and must not be able to break a scan. Every failure is a miss
//! and a rebuild, whatever a stale entry, a truncated write, a read-only directory or a full
//! disk does to it. An entry is written to a temporary file in the cache directory and
//! renamed over its key, so two scans running at once each read a whole entry or none.

use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::libraries::{IndexOptions, Library, LibraryGrain, RefAnchor, ReferenceIndex};
use crate::profile::GrammarSource;

/// The on-disk layout. Bumped whenever [`RefAnchor`] or [`ReferenceIndex`] changes shape or
/// meaning, which the deadhead version alone would miss between releases;
/// it goes into the cache key and into the entry itself, so an entry written to a layout
/// this deadhead does not know is both missed on lookup and refused on read.
pub const REFERENCE_FORMAT: u32 = 2;

/// The bytes an entry opens with. A file that does not start with these is not an index,
/// so reading stops before anything is sized from its content.
pub const REFERENCE_MAGIC: &[u8; 8] = b"DHEAD_IX";

/// What an anchor costs before its variable-length parts: three pool positions, the hash,
/// the size, the flags, the line and the two length prefixes. A count of anchors clears
/// this before the vector exists, so a count off the wire cannot ask for more memory than
/// the bytes present could justify.
const ANCHOR_FIXED: usize = 37;

/// How long, in seconds, an entry survives without being used. Entries are touched on
/// every hit, so this reads time since last use: a dependency set scanned weekly stays
/// warm and one scanned once is collected.
pub const REFERENCE_MAX_AGE: f64 = 7.0 * 24.0 * 60.0 * 60.0;

/// How often, in seconds, the sweep runs at most, read off the stamp file's own mtime.
pub const REFERENCE_SWEEP_INTERVAL: f64 = 24.0 * 60.0 * 60.0;

/// The sweep stamp's name. Entry names are hex digests, so it cannot collide with one.
pub const REFERENCE_SWEEP_STAMP: &str = "last-sweep";

/// Where a scan keeps its reference indices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReferenceCache {
    /// `$DEADHEAD_CACHE_DIR` when it names a directory, else `deadhead/references` under the
    /// user cache directory.
    #[default]
    Default,
    /// This directory.
    At(PathBuf),
    /// No cache: every scan indexes its libraries afresh.
    Off,
}

impl ReferenceCache {
    /// The directory entries go in, or `None` when there is no cache. An environment
    /// variable rather than a config key, since the config cascade carries flagging
    /// opinions and not paths.
    pub fn dir(&self) -> Option<PathBuf> {
        match self {
            Self::Default => std::env::var_os("DEADHEAD_CACHE_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| user_cache_dir().map(|d| d.join("deadhead").join("references"))),
            Self::At(dir) => Some(dir.clone()),
            Self::Off => None,
        }
    }
}

/// The platform's per-user cache directory: `~/Library/Caches` on macOS, `%LOCALAPPDATA%`
/// on Windows, and `$XDG_CACHE_HOME` or `~/.cache` elsewhere.
pub(crate) fn user_cache_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Caches"))
    } else if cfg!(windows) {
        env("LOCALAPPDATA")
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))
    }
}

/// The cache key for `library` indexed over `paths` under `options`: everything that could
/// change the anchors it holds. The format and the deadhead version cover the encoded shape
/// and the compiled grammars, `options.min_size` the floors, `options.grain` which anchors
/// carry features, the
/// queries of every language the paths reach what an anchor is at all, and each file's
/// path, size and mtime the content. A dependency upgrade moves the key rather than
/// replacing the entry under it, which is what the sweep collects.
pub fn reference_key(
    library: &Library,
    paths: &[PathBuf],
    options: &IndexOptions<'_>,
    profiles: &impl GrammarSource,
) -> String {
    let mut h = blake3::Hasher::new();
    let mut field = |bytes: &[u8]| {
        h.update(&(bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    field(&REFERENCE_FORMAT.to_le_bytes());
    field(env!("CARGO_PKG_VERSION").as_bytes());
    field(&(options.min_size as u64).to_le_bytes());
    field(&[grain_code(options.grain)]);
    field(library.name().as_bytes());
    let mut reached: Vec<_> = paths.iter().filter_map(|p| profiles.for_path(p)).collect();
    reached.sort_by(|a, b| a.id().cmp(&b.id()));
    reached.dedup_by(|a, b| a.id() == b.id());
    for p in reached {
        field(p.name.as_bytes());
        field(p.dialect.as_deref().unwrap_or_default().as_bytes());
        for query in [Some(&p.query), p.scopes.as_ref(), p.imports.as_ref()] {
            field(query.map_or(&b""[..], |q| q.as_bytes()));
        }
    }
    for path in paths {
        let (len, mtime) = fs::metadata(path).map_or((0, 0), |m| {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            (m.len(), mtime)
        });
        field(path.as_os_str().as_encoded_bytes());
        field(&len.to_le_bytes());
        field(&mtime.to_le_bytes());
    }
    h.finalize().to_hex().to_string()
}

/// The grain as one byte: its position in the enumeration, counted from one.
fn grain_code(grain: LibraryGrain) -> u8 {
    match grain {
        LibraryGrain::Unit => 1,
        LibraryGrain::Anchor => 2,
    }
}

/// Why bytes are not a reference index.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeError {
    #[error("not a reference index")]
    NotAnIndex,
    #[error("reference index of another format")]
    OtherFormat,
    #[error("reference index ends mid-record")]
    Truncated,
    #[error("reference index names a string it does not hold")]
    UnknownString,
    #[error("reference index names a grain that does not exist")]
    UnknownGrain,
    #[error("reference index holds a string that is not UTF-8")]
    NotUtf8,
}

/// The strings an index holds, interned in anchor order, so one index encodes to the same
/// bytes every run. A file name repeats per anchor in its file and a histogram key is
/// drawn from a vocabulary of a few dozen node types, so writing them where they are used
/// would repeat them thousands of times.
fn string_pool(index: &ReferenceIndex) -> (Vec<&str>, HashMap<&str, u32>) {
    let mut pool = Vec::new();
    let mut ids = HashMap::new();
    let strings = std::iter::once(index.library()).chain(index.anchors().iter().flat_map(|a| {
        [a.language.as_str(), a.symbol.as_str(), a.file.as_str()]
            .into_iter()
            .chain(a.histogram.iter().map(|(t, _)| t.as_str()))
    }));
    for s in strings {
        ids.entry(s).or_insert_with(|| {
            pool.push(s);
            u32::try_from(pool.len()).expect("a pool fits in u32")
        });
    }
    (pool, ids)
}

/// One [`ReferenceIndex`] as the bytes a cache entry holds: the magic, the format version,
/// the interned string pool, the grain, the library name and every anchor. Integers are
/// little-endian and fixed width, so an entry written on one machine reads on another. The
/// lookup tables are not written: [`ReferenceIndex::new`] rebuilds them from the anchors.
pub fn encode_index(index: &ReferenceIndex) -> Vec<u8> {
    let (pool, ids) = string_pool(index);
    let mut out = Vec::new();
    out.extend_from_slice(REFERENCE_MAGIC);
    put_u32(&mut out, REFERENCE_FORMAT);
    put_len(&mut out, pool.len());
    for s in &pool {
        put_len(&mut out, s.len());
        out.extend_from_slice(s.as_bytes());
    }
    out.push(grain_code(index.grain()));
    put_u32(&mut out, ids[index.library()]);
    put_len(&mut out, index.anchors().len());
    for a in index.anchors() {
        put_u32(&mut out, ids[a.language.as_str()]);
        out.extend_from_slice(&a.hash.to_le_bytes());
        put_len(&mut out, a.size);
        out.push(u8::from(a.whole_unit) | (u8::from(a.public) << 1));
        put_u32(&mut out, ids[a.symbol.as_str()]);
        put_u32(&mut out, ids[a.file.as_str()]);
        put_len(&mut out, a.line);
        put_len(&mut out, a.sequence.len());
        for h in &a.sequence {
            out.extend_from_slice(&h.to_le_bytes());
        }
        put_len(&mut out, a.histogram.len());
        for (t, c) in &a.histogram {
            put_u32(&mut out, ids[t.as_str()]);
            put_u32(&mut out, *c);
        }
    }
    out
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_len(out: &mut Vec<u8>, n: usize) {
    put_u32(out, u32::try_from(n).expect("an index count fits in u32"));
}

/// A position in an entry's bytes, and the one place a length read off the wire is checked
/// against the bytes present. An entry is untrusted input: truncated, left there by another
/// tool, or crafted. Every count clears [`Self::demand`] before anything is sized from it.
struct Cursor<'b> {
    bytes: &'b [u8],
    pos: usize,
}

impl<'b> Cursor<'b> {
    fn demand(&self, n: usize) -> Result<(), DecodeError> {
        match self.pos.checked_add(n) {
            Some(end) if end <= self.bytes.len() => Ok(()),
            _ => Err(DecodeError::Truncated),
        }
    }

    fn take(&mut self, n: usize) -> Result<&'b [u8], DecodeError> {
        self.demand(n)?;
        let out = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        Ok(self.take(N)?.try_into().expect("took N bytes"))
    }

    fn u32(&mut self) -> Result<usize, DecodeError> {
        Ok(u32::from_le_bytes(self.array()?) as usize)
    }

    fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A count of records each at least `width` bytes, demanded whole before it is used.
    fn count(&mut self, width: usize) -> Result<usize, DecodeError> {
        let n = self.u32()?;
        self.demand(n.checked_mul(width).ok_or(DecodeError::Truncated)?)?;
        Ok(n)
    }

    fn string(&mut self) -> Result<String, DecodeError> {
        let n = self.u32()?;
        let bytes = self.take(n)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| DecodeError::NotUtf8)
    }

    /// A pool position, checked against the pool it names.
    fn id<'p>(&mut self, pool: &'p [String]) -> Result<&'p String, DecodeError> {
        let i = self.u32()?;
        i.checked_sub(1)
            .and_then(|i| pool.get(i))
            .ok_or(DecodeError::UnknownString)
    }
}

/// The [`ReferenceIndex`] `bytes` encode. Anything the format does not allow is an error: a
/// wrong magic, a version this deadhead does not write, a length reaching past the end, a
/// pool position past the pool. No container is sized by a count not first checked
/// against the bytes present.
pub fn decode_index(bytes: &[u8]) -> Result<ReferenceIndex, DecodeError> {
    let mut cur = Cursor { bytes, pos: 0 };
    if cur
        .take(REFERENCE_MAGIC.len())
        .map_err(|_| DecodeError::NotAnIndex)?
        != REFERENCE_MAGIC
    {
        return Err(DecodeError::NotAnIndex);
    }
    if cur.u32()? != REFERENCE_FORMAT as usize {
        return Err(DecodeError::OtherFormat);
    }
    let poolsize = cur.count(4)?;
    let pool = (0..poolsize)
        .map(|_| cur.string())
        .collect::<Result<Vec<_>, _>>()?;
    let grain = match cur.u8()? {
        1 => LibraryGrain::Unit,
        2 => LibraryGrain::Anchor,
        _ => return Err(DecodeError::UnknownGrain),
    };
    let library = cur.id(&pool)?.clone();
    let count = cur.count(ANCHOR_FIXED)?;
    let anchors = (0..count)
        .map(|_| decode_anchor(&mut cur, &pool))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ReferenceIndex::new(library, anchors, grain))
}

fn decode_anchor(cur: &mut Cursor<'_>, pool: &[String]) -> Result<RefAnchor, DecodeError> {
    let language = cur.id(pool)?.clone();
    let hash = cur.u64()?;
    let size = cur.u32()?;
    let flags = cur.u8()?;
    let symbol = cur.id(pool)?.clone();
    let file = cur.id(pool)?.clone();
    let line = cur.u32()?;
    let seqlen = cur.count(8)?;
    let sequence = (0..seqlen).map(|_| cur.u64()).collect::<Result<_, _>>()?;
    let histlen = cur.count(8)?;
    let histogram = (0..histlen)
        .map(|_| {
            Ok((
                cur.id(pool)?.clone(),
                u32::try_from(cur.u32()?).expect("read as u32"),
            ))
        })
        .collect::<Result<_, DecodeError>>()?;
    Ok(RefAnchor {
        language,
        hash,
        size,
        sequence,
        histogram,
        whole_unit: flags & 1 != 0,
        symbol,
        public: flags & 2 != 0,
        file,
        line,
    })
}

/// A cached index, or `None` when the cache cannot answer: a missing entry, a truncated
/// write, an entry of another layout, a file something else left there. A hit is touched,
/// since the sweep reads time since last use.
pub fn load_reference(dir: &Path, key: &str) -> Option<ReferenceIndex> {
    let path = dir.join(key);
    let index = decode_index(&fs::read(&path).ok()?).ok()?;
    let _ = touch(&path);
    Some(index)
}

/// Writes `index` under `key`, best effort: encoded into a temporary file in `dir` and
/// renamed over the key, so a concurrent scan reads a whole entry or none. A read-only or
/// full cache directory writes nothing. A write is also when the cache is swept.
pub fn store_reference(dir: &Path, key: &str, index: &ReferenceIndex) {
    let written = (|| -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&encode_index(index))?;
        tmp.persist(dir.join(key))?;
        Ok(())
    })();
    if written.is_ok() {
        sweep_references(dir, REFERENCE_MAX_AGE, REFERENCE_SWEEP_INTERVAL);
    }
}

/// Deletes entries no scan has used for `max_age` seconds, at most once every `interval`
/// seconds. A dependency bump orphans an entry permanently, so without this the cache grows
/// for as long as the dependencies move.
///
/// Only hex-named files are touched: `DEADHEAD_CACHE_DIR` may name a directory deadhead does
/// not own. The stamp is written before the sweep, so a process killed partway waits out
/// the interval. Two processes sweeping at once only both unlink, which is harmless.
pub fn sweep_references(dir: &Path, max_age: f64, interval: f64) {
    let stamp = dir.join(REFERENCE_SWEEP_STAMP);
    if age(&stamp).is_some_and(|a| a < interval) {
        return;
    }
    if touch(&stamp).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let hex = name.to_str().is_some_and(|n| {
            !n.is_empty()
                && n.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        });
        let path = entry.path();
        if hex && path.is_file() && age(&path).is_some_and(|a| a > max_age) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Seconds since `path` was last modified, negative for a time in the future.
fn age(path: &Path) -> Option<f64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(match SystemTime::now().duration_since(modified) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    })
}

/// Sets `path`'s mtime to now, creating it empty when absent.
fn touch(path: &Path) -> std::io::Result<()> {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .set_modified(SystemTime::now())
}
