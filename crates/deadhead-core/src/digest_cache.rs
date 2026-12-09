//! Digests kept on disk between runs, so a scan of an unchanged file reads its digest back
//! instead of parsing, querying and measuring it again. An entry is named by the hash of
//! everything its digest read, so a changed input names another entry and a stale one is
//! never found; the size cap collects what nothing names any more.
//!
//! Beside the digests sit the near-clone pairs each language's units confirmed, one entry per
//! set of units, named by the hash of the units it compared. They share the cap, the eviction
//! and `clear` with the digests, so the cache has one lifetime.
//!
//! Entries live in pack files named by an index (see `pack`), so a warm scan opens the index
//! and each pack once instead of a file per entry. A handle appends what it writes to a pack
//! of its own and publishes it under the directory's lock, merging its entries into the index
//! as it stands then. Concurrent writers, threads of one scan or separate processes, therefore
//! never share a pack and never lose each other's index entries.

mod file_io;
mod pack;

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use crate::digest::{CompiledLanguage, DigestKey, FileDigest, decode_digest, encode_digest};
use crate::generated::CommentSyntax;
use crate::reference_cache::user_cache_dir;
use file_io::{read_at, remove, write_at};
use pack::{
    HEADER_LEN, INDEX_NAME, Index, Kind, LOCK_NAME, Listing, Slot, TEMP_PREFIX, check_record,
    fresh_pack_id, pack_path, record,
};

/// The record layout of a digest entry. Bump it with any change to what [`encode_digest`]
/// writes, which the deadhead version alone would miss between releases.
pub const DIGEST_FORMAT: u32 = 6;

/// The first bytes of every digest record.
pub const DIGEST_MAGIC: &[u8; 8] = b"DHEAD_DG";

/// The default cap on the bytes the cache holds on disk.
pub const DIGEST_CACHE_MAX_BYTES: u64 = 1 << 30;

/// The layout of a near-clone pairs entry. Bump it with any change to the pairs payload or
/// to what a near-miss verdict reads.
pub const PAIRS_FORMAT: u32 = 1;

/// The first bytes of every near-clone pairs record.
pub const PAIRS_MAGIC: &[u8; 8] = b"DHEAD_NP";

/// The layout of a generated-marker entry. Bump it with any change to the payload or to what
/// `generated::marker_line` reads as a marker.
pub const SCREEN_FORMAT: u32 = 5;

/// The first bytes of every generated-marker entry.
pub const SCREEN_MAGIC: &[u8; 8] = b"DHEAD_GS";

const DIGEST: Kind = Kind {
    magic: DIGEST_MAGIC,
    format: DIGEST_FORMAT,
    holds: Holds::Digest,
};

const PAIRS: Kind = Kind {
    magic: PAIRS_MAGIC,
    format: PAIRS_FORMAT,
    holds: Holds::Pairs,
};

const SCREEN: Kind = Kind {
    magic: SCREEN_MAGIC,
    format: SCREEN_FORMAT,
    holds: Holds::Screen,
};

/// What an entry holds. The discriminant is the byte the index records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Holds {
    Digest = 0,
    Pairs = 1,
    Screen = 2,
}

/// The kind of an entry that holds `holds`.
fn kind(holds: Holds) -> Kind {
    match holds {
        Holds::Digest => DIGEST,
        Holds::Pairs => PAIRS,
        Holds::Screen => SCREEN,
    }
}

/// A read entry last used longer ago than this has its use moved to now when the handle
/// publishes, which is the recency eviction reads. Coarse, so a warm scan does not rewrite the
/// index on every run.
const TOUCH_AFTER: Duration = Duration::from_hours(1);

/// A temporary file a writer left behind is collected once it is this old.
const ABANDONED_AFTER: Duration = Duration::from_hours(1);

/// Eviction consolidates the smallest packs into one once there are more than this many, so a
/// long-lived handle publishing after every edit does not leave a warm scan many files to open.
const MAX_PACKS: usize = 16;

