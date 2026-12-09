//! The on-disk layout of the digest cache: records appended to pack files, and the index
//! naming where each entry's record sits.
//!
//! A record is self-describing: magic, format, entry key and payload checksum ahead of the
//! payload, so a read checks it whatever the index claims. A pack is records back to back and
//! nothing else, written by one handle and never changed once published. The index is one
//! file of fixed-size slots, replaced whole by a rename, so a reader without the lock sees an
//! old index or a new one and never half of each.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Holds;

/// The first bytes of the index.
const INDEX_MAGIC: &[u8; 8] = b"DHEAD_IX";

/// The index layout. Bump it with any change to the slot or header layout.
const INDEX_FORMAT: u32 = 1;

/// Magic, format, slot count and the checksum of the slots.
pub(super) const INDEX_HEADER_LEN: usize = 8 + 4 + 8 + 32;

/// Entry key, kind, pack, offset, length and last use.
pub(super) const SLOT_LEN: usize = 32 + 1 + 16 + 8 + 4 + 8;

/// Magic, format, entry key and payload checksum.
pub(super) const HEADER_LEN: usize = 8 + 4 + 32 + 32;

pub(super) const INDEX_NAME: &str = "index";
pub(super) const LOCK_NAME: &str = "lock";
const PACK_EXTENSION: &str = "pack";

/// The prefix of a writer's temporary file, a pack or an index before it is renamed into
/// place.
pub(super) const TEMP_PREFIX: &str = ".tmp";

/// What sets one kind of entry apart: its magic, its format, and what it holds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Kind {
    pub magic: &'static [u8; 8],
    pub format: u32,
    pub holds: Holds,
}

/// A record: the header that lets a read check it, then `payload`.
pub(super) fn record(kind: Kind, entry: &blake3::Hash, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER_LEN + payload.len());
    bytes.extend_from_slice(kind.magic);
    bytes.extend_from_slice(&kind.format.to_le_bytes());
    bytes.extend_from_slice(entry.as_bytes());
    bytes.extend_from_slice(blake3::hash(payload).as_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// Why `bytes` is not a whole record of `kind` written under `entry`, if it is not.
pub(super) fn check_record(bytes: &[u8], entry: &blake3::Hash, kind: Kind) -> Option<&'static str> {
    if bytes.len() < HEADER_LEN {
        return Some("shorter than its header");
    }
    let (header, payload) = bytes.split_at(HEADER_LEN);
    if &header[..8] != kind.magic || header[8..12] != kind.format.to_le_bytes() {
        return Some("not an entry of this kind and format");
    }
    if &header[12..44] != entry.as_bytes() {
        return Some("written under another key");
    }
    if &header[44..76] != blake3::hash(payload).as_bytes() {
        return Some("checksum does not match");
    }
    None
}

/// Where one entry's record sits, what kind it is, and when it was last read or written, in
/// seconds since the epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub pack: u128,
    pub offset: u64,
    pub len: u32,
    pub holds: Holds,
    pub used: u64,
}

impl Slot {
    /// The bytes the entry costs on disk: its record and its slot in the index.
    pub fn cost(&self) -> u64 {
        u64::from(self.len) + SLOT_LEN as u64
    }
}

/// Every entry the cache holds, by entry key.
#[derive(Clone, Debug, Default)]
pub(super) struct Index {
    pub slots: HashMap<[u8; 32], Slot>,
}

