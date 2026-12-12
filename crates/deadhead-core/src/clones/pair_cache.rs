//! The near-miss pairs a scan confirmed, kept so the next scan reads them back instead of
//! measuring them again: in memory between scans of one process through [`PairCache`], and
//! on disk between processes through the digest cache.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use super::near::{ClassScan, CloneUnit, KeyClasses, VerdictSettings};
use crate::digest_cache::DigestCache;

/// What the near-miss verdict reads of a unit, hashed: its exact digest, its whole subtree-hash
/// sequence and its node-type histogram. Two units with one key get the same verdict against
/// any third, so the scan decides each pair of keys once.
pub(super) type UnitKey = u128;

/// One language's near-miss reading at the end of a scan: every key it held and every pair
/// of them at or above the threshold. The pairs are complete over the keys, which is what
/// lets the next scan query only the keys it has not seen.
#[derive(Debug)]
struct NearState {
    settings: (u64, u64),
    keys: HashSet<UnitKey>,
    pairs: Vec<(UnitKey, UnitKey, f64)>,
}

impl NearState {
    /// The reading of a scan that held `classes` and confirmed `pairs` under `settings`.
    fn new(
        settings: (u64, u64),
        classes: &KeyClasses,
        pairs: Vec<(UnitKey, UnitKey, f64)>,
    ) -> Self {
        Self {
            settings,
            keys: classes.keys.iter().copied().collect(),
            pairs,
        }
    }
}

/// The near-miss pairs a scan confirmed, kept so the next scan of an edited corpus queries
/// only the units whose features changed. A pair's verdict reads its two units and the
/// threshold and radius factor alone, so a pair of unchanged units keeps its verdict.
/// [`Self::rotate`] after each successful scan makes that scan's reading the one the next
/// reads back.
#[derive(Debug, Default)]
pub struct PairCache {
    last: HashMap<String, NearState>,
    this: Mutex<HashMap<String, NearState>>,
    pub(super) evaluations: AtomicUsize,
    queries: AtomicUsize,
}

impl PairCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many LCS lengths the cache's scans have measured, over its life.
    pub fn evaluations(&self) -> usize {
        self.evaluations.load(Ordering::Relaxed)
    }

    /// How many distinct units the cache's scans have queried against the rest, over its
    /// life. A unit whose features the last scan held is not queried.
    pub fn queries(&self) -> usize {
        self.queries.load(Ordering::Relaxed)
    }

    /// Ends a scan: its reading becomes the one the next scan starts from.
    pub fn rotate(&mut self) {
        let this = self.this.get_mut().unwrap_or_else(PoisonError::into_inner);
        self.last = std::mem::take(this);
    }

    fn prior(&self, language: &str, settings: (u64, u64)) -> Option<&NearState> {
        self.last
            .get(language)
            .filter(|state| state.settings == settings)
    }

    fn record(&self, language: &str, state: NearState) {
        self.this
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(language.to_owned(), state);
    }
}

/// Where a scan reads back and keeps its confirmed pairs: in memory between scans of one
/// process, and on disk between processes.
#[derive(Clone, Copy, Default)]
pub(crate) struct PairStores<'a> {
    pub(crate) memory: Option<&'a PairCache>,
    pub(crate) disk: Option<&'a DigestCache>,
}