/// A directory of digest and near-clone pairs entries, kept in packs named by an index.
#[derive(Debug)]
pub struct DigestCache {
    dir: PathBuf,
    version: String,
    max_bytes: u64,
    now: Option<SystemTime>,
    hits: AtomicUsize,
    misses: AtomicUsize,
    stores: AtomicUsize,
    pair_hits: AtomicUsize,
    pair_stores: AtomicUsize,
    screen_hits: AtomicUsize,
    screen_stores: AtomicUsize,
    notes: Mutex<Vec<CacheNote>>,
    /// The index as this handle first read it, until it publishes.
    snapshot: Mutex<Option<Arc<Index>>>,
    /// Every pack this handle has opened, kept open for the next read.
    packs: Mutex<HashMap<u128, Arc<File>>>,
    /// The pack this handle appends to, until it publishes.
    writer: Mutex<Option<Writer>>,
    /// The entries read back whose last use is older than [`TOUCH_AFTER`].
    touched: Mutex<Vec<[u8; 32]>>,
}

/// How many digests one handle read back, could not find, and wrote, and how many
/// near-clone pairs entries and generated-marker entries it read back and wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: usize,
    pub misses: usize,
    pub stores: usize,
    pub pair_hits: usize,
    pub pair_stores: usize,
    pub screen_hits: usize,
    pub screen_stores: usize,
}

impl CacheStats {
    /// Whether the handle wrote any entry, which is what can take the cache past its cap.
    pub fn wrote(&self) -> bool {
        self.stores > 0 || self.pair_stores > 0 || self.screen_stores > 0
    }
}

/// A count of entries and the bytes the cache's files hold; `pairs` of the `entries` are
/// near-clone pairs entries, `screens` generated-marker entries, and the rest digests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheInfo {
    pub entries: usize,
    pub pairs: usize,
    pub screens: usize,
    pub bytes: u64,
}

impl CacheInfo {
    fn add(&mut self, bytes: u64, holds: Holds) {
        self.entries += 1;
        self.pairs += usize::from(holds == Holds::Pairs);
        self.screens += usize::from(holds == Holds::Screen);
        self.bytes += bytes;
    }
}

/// An entry the cache passed over, which the scan never sees: one it could not read back,
/// or one it could not write. The cache is only a shortcut, so neither stops a scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheNote {
    /// The file whose digest the entry holds.
    pub file: PathBuf,
    /// The pack holding the entry, or the cache directory when no pack took it.
    pub entry: PathBuf,
    pub reason: String,
}

impl fmt::Display for CacheNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: digest cache entry in {}: {}",
            self.file.display(),
            self.entry.display(),
            self.reason
        )
    }
}

/// The pack a handle appends to before it publishes: a temporary file in the cache directory,
/// renamed into place under the lock.
#[derive(Debug)]
struct Writer {
    file: tempfile::NamedTempFile,
    pack: u128,
    len: u64,
    slots: HashMap<[u8; 32], Slot>,
}

impl Writer {
    fn create(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let file = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(dir)?;
        Ok(Self {
            file,
            pack: fresh_pack_id(),
            len: 0,
            slots: HashMap::new(),
        })
    }

    /// Appends `record`, the entry `key` holding `holds`, last used at `used`. An entry this
    /// pack already holds is not written twice: two writers of one entry write the same bytes.
    fn append(&mut self, key: [u8; 32], record: &[u8], holds: Holds, used: u64) -> io::Result<()> {
        if self.slots.contains_key(&key) {
            return Ok(());
        }
        let len = u32::try_from(record.len()).map_err(|_| io::Error::other("entry over 4 GiB"))?;
        write_at(self.file.as_file(), record, self.len)?;
        let slot = Slot {
            pack: self.pack,
            offset: self.len,
            len,
            holds,
            used,
        };
        self.slots.insert(key, slot);
        self.len += record.len() as u64;
        Ok(())
    }