impl Index {
    /// The index in `dir`. An absent index is empty, and so is one that does not read back
    /// whole: its packs are then unreferenced, and eviction collects them.
    pub fn read(dir: &Path) -> io::Result<Self> {
        match fs::read(dir.join(INDEX_NAME)) {
            Ok(bytes) => Ok(Self::decode(&bytes).unwrap_or_default()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (header, body) = bytes.split_at_checked(INDEX_HEADER_LEN)?;
        if &header[..8] != INDEX_MAGIC || header[8..12] != INDEX_FORMAT.to_le_bytes() {
            return None;
        }
        let count = usize::try_from(u64::from_le_bytes(header[12..20].try_into().ok()?)).ok()?;
        if body.len() != count.checked_mul(SLOT_LEN)?
            || &header[20..52] != blake3::hash(body).as_bytes()
        {
            return None;
        }
        let slots = body
            .as_chunks::<SLOT_LEN>()
            .0
            .iter()
            .map(|s| {
                let key: [u8; 32] = s[..32].try_into().ok()?;
                let slot = Slot {
                    holds: match s[32] {
                        0 => Holds::Digest,
                        1 => Holds::Pairs,
                        2 => Holds::Screen,
                        _ => return None,
                    },
                    pack: u128::from_le_bytes(s[33..49].try_into().ok()?),
                    offset: u64::from_le_bytes(s[49..57].try_into().ok()?),
                    len: u32::from_le_bytes(s[57..61].try_into().ok()?),
                    used: u64::from_le_bytes(s[61..69].try_into().ok()?),
                };
                Some((key, slot))
            })
            .collect::<Option<_>>()?;
        Some(Self { slots })
    }

    fn encode(&self) -> Vec<u8> {
        let mut keys: Vec<&[u8; 32]> = self.slots.keys().collect();
        keys.sort_unstable();
        let mut body = Vec::with_capacity(keys.len() * SLOT_LEN);
        for key in keys {
            let slot = &self.slots[key];
            body.extend_from_slice(key);
            body.push(slot.holds as u8);
            body.extend_from_slice(&slot.pack.to_le_bytes());
            body.extend_from_slice(&slot.offset.to_le_bytes());
            body.extend_from_slice(&slot.len.to_le_bytes());
            body.extend_from_slice(&slot.used.to_le_bytes());
        }
        let mut bytes = Vec::with_capacity(INDEX_HEADER_LEN + body.len());
        bytes.extend_from_slice(INDEX_MAGIC);
        bytes.extend_from_slice(&INDEX_FORMAT.to_le_bytes());
        bytes.extend_from_slice(&(self.slots.len() as u64).to_le_bytes());
        bytes.extend_from_slice(blake3::hash(&body).as_bytes());
        bytes.extend_from_slice(&body);
        bytes
    }

    /// Replaces the index in `dir` with this one, through a temporary file renamed into place.
    /// The caller holds the lock, so no other writer's index is lost.
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        let mut tmp = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(dir)?;
        tmp.write_all(&self.encode())?;
        tmp.persist(dir.join(INDEX_NAME)).map_err(|e| e.error)?;
        Ok(())
    }

    /// The bytes the index and every record it names take on disk.
    pub fn cost(&self) -> u64 {
        INDEX_HEADER_LEN as u64 + self.slots.values().map(Slot::cost).sum::<u64>()
    }
}

pub(super) fn pack_path(dir: &Path, pack: u128) -> PathBuf {
    dir.join(format!("{pack:032x}.{PACK_EXTENSION}"))
}

/// A name no other pack takes: the hash of this process, the time and a count, so two
/// handles in one process, or two processes started together, still differ.
pub(super) fn fresh_pack_id() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut h = blake3::Hasher::new();
    h.update(&std::process::id().to_le_bytes());
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    h.update(&now.as_nanos().to_le_bytes());
    h.update(&COUNT.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    let hash = h.finalize();
    let mut id = [0; 16];
    id.copy_from_slice(&hash.as_bytes()[..16]);
    u128::from_le_bytes(id)
}

/// What the cache directory holds, by the name of each file.
#[derive(Default)]
pub(super) struct Listing {
    /// Every published pack and its size.
    pub packs: HashMap<u128, u64>,
    /// The size of the index, or zero with none.
    pub index: u64,
    /// Every writer's temporary file and when it last changed.
    pub temporary: Vec<(PathBuf, SystemTime)>,
    /// Every entry of the layout before packs, one file each, its size and what it held.
    /// Nothing reads them; eviction and `clear` remove them.
    pub obsolete: Vec<(PathBuf, u64, Holds)>,
}

impl Listing {
    /// The files in `dir`. Nothing a name does not mark as the cache's is listed, since
    /// `$DEADHEAD_CACHE_DIR` may name a directory deadhead does not own alone.
    pub fn read(dir: &Path) -> io::Result<Self> {
        let mut listing = Self::default();
        let items = match fs::read_dir(dir) {
            Ok(items) => items,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(listing),
            Err(e) => return Err(e),
        };
        for item in items {
            let item = item?;
            let name = item.file_name();
            let Some(name) = name.to_str() else { continue };
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_file() {
                listing.add(name, &item, &meta);
            }
        }
        Ok(listing)
    }

    /// Lists the file `item`, named `name`, if its name marks it as the cache's.
    fn add(&mut self, name: &str, item: &fs::DirEntry, meta: &fs::Metadata) {
        if name == INDEX_NAME {
            self.index = meta.len();
        } else if let Some(pack) = pack_id(name) {
            self.packs.insert(pack, meta.len());
        } else if let Some(holds) = obsolete_kind(name) {
            self.obsolete.push((item.path(), meta.len(), holds));
        } else if name.starts_with(TEMP_PREFIX) {
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            self.temporary.push((item.path(), modified));
        }
    }

    pub fn pack_bytes(&self) -> u64 {
        self.packs.values().sum()
    }
}

/// The pack `name` names: 32 lowercase hex digits and the pack extension.
fn pack_id(name: &str) -> Option<u128> {
    let hex = name.strip_suffix(PACK_EXTENSION)?.strip_suffix('.')?;
    (hex.len() == 32 && is_lower_hex(hex))
        .then(|| u128::from_str_radix(hex, 16).ok())
        .flatten()
}

/// What `name` held, if it is an entry of the layout before packs: a digest or, with the
/// `pairs` extension, near-clone pairs, named by a lowercase hex blake3 hash.
fn obsolete_kind(name: &str) -> Option<Holds> {
    let (hash, holds) = match name.strip_suffix(".pairs") {
        Some(stem) => (stem, Holds::Pairs),
        None => (name, Holds::Digest),
    };
    (hash.len() == 64 && is_lower_hex(hash)).then_some(holds)
}

fn is_lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