/// Every confirmed near-miss pair within one language's units `idxs` as `(i, j,
/// similarity)`, indices into `units`, in index order. A pair is decided once per pair of
/// [`UnitKey`]s: by the candidate filter (a shared prefix token, within one size band of
/// each other and the L1 distance of their histograms inside the radius of the lower band)
/// and then the similarity. An exact clone (equal digests) is left to `:duplicate`.
///
/// With a memory store, the keys the last scan held keep its verdicts among themselves and
/// only the keys it did not hold are queried, against every key. Every input to a verdict is
/// the two units and the two `verdict` settings, never the rest of the corpus, so the result
/// is the same as querying everything. With a disk store and no reading in memory, the pairs
/// an earlier scan of the same keys wrote to disk are read back whole, and a scan that finds
/// none writes its own.
pub(super) fn near_miss_edges(
    units: &[CloneUnit<'_>],
    idxs: &[usize],
    verdict: VerdictSettings,
    stores: PairStores<'_>,
) -> Vec<(usize, usize, f64)> {
    let Some(&first) = idxs.first() else {
        return Vec::new();
    };
    let language = units[first].language;
    let settings = verdict.bits();
    let classes = KeyClasses::new(units, idxs);
    let mut prior = stores.memory.and_then(|p| p.prior(language, settings));
    let on_disk = match (prior, stores.disk) {
        (None, Some(store)) => Some((store, store.pairs_key(language, settings, &classes.keys))),
        _ => None,
    };
    let loaded = on_disk.and_then(|(store, entry)| {
        let pairs = decode_pairs(&store.load_pairs(&entry)?)?;
        Some(NearState::new(settings, &classes, pairs))
    });
    prior = prior.or(loaded.as_ref());
    let fresh: Vec<bool> = classes
        .keys
        .iter()
        .map(|k| prior.is_none_or(|state| !state.keys.contains(k)))
        .collect();
    let mut found = if fresh.contains(&true) {
        ClassScan::new(units, &classes, &fresh, verdict)
            .with_pairs(stores.memory)
            .confirmed_pairs()
    } else {
        Vec::new()
    };
    if let Some(prior) = prior {
        found.extend(class_pairs(&classes, prior));
    }
    found.sort_by_key(|&(a, b, _)| (a, b));
    if let Some((store, entry)) = on_disk.filter(|_| loaded.is_none()) {
        store.store_pairs(&entry, &encode_pairs(keyed_pairs(&classes, &found)));
    }
    if let Some(memory) = stores.memory {
        let queried = fresh.iter().filter(|&&f| f).count();
        memory.queries.fetch_add(queried, Ordering::Relaxed);
        let pairs = keyed_pairs(&classes, &found).collect();
        memory.record(language, NearState::new(settings, &classes, pairs));
    }
    member_edges(&classes, &found)
}

/// `prior`'s pairs among `classes`, as `(lower, higher, similarity)` class indices. A pair
/// naming a key `classes` does not hold is dropped.
fn class_pairs(classes: &KeyClasses, prior: &NearState) -> Vec<(usize, usize, f64)> {
    let class_of: HashMap<UnitKey, usize> = classes
        .keys
        .iter()
        .enumerate()
        .map(|(c, &k)| (k, c))
        .collect();
    prior
        .pairs
        .iter()
        .filter_map(|(a, b, score)| {
            let (a, b) = (*class_of.get(a)?, *class_of.get(b)?);
            Some((a.min(b), a.max(b), *score))
        })
        .collect()
}

/// Class-index pairs named by their classes' keys, as the cache holds them.
fn keyed_pairs<'c>(
    classes: &'c KeyClasses,
    found: &'c [(usize, usize, f64)],
) -> impl ExactSizeIterator<Item = (UnitKey, UnitKey, f64)> + 'c {
    found
        .iter()
        .map(|&(a, b, score)| (classes.keys[a], classes.keys[b], score))
}

/// Class pairs expanded to unit edges: the two representatives, then every other member of
/// each class against the other's representative.
fn member_edges(classes: &KeyClasses, found: &[(usize, usize, f64)]) -> Vec<(usize, usize, f64)> {
    let mut edges = Vec::new();
    for &(a, b, score) in found {
        let (ma, mb) = (&classes.members[a], &classes.members[b]);
        edges.push((ma[0], mb[0], score));
        edges.extend(ma[1..].iter().map(|&m| (m, mb[0], score)));
        edges.extend(mb[1..].iter().map(|&m| (ma[0], m, score)));
    }
    edges
}

/// Confirmed pairs as a pairs entry's payload: the count, then each pair's two keys and its
/// similarity's bits, little-endian.
fn encode_pairs(pairs: impl ExactSizeIterator<Item = (UnitKey, UnitKey, f64)>) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + pairs.len() * PAIR_BYTES);
    out.extend_from_slice(&(pairs.len() as u64).to_le_bytes());
    for (a, b, score) in pairs {
        out.extend_from_slice(&a.to_le_bytes());
        out.extend_from_slice(&b.to_le_bytes());
        out.extend_from_slice(&score.to_bits().to_le_bytes());
    }
    out
}

/// The bytes one pair takes in a pairs entry.
const PAIR_BYTES: usize = 16 + 16 + 8;

/// The pairs [`encode_pairs`] wrote, or `None` when `payload` is not whole.
fn decode_pairs(payload: &[u8]) -> Option<Vec<(UnitKey, UnitKey, f64)>> {
    let (count, rest) = payload.split_first_chunk::<8>()?;
    let count = usize::try_from(u64::from_le_bytes(*count)).ok()?;
    if rest.len() != count.checked_mul(PAIR_BYTES)? {
        return None;
    }
    let pairs = rest
        .as_chunks::<PAIR_BYTES>()
        .0
        .iter()
        .map(|p| {
            let (a, p) = p.split_first_chunk::<16>()?;
            let (b, p) = p.split_first_chunk::<16>()?;
            let score = p.first_chunk::<8>()?;
            Some((
                u128::from_le_bytes(*a),
                u128::from_le_bytes(*b),
                f64::from_bits(u64::from_le_bytes(*score)),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(pairs)
}