    /// Renames the pack into place in `dir`, returning its entries; the caller holds the lock.
    fn persist(self, dir: &Path) -> io::Result<HashMap<[u8; 32], Slot>> {
        self.file
            .persist(pack_path(dir, self.pack))
            .map_err(|e| e.error)?;
        Ok(self.slots)
    }
}

impl DigestCache {
    /// A cache in `dir`, created on the first write, read as this deadhead version, capped
    /// at [`DIGEST_CACHE_MAX_BYTES`].
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            max_bytes: DIGEST_CACHE_MAX_BYTES,
            now: None,
            hits: AtomicUsize::new(0),
            misses: AtomicUsize::new(0),
            stores: AtomicUsize::new(0),
            pair_hits: AtomicUsize::new(0),
            pair_stores: AtomicUsize::new(0),
            screen_hits: AtomicUsize::new(0),
            screen_stores: AtomicUsize::new(0),
            notes: Mutex::new(Vec::new()),
            snapshot: Mutex::new(None),
            packs: Mutex::new(HashMap::new()),
            writer: Mutex::new(None),
            touched: Mutex::new(Vec::new()),
        }
    }

    /// `digests` under `$DEADHEAD_CACHE_DIR` when it names a directory, else `deadhead/digests`
    /// under the user cache directory, beside the reference cache. `$DEADHEAD_CACHE_DIR` is
    /// the reference cache itself, so the digests take a directory inside it, which the
    /// reference sweep never enters.
    pub fn default_dir() -> Option<PathBuf> {
        cache_subdir("digests")
    }

    /// This cache read as deadhead `version`, whose entries no other version finds.
    #[must_use]
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// This cache capped at `max_bytes`.
    #[must_use]
    pub fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// This cache recording `now` as the time of every read and write, in place of the clock,
    /// so a test can age entries.
    #[must_use]
    pub fn with_now(mut self, now: SystemTime) -> Self {
        self.now = Some(now);
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            stores: self.stores.load(Ordering::Relaxed),
            pair_hits: self.pair_hits.load(Ordering::Relaxed),
            pair_stores: self.pair_stores.load(Ordering::Relaxed),
            screen_hits: self.screen_hits.load(Ordering::Relaxed),
            screen_stores: self.screen_stores.load(Ordering::Relaxed),
        }
    }

    /// The entries passed over since the last call.
    pub fn take_notes(&self) -> Vec<CacheNote> {
        std::mem::take(&mut *guard(&self.notes))
    }

    /// The name of the entry holding a digest keyed by `key`, taken with the active rules
    /// `rules` and the scripted corpus passes `passes`, which directives may name. The
    /// format and the version cover the layout and the compiled grammars; the rule and pass
    /// names cover a rule set a caller supplies, which the config fingerprint never sees.
    pub(crate) fn entry_key<'r>(
        &self,
        key: &DigestKey,
        rules: impl Iterator<Item = &'r str>,
        passes: &[String],
    ) -> blake3::Hash {
        let mut h = blake3::Hasher::new();
        h.update(DIGEST_MAGIC);
        h.update(&DIGEST_FORMAT.to_le_bytes());
        put_str(&mut h, &self.version);
        h.update(key.content.as_bytes());
        put_str(&mut h, &key.language);
        h.update(key.queries.as_bytes());
        h.update(&key.config.to_le_bytes());
        h.update(&(key.scripts.len() as u64).to_le_bytes());
        for script in &key.scripts {
            h.update(script.as_bytes());
        }
        let rules: Vec<&str> = rules.collect();
        h.update(&(rules.len() as u64).to_le_bytes());
        for rule in rules {
            put_str(&mut h, rule);
        }
        h.update(&(passes.len() as u64).to_le_bytes());
        for pass in passes {
            put_str(&mut h, pass);
        }
        h.finalize()
    }

    /// The name of the entry holding the near-clone pairs one language's units confirmed at
    /// `settings`, read from the units' `keys`, in any order. A pair's verdict reads only its
    /// two units and the settings, so the same units confirm the same pairs whatever else
    /// the scan holds.
    pub(crate) fn pairs_key(
        &self,
        language: &str,
        settings: (u64, u64),
        keys: &[u128],
    ) -> blake3::Hash {
        let mut sorted = keys.to_vec();
        sorted.sort_unstable();
        let mut h = blake3::Hasher::new();
        h.update(PAIRS_MAGIC);
        h.update(&PAIRS_FORMAT.to_le_bytes());
        put_str(&mut h, &self.version);
        put_str(&mut h, language);
        h.update(&settings.0.to_le_bytes());
        h.update(&settings.1.to_le_bytes());
        h.update(&(sorted.len() as u64).to_le_bytes());
        for key in sorted {
            h.update(&key.to_le_bytes());
        }
        h.finalize()
    }

    /// The payload of the near-clone pairs entry `entry`, or `None` when there is none or it
    /// does not read back whole.
    pub(crate) fn load_pairs(&self, entry: &blake3::Hash) -> Option<Vec<u8>> {
        let mut bytes = self.read_record(entry, PAIRS).ok()?;
        self.pair_hits.fetch_add(1, Ordering::Relaxed);
        Some(bytes.split_off(HEADER_LEN))
    }

    /// Writes `payload` as the near-clone pairs entry `entry`, as [`Self::store`] writes a
    /// digest. A failed write leaves the next scan to confirm the pairs again.
    pub(crate) fn store_pairs(&self, entry: &blake3::Hash, payload: &[u8]) {
        if self.append(entry, PAIRS, payload).is_ok() {
            self.pair_stores.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The name of the entry holding the generated-marker verdict for the file at `path`,
    /// read from its metadata `meta` rather than its bytes, so a walk finds it without opening
    /// the file. On Unix the key holds the inode and change time, which any write moves. The
    /// comment `syntax` the head is read with names the entry too, since a config can give an
    /// extension another language.
    pub(crate) fn screen_key(
        &self,
        path: &Path,
        syntax: CommentSyntax<'_>,
        meta: &fs::Metadata,
    ) -> blake3::Hash {
        let mut h = blake3::Hasher::new();
        h.update(SCREEN_MAGIC);
        h.update(&SCREEN_FORMAT.to_le_bytes());
        put_str(&mut h, &self.version);
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        put_str(&mut h, &path.to_string_lossy());
        h.update(&(syntax.line.len() as u64).to_le_bytes());
        for token in syntax.line {
            put_str(&mut h, token);
        }
        let (open, close) = syntax.block.unzip();
        for token in [open, close, syntax.opener] {
            put_str(&mut h, token.unwrap_or_default());
        }
        h.update(&meta.len().to_le_bytes());
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .unwrap_or_default();
        h.update(&modified.as_nanos().to_le_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            for v in [meta.dev(), meta.ino()] {
                h.update(&v.to_le_bytes());
            }
            for v in [meta.ctime(), meta.ctime_nsec()] {
                h.update(&v.to_le_bytes());
            }
        }
        h.finalize()
    }

    /// The generated-marker verdict stored under `entry`: the marker's line, or 0 for none.
    /// `None` when there is no entry or it does not read back whole.
    pub(crate) fn load_screen(&self, entry: &blake3::Hash) -> Option<u32> {
        let bytes = self.read_record(entry, SCREEN).ok()?;
        let line = u32::from_le_bytes(bytes.get(HEADER_LEN..)?.try_into().ok()?);
        self.screen_hits.fetch_add(1, Ordering::Relaxed);
        Some(line)
    }

    /// Writes the generated-marker verdict `line` under `entry`, as [`Self::store_pairs`]
    /// writes pairs. A failed write leaves the next walk to read the file's head again.
    pub(crate) fn store_screen(&self, entry: &blake3::Hash, line: u32) {
        if self.append(entry, SCREEN, &line.to_le_bytes()).is_ok() {
            self.screen_stores.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The digest stored under `entry` for the file at `path` with bytes `source`, or
    /// `None` when there is none or it does not read back whole.
    pub(crate) fn load(
        &self,
        entry: &blake3::Hash,
        language: &CompiledLanguage,
        path: &Path,
        source: &[u8],
        key: DigestKey,
    ) -> Option<FileDigest> {
        let found = match self.read_record(entry, DIGEST) {
            Ok(bytes) => decode_digest(&bytes[HEADER_LEN..], language, path, source, key)
                .map_err(|e| (self.dir.clone(), e.to_string())),
            Err(Missing::Absent) => {
                self.misses.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            Err(Missing::Unreadable { at, reason }) => Err((at, reason)),
        };
        match found {
            Ok(digest) => {
                self.hits.fetch_add(1, Ordering::Relaxed);
                Some(digest)
            }
            Err((at, reason)) => {
                self.misses.fetch_add(1, Ordering::Relaxed);
                self.note(path, at, reason);
                None
            }
        }
    }

    /// Writes `digest` under `entry`, into this handle's pack; other handles find it once
    /// this one publishes. A failed write is noted and otherwise ignored.
    pub(crate) fn store(&self, entry: &blake3::Hash, digest: &FileDigest) {
        match self.append(entry, DIGEST, &encode_digest(digest)) {
            Ok(()) => {
                self.stores.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => self.note(digest.path(), self.dir.clone(), format!("not written: {e}")),
        }
    }

    fn append(&self, entry: &blake3::Hash, kind: Kind, payload: &[u8]) -> io::Result<()> {
        let record = record(kind, entry, payload);
        let used = self.now_secs();
        let mut writer = guard(&self.writer);
        let open = match writer.take() {
            Some(open) => open,
            None => Writer::create(&self.dir)?,
        };
        let open = writer.insert(open);
        let appended = open.append(*entry.as_bytes(), &record, kind.holds, used);
        if appended.is_err() {
            // A failed write leaves the pack's length unknown, so nothing more goes in it.
            *writer = None;
        }
        appended
    }

    /// The record of `entry`, header and payload, checked against its header: the magic and
    /// format of its `kind`, the entry key it was written under and the checksum of what
    /// follows. Found among this handle's own writes first, then in the index.
    fn read_record(&self, entry: &blake3::Hash, kind: Kind) -> Result<Vec<u8>, Missing> {
        let key = entry.as_bytes();
        let pending = guard(&self.writer).as_ref().and_then(|w| {
            let slot = *w.slots.get(key)?;
            Some(w.file.as_file().try_clone().map(|f| (Arc::new(f), slot)))
        });
        let (file, slot, indexed) = match pending {
            Some(Ok((file, slot))) => (file, slot, false),
            Some(Err(e)) => {
                return Err(Missing::Unreadable {
                    at: self.dir.clone(),
                    reason: e.to_string(),
                });
            }
            None => {
                let slot = *self.snapshot().slots.get(key).ok_or(Missing::Absent)?;
                (self.pack_file(slot.pack)?, slot, true)
            }
        };
        let unreadable = |reason: String| Missing::Unreadable {
            at: pack_path(&self.dir, slot.pack),
            reason: format!("at offset {}: {reason}", slot.offset),
        };
        let mut bytes = vec![0; slot.len as usize];
        read_at(&file, &mut bytes, slot.offset).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => unreadable("the pack ends inside it".to_owned()),
            _ => unreadable(e.to_string()),
        })?;
        if let Some(reason) = check_record(&bytes, entry, kind) {
            return Err(unreadable(reason.to_owned()));
        }
        if indexed && self.now_secs().saturating_sub(slot.used) > TOUCH_AFTER.as_secs() {
            guard(&self.touched).push(*key);
        }
        Ok(bytes)
    }

    /// The index as this handle reads it: read once, then kept until the handle publishes. An
    /// index that cannot be read is empty, so every read misses and falls back to parsing.
    fn snapshot(&self) -> Arc<Index> {
        guard(&self.snapshot)
            .get_or_insert_with(|| Arc::new(Index::read(&self.dir).unwrap_or_default()))
            .clone()
    }

    /// The pack `pack`, opened once per handle. A pack eviction removed since the snapshot
    /// was read is absent, and its entries miss.
    fn pack_file(&self, pack: u128) -> Result<Arc<File>, Missing> {
        let mut packs = guard(&self.packs);
        if let Some(file) = packs.get(&pack) {
            return Ok(file.clone());
        }
        let at = pack_path(&self.dir, pack);
        match File::open(&at) {
            Ok(file) => Ok(packs.entry(pack).or_insert(Arc::new(file)).clone()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(Missing::Absent),
            Err(e) => Err(Missing::Unreadable {
                at,
                reason: e.to_string(),
            }),
        }
    }

    fn now_secs(&self) -> u64 {
        self.now
            .unwrap_or_else(SystemTime::now)
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    fn note(&self, file: &Path, entry: PathBuf, reason: String) {
        let note = CacheNote {
            file: file.to_owned(),
            entry,
            reason,
        };
        guard(&self.notes).push(note);
    }

    /// Makes what this handle wrote visible to every other: renames its pack into place and
    /// merges its entries, and the new last use of the entries it read, into the index as it
    /// stands, all under the directory's lock. A written entry replaces one the index already
    /// names, since a handle writes an entry only after failing to read it back. The handle reads the index afresh afterwards.
    /// Dropping the handle publishes too, ignoring a failure.
    pub fn publish(&self) -> io::Result<()> {
        let writer = guard(&self.writer).take();
        let touched = std::mem::take(&mut *guard(&self.touched));
        *guard(&self.snapshot) = None;
        guard(&self.packs).clear();
        let writer = writer.filter(|w| !w.slots.is_empty());
        if writer.is_none() && touched.is_empty() {
            return Ok(());
        }
        let _lock = self.lock_dir()?;
        let mut index = Index::read(&self.dir)?;
        if let Some(writer) = writer {
            index.slots.extend(writer.persist(&self.dir)?);
        }
        let now = self.now_secs();
        for key in touched {
            if let Some(slot) = index.slots.get_mut(&key) {
                slot.used = slot.used.max(now);
            }
        }
        index.write(&self.dir)
    }

    /// Takes the directory's lock, which every change to the index or the set of packs holds.
    /// The lock is released when the returned file closes, a crashed holder's included.
    fn lock_dir(&self) -> io::Result<File> {
        fs::create_dir_all(&self.dir)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(LOCK_NAME))?;
        file.lock()?;
        Ok(file)
    }

    /// The entries in the cache and the bytes its files hold. A cache never written to is
    /// empty.
    pub fn info(&self) -> io::Result<CacheInfo> {
        Ok(tally(&Listing::read(&self.dir)?, &Index::read(&self.dir)?))
    }

    /// Removes every entry, pack, temporary file and entry of the layout before packs, and
    /// nothing else the directory holds; the empty lock file stays, since another process may
    /// hold it. Returns what the removed entries held.
    pub fn clear(&self) -> io::Result<CacheInfo> {
        *guard(&self.writer) = None;
        *guard(&self.snapshot) = None;
        guard(&self.touched).clear();
        guard(&self.packs).clear();
        if !self.dir.is_dir() {
            return Ok(CacheInfo::default());
        }
        let _lock = self.lock_dir()?;
        let listing = Listing::read(&self.dir)?;
        let removed = tally(&listing, &Index::read(&self.dir)?);
        remove(&self.dir.join(INDEX_NAME))?;
        for pack in listing.packs.keys() {
            remove(&pack_path(&self.dir, *pack))?;
        }
        for (path, _) in &listing.temporary {
            remove(path)?;
        }
        for (path, _, _) in &listing.obsolete {
            remove(path)?;
        }
        Ok(removed)
    }

    /// Publishes this handle's writes, then trims the cache under the lock: removes every
    /// temporary file a writer abandoned, every entry of the layout before packs and every
    /// pack the index does not name, and drops each entry whose pack is gone or ends before its
    /// record does, so a damaged pack's missing bytes never count against the cap. Past the cap it drops the least recently used entries
    /// down to three quarters of the cap and rewrites each pack that then holds dropped
    /// records, so a cache at its cap is not rewritten by every scan that adds an entry. With
    /// more than [`MAX_PACKS`] packs it merges the smallest. Returns what the removed entries
    /// held.
    pub fn evict(&self) -> io::Result<CacheInfo> {
        self.publish()?;
        if !self.dir.is_dir() {
            return Ok(CacheInfo::default());
        }
        let _lock = self.lock_dir()?;
        let listing = Listing::read(&self.dir)?;
        let mut removed = sweep(&listing)?;
        let mut index = Index::read(&self.dir)?;
        let indexed = index.slots.len();
        index.slots.retain(|_, s| {
            listing
                .packs
                .get(&s.pack)
                .is_some_and(|&size| s.offset + u64::from(s.len) <= size)
        });
        let over = listing.pack_bytes() + listing.index > self.max_bytes;
        if over {
            for slot in drop_least_recent(&mut index, self.max_bytes - self.max_bytes / 4) {
                removed.add(slot.cost(), slot.holds);
            }
        }
        let live = live_bytes(&index);
        let mut dead: Vec<u128> = listing
            .packs
            .keys()
            .filter(|p| !live.contains_key(p))
            .copied()
            .collect();
        let rewrite = packs_to_rewrite(&listing.packs, &live, over);
        let rewritten = !rewrite.is_empty();
        if rewritten {
            self.compact(&mut index, &rewrite)?;
            dead.extend(rewrite);
        }
        if rewritten || index.slots.len() != indexed || !dead.is_empty() {
            index.write(&self.dir)?;
        }
        for pack in dead {
            remove(&pack_path(&self.dir, pack))?;
        }
        Ok(removed)
    }

    /// Copies the records of `packs` still in `index` into one new pack and points the index
    /// at the copies. A record that no longer reads back whole is dropped instead.
    fn compact(&self, index: &mut Index, packs: &[u128]) -> io::Result<()> {
        let mut writer = Writer::create(&self.dir)?;
        for &pack in packs {
            let mut moving: Vec<([u8; 32], Slot)> = index
                .slots
                .iter()
                .filter(|(_, s)| s.pack == pack)
                .map(|(k, s)| (*k, *s))
                .collect();
            moving.sort_unstable_by_key(|(_, s)| s.offset);
            let file = File::open(pack_path(&self.dir, pack))?;
            for (key, slot) in moving {
                let mut bytes = vec![0; slot.len as usize];
                let whole = read_at(&file, &mut bytes, slot.offset).is_ok()
                    && check_record(&bytes, &blake3::Hash::from_bytes(key), kind(slot.holds))
                        .is_none();
                if whole {
                    writer.append(key, &bytes, slot.holds, slot.used)?;
                } else {
                    index.slots.remove(&key);
                }
            }
        }
        if !writer.slots.is_empty() {
            index.slots.extend(writer.persist(&self.dir)?);
        }
        Ok(())
    }
}

impl Drop for DigestCache {
    fn drop(&mut self) {
        let _ = self.publish();
    }
}

/// Removes the least recently used entries from `index`, ties broken by key, until what is
/// left costs at most `target` bytes. Returns the removed slots.
fn drop_least_recent(index: &mut Index, target: u64) -> Vec<Slot> {
    let mut order: Vec<(u64, [u8; 32])> = index.slots.iter().map(|(k, s)| (s.used, *k)).collect();
    order.sort_unstable();
    let mut cost = index.cost();
    let mut dropped = Vec::new();
    for (_, key) in order {
        if cost <= target {
            break;
        }
        if let Some(slot) = index.slots.remove(&key) {
            cost -= slot.cost();
            dropped.push(slot);
        }
    }
    dropped
}

/// Removes every temporary file a writer abandoned and every entry of the layout before
/// packs. Returns what the removed entries held.
fn sweep(listing: &Listing) -> io::Result<CacheInfo> {
    let mut removed = CacheInfo::default();
    for (path, modified) in &listing.temporary {
        if modified.elapsed().is_ok_and(|age| age > ABANDONED_AFTER) {
            remove(path)?;
        }
    }
    for (path, bytes, holds) in &listing.obsolete {
        if remove(path)? {
            removed.add(*bytes, *holds);
        }
    }
    Ok(removed)
}

/// The bytes of each pack the records in `index` still hold.
fn live_bytes(index: &Index) -> HashMap<u128, u64> {
    let mut live: HashMap<u128, u64> = HashMap::new();
    for slot in index.slots.values() {
        *live.entry(slot.pack).or_default() += u64::from(slot.len);
    }
    live
}

/// The packs eviction rewrites, in id order: past the cap, every pack holding a record the
/// index no longer names; and with more than [`MAX_PACKS`] packs left, the smallest, down to
/// half that many.
fn packs_to_rewrite(
    sizes: &HashMap<u128, u64>,
    live: &HashMap<u128, u64>,
    over: bool,
) -> Vec<u128> {
    let size = |p: &u128| sizes.get(p).copied().unwrap_or_default();
    let mut rewrite: Vec<u128> = live
        .iter()
        .filter(|(p, l)| over && **l < size(p))
        .map(|(p, _)| *p)
        .collect();
    let mut kept: Vec<(u64, u128)> = live
        .keys()
        .filter(|p| !rewrite.contains(p))
        .map(|p| (size(p), *p))
        .collect();
    kept.sort_unstable();
    if kept.len() + usize::from(!rewrite.is_empty()) > MAX_PACKS {
        let merged = kept.len() + 1 - MAX_PACKS / 2;
        rewrite.extend(kept[..merged].iter().map(|(_, p)| *p));
    }
    rewrite.sort_unstable();
    rewrite
}

/// The entries `index` names and the bytes `listing`'s files hold, with every entry of the
/// layout before packs counted as an entry.
fn tally(listing: &Listing, index: &Index) -> CacheInfo {
    let mut info = CacheInfo {
        bytes: listing.pack_bytes() + listing.index,
        ..CacheInfo::default()
    };
    for slot in index.slots.values() {
        info.add(0, slot.holds);
    }
    for (_, bytes, holds) in &listing.obsolete {
        info.add(*bytes, *holds);
    }
    info
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Feeds `s` to `h` behind its length, so consecutive strings hash apart however their
/// bytes split.
pub fn put_str(h: &mut blake3::Hasher, s: &str) {
    h.update(&(s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}

enum Missing {
    Absent,
    Unreadable { at: PathBuf, reason: String },
}

/// `name` under `$DEADHEAD_CACHE_DIR` when it names a directory, else `deadhead/<name>` under the
/// user cache directory: where a cache other than the reference cache keeps its files. The
/// reference sweep touches only hex-named files, so it never enters one.
pub fn cache_subdir(name: &str) -> Option<PathBuf> {
    std::env::var_os("DEADHEAD_CACHE_DIR")
        .filter(|v| !v.is_empty())
        .map(|d| PathBuf::from(d).join(name))
        .or_else(|| user_cache_dir().map(|d| d.join("deadhead").join(name)))
}

#[cfg(test)]
mod tests;
