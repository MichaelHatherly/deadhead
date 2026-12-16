//! The pack layout under the handle: what a reader finds, what concurrent writers leave, and
//! what eviction keeps. Near-clone pairs entries carry the payloads here, since they take raw
//! bytes and need no compiled language.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use super::pack::{HEADER_LEN, INDEX_HEADER_LEN, INDEX_NAME, LOCK_NAME, SLOT_LEN, TEMP_PREFIX};
use super::{DigestCache, MAX_PACKS};
use crate::digest::DigestKey;

fn key(i: usize) -> blake3::Hash {
    blake3::hash(&i.to_le_bytes())
}

fn payload(i: usize) -> Vec<u8> {
    format!("payload {i} ").repeat(1 + i % 7).into_bytes()
}

fn cache(dir: &Path) -> DigestCache {
    DigestCache::new(dir.to_owned())
}

fn write(cache: &DigestCache, entries: impl IntoIterator<Item = usize>) {
    for i in entries {
        cache.store_pairs(&key(i), &payload(i));
    }
}

fn reads_back(cache: &DigestCache, i: usize) -> bool {
    cache.load_pairs(&key(i)) == Some(payload(i))
}

fn packs(dir: &Path) -> Vec<PathBuf> {
    let mut packs: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "pack"))
        .collect();
    packs.sort();
    packs
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_handle_reads_its_own_writes_and_others_read_them_once_published() {
    let dir = TempDir::new().unwrap();
    let writer = cache(dir.path());
    write(&writer, 0..10);
    assert!((0..10).all(|i| reads_back(&writer, i)));
    let other = cache(dir.path());
    assert!(!reads_back(&other, 0));
    writer.publish().unwrap();
    let other = cache(dir.path());
    assert!((0..10).all(|i| reads_back(&other, i)));
    assert!(!reads_back(&other, 10));
    assert_eq!(packs(dir.path()).len(), 1);
}

#[test]
fn dropping_a_handle_publishes_it() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..3);
    let reader = cache(dir.path());
    assert!((0..3).all(|i| reads_back(&reader, i)));
}

// A record that does not read back whole misses, whether a byte of it flipped or the pack
// ends inside it, and the next write replaces it.
#[test]
fn a_damaged_record_misses_and_is_written_again() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..20);
    let pack = &packs(dir.path())[0];
    let mut bytes = fs::read(pack).unwrap();
    let len = bytes.len();
    bytes[len / 3] ^= 0x01;
    bytes.truncate(len - 10);
    fs::write(pack, &bytes).unwrap();

    let reader = cache(dir.path());
    let missed: Vec<usize> = (0..20).filter(|&i| !reads_back(&reader, i)).collect();
    assert_eq!(missed.len(), 2, "{missed:?}");
    write(&reader, missed.iter().copied());
    drop(reader);
    let reader = cache(dir.path());
    assert!((0..20).all(|i| reads_back(&reader, i)));
}

#[test]
fn an_unreadable_index_reads_as_empty_and_eviction_collects_its_packs() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..5);
    fs::write(dir.path().join(INDEX_NAME), b"not an index").unwrap();
    let reader = cache(dir.path());
    assert!(!reads_back(&reader, 0));
    assert_eq!(reader.info().unwrap().entries, 0);
    reader.evict().unwrap();
    assert_eq!(packs(dir.path()), [] as [std::path::PathBuf; 0]);
    write(&reader, 0..5);
    reader.publish().unwrap();
    assert!((0..5).all(|i| reads_back(&cache(dir.path()), i)));
}

// Many handles writing at once, in threads of one process, each publish into the one index:
// none loses another's entries, and an entry two of them wrote is indexed once.
#[test]
fn writer_threads_share_one_index() {
    let dir = TempDir::new().unwrap();
    std::thread::scope(|s| {
        for t in 0..8 {
            let dir = dir.path();
            s.spawn(move || {
                let handle = cache(dir);
                write(&handle, t * 50..t * 50 + 60);
                std::thread::scope(|inner| {
                    for part in 0..4 {
                        let handle = &handle;
                        let start = 1000 + t * 40 + part * 10;
                        inner.spawn(move || write(handle, start..start + 10));
                    }
                });
                handle.publish().unwrap();
            });
        }
    });
    let reader = cache(dir.path());
    let expected: Vec<usize> = (0..410).chain(1000..1320).collect();
    assert!(expected.iter().all(|&i| reads_back(&reader, i)));
    assert_eq!(reader.info().unwrap().entries, expected.len());
    assert_eq!(packs(dir.path()).len(), 8);
}

// The same across processes: each child is this test binary run as a writer of one batch,
// started together so their publishes contend for the lock.
#[test]
fn writer_processes_share_one_index() {
    const NAME: &str = "digest_cache::tests::writer_processes_share_one_index";
    if let Some((batch, dir)) = child_role() {
        let handle = cache(&dir);
        for round in 0..5 {
            let start = batch * 100 + round * 20;
            write(&handle, start..start + 25);
            handle.publish().unwrap();
        }
        return;
    }
    let dir = TempDir::new().unwrap();
    wait_all(spawn_children(NAME, dir.path(), 4));
    let reader = cache(dir.path());
    let expected: Vec<usize> = (0..405).collect();
    assert!(expected.iter().all(|&i| reads_back(&reader, i)));
    assert_eq!(reader.info().unwrap().entries, expected.len());
    assert_eq!(packs(dir.path()).len(), 20);
}

trait OutputSpawn {
    fn output_spawn(&mut self) -> std::process::Child;
}

impl OutputSpawn for Command {
    fn output_spawn(&mut self) -> std::process::Child {
        self.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }
}

fn hours_ago(hours: u64) -> SystemTime {
    SystemTime::now() - Duration::from_hours(hours)
}

// Past the cap, eviction keeps the most recently used entries within three quarters of it,
// and rewrites the packs that held what it dropped, so the files fit the cap again.
#[test]
fn eviction_keeps_the_most_recently_used_entries() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()).with_now(hours_ago(72)), 0..60);
    write(&cache(dir.path()).with_now(hours_ago(48)), 60..80);
    let reader = cache(dir.path());
    assert!((0..20).all(|i| reads_back(&reader, i)));
    drop(reader);

    let recent = TempDir::new().unwrap();
    write(&cache(recent.path()), (0..20).chain(60..80));
    let kept = cache(recent.path()).info().unwrap();
    let total = cache(dir.path()).info().unwrap();
    let cap = (kept.bytes..=2 * kept.bytes)
        .find(|c| c - c / 4 >= kept.bytes)
        .unwrap();
    assert!(total.bytes > cap);

    let capped = cache(dir.path()).with_max_bytes(cap);
    let evicted = capped.evict().unwrap();
    assert_eq!(evicted.entries, 40);
    assert_eq!(capped.info().unwrap(), kept);
    assert_eq!(total.entries - evicted.entries, kept.entries);
    let reader = cache(dir.path());
    assert!((0..20).chain(60..80).all(|i| reads_back(&reader, i)));
    assert!(!(20..60).any(|i| reads_back(&reader, i)));
    assert_eq!(packs(dir.path()).len(), 2);
}

#[test]
fn eviction_within_the_cap_leaves_every_pack() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..10);
    write(&cache(dir.path()), 10..20);
    let before = fs::read(dir.path().join(INDEX_NAME)).unwrap();
    assert_eq!(cache(dir.path()).evict().unwrap().entries, 0);
    assert_eq!(packs(dir.path()).len(), 2);
    assert_eq!(fs::read(dir.path().join(INDEX_NAME)).unwrap(), before);
}

// A long-lived handle publishing after every edit leaves a pack each time; eviction merges the
// smallest once there are too many, and every entry still reads back.
#[test]
fn eviction_merges_packs_past_the_limit() {
    let dir = TempDir::new().unwrap();
    let handle = cache(dir.path());
    for i in 0..=MAX_PACKS {
        write(&handle, [i]);
        handle.publish().unwrap();
    }
    assert_eq!(packs(dir.path()).len(), MAX_PACKS + 1);
    handle.evict().unwrap();
    assert_eq!(packs(dir.path()).len(), MAX_PACKS / 2);
    let reader = cache(dir.path());
    assert!((0..=MAX_PACKS).all(|i| reads_back(&reader, i)));
}

fn age(path: &Path, hours: u64) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(hours_ago(hours))
        .unwrap();
}

// A writer that crashed leaves its temporary pack, and one that crashed between renaming its
// pack and naming it in the index leaves a pack nothing names. Eviction collects both, but
// leaves a temporary file a live writer may still be filling.
#[test]
fn eviction_collects_what_crashed_writers_left() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..3);
    let abandoned = dir.path().join(".tmpcrashed");
    let live = dir.path().join(".tmplive");
    fs::write(&abandoned, b"partial").unwrap();
    fs::write(&live, b"partial").unwrap();
    age(&abandoned, 2);
    let orphan = dir.path().join(format!("{:032x}.pack", 7));
    fs::write(&orphan, b"records").unwrap();

    cache(dir.path()).evict().unwrap();
    assert!(!abandoned.exists() && !orphan.exists());
    assert!(live.exists());
    assert!((0..3).all(|i| reads_back(&cache(dir.path()), i)));
}

// The one-file-per-entry layout is read by nothing; its files count toward `info` until
// eviction or `clear` removes them, and nothing else in the directory is touched.
#[test]
fn entries_of_the_layout_before_packs_are_removed() {
    let dir = TempDir::new().unwrap();
    let digest = dir.path().join(key(1).to_hex().as_str());
    let pairs = dir.path().join(format!("{}.pairs", key(2).to_hex()));
    fs::write(&digest, b"old digest").unwrap();
    fs::write(&pairs, b"old pairs").unwrap();
    fs::write(dir.path().join("NOTES"), b"not deadhead's").unwrap();
    let info = cache(dir.path()).info().unwrap();
    assert_eq!((info.entries, info.pairs, info.bytes), (2, 1, 19));

    let evicted = cache(dir.path()).evict().unwrap();
    assert_eq!((evicted.entries, evicted.pairs, evicted.bytes), (2, 1, 19));
    assert_eq!(names(dir.path()), vec!["NOTES", LOCK_NAME]);

    fs::write(&digest, b"old digest").unwrap();
    write(&cache(dir.path()), 0..2);
    let cleared = cache(dir.path()).clear().unwrap();
    assert_eq!((cleared.entries, cleared.pairs), (3, 2));
    assert_eq!(names(dir.path()), vec!["NOTES", LOCK_NAME]);
}

// A warm read of an entry last used over an hour ago moves its use to now when the handle
// publishes, so eviction counts it as recent; a fresh one writes no index.
#[test]
fn a_read_refreshes_a_stale_entry_once() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()).with_now(hours_ago(3)), 0..2);
    let index = dir.path().join(INDEX_NAME);
    let stale = fs::read(&index).unwrap();
    assert!(reads_back(&cache(dir.path()), 0));
    let refreshed = fs::read(&index).unwrap();
    assert_ne!(refreshed, stale);
    assert!(reads_back(&cache(dir.path()), 0));
    assert_eq!(fs::read(&index).unwrap(), refreshed);
}

fn digest_key(seed: u8) -> DigestKey {
    DigestKey {
        content: blake3::hash(&[seed]),
        language: "julia".into(),
        dialect: None,
        queries: blake3::hash(b"queries"),
        config: 7,
        scripts: vec![blake3::hash(b"script")],
    }
}

// Every input a digest read names its entry, so changing any one of them misses: a scan
// never reads back a digest taken under another version, file, language, query set, config,
// script, rule set or pass set.
#[test]
fn the_entry_key_changes_with_every_input_a_digest_read() {
    let dir = TempDir::new().unwrap();
    let cache = cache(dir.path());
    let rules = ["cyclomatic", "todo_left"];
    let passes = vec!["fan_in".to_owned()];
    let entry = |cache: &DigestCache, key: &DigestKey, rules: &[&str], passes: &[String]| {
        cache.entry_key(key, rules.iter().copied(), passes)
    };
    let base = entry(&cache, &digest_key(0), &rules, &passes);
    assert_eq!(entry(&cache, &digest_key(0), &rules, &passes), base);

    let edits: [fn(&mut DigestKey); 6] = [
        |k| k.content = blake3::hash(b"edited"),
        |k| k.language = "python".into(),
        |k| k.queries = blake3::hash(b"edited"),
        |k| k.config = 8,
        |k| k.scripts = vec![blake3::hash(b"edited")],
        |k| k.scripts.clear(),
    ];
    for (i, edit) in edits.iter().enumerate() {
        let mut key = digest_key(0);
        edit(&mut key);
        assert_ne!(entry(&cache, &key, &rules, &passes), base, "edit {i}");
    }
    let key = digest_key(0);
    assert_ne!(entry(&cache, &key, &rules[..1], &passes), base, "rules");
    assert_ne!(entry(&cache, &key, &rules, &[]), base, "passes");
    let other = DigestCache::new(dir.path().to_owned()).with_version("0.0.0-other");
    assert_ne!(entry(&other, &key, &rules, &passes), base, "version");
}

/// Whether every entry `entries` names that `cache` reads back holds its own payload, and how
/// many read back: a damaged or missing entry misses, it is never served wrong.
fn hits_are_right(cache: &DigestCache, entries: impl IntoIterator<Item = usize>) -> usize {
    entries
        .into_iter()
        .filter(|&i| match cache.load_pairs(&key(i)) {
            Some(bytes) => {
                assert_eq!(bytes, payload(i), "entry {i} read back wrong");
                true
            }
            None => false,
        })
        .count()
}

// An index cut short anywhere, inside its header, inside a slot or one byte from the end, reads
// as empty: every entry misses, the scan writes them again, and eviction collects the packs
// the damaged index named.
#[test]
fn a_truncated_index_reads_as_empty() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..5);
    let index = dir.path().join(INDEX_NAME);
    let whole = fs::read(&index).unwrap();
    let cuts = [
        0,
        10,
        INDEX_HEADER_LEN,
        INDEX_HEADER_LEN + SLOT_LEN / 2,
        whole.len() - 1,
    ];
    for cut in cuts {
        fs::write(&index, &whole[..cut]).unwrap();
        let reader = cache(dir.path());
        assert_eq!(hits_are_right(&reader, 0..5), 0, "cut at {cut}");
        assert_eq!(reader.info().unwrap().entries, 0, "cut at {cut}");
    }
    let reader = cache(dir.path());
    reader.evict().unwrap();
    assert_eq!(packs(dir.path()), [] as [std::path::PathBuf; 0]);
    write(&reader, 0..5);
    reader.publish().unwrap();
    assert_eq!(hits_are_right(&cache(dir.path()), 0..5), 5);
}

// An index whose slots no longer match its checksum, or whose checksum is itself damaged,
// reads as empty rather than sending a read to the wrong offset.
#[test]
fn an_index_failing_its_checksum_reads_as_empty() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..5);
    let index = dir.path().join(INDEX_NAME);
    let whole = fs::read(&index).unwrap();
    let checksum = INDEX_HEADER_LEN - 1;
    let offset_field = INDEX_HEADER_LEN + 32 + 1 + 16;
    for at in [checksum, offset_field] {
        let mut bytes = whole.clone();
        bytes[at] ^= 0x01;
        fs::write(&index, &bytes).unwrap();
        let reader = cache(dir.path());
        assert_eq!(hits_are_right(&reader, 0..5), 0, "byte {at}");
        assert_eq!(reader.info().unwrap().entries, 0, "byte {at}");
    }
}

// A pack removed between runs leaves its entries named by the index: they miss, the next scan
// writes them again and its publish points the index at the new copies, and eviction drops the
// slots of the pack that is gone.
#[test]
fn an_index_naming_a_removed_pack_misses_its_entries() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..10);
    let first = packs(dir.path());
    write(&cache(dir.path()), 10..20);
    fs::remove_file(&first[0]).unwrap();

    let reader = cache(dir.path());
    assert_eq!(hits_are_right(&reader, 0..10), 0);
    assert_eq!(hits_are_right(&reader, 10..20), 10);
    assert_eq!(reader.take_notes(), [] as [super::CacheNote; 0]);
    assert_eq!(reader.info().unwrap().entries, 20);
    reader.evict().unwrap();
    assert_eq!(reader.info().unwrap().entries, 10);

    write(&reader, 0..10);
    reader.publish().unwrap();
    assert_eq!(hits_are_right(&cache(dir.path()), 0..20), 20);
}

// A pack removed while a scan reads: a pack the handle already opened still reads back, since
// packs are never changed in place, and one it had not opened misses.
#[test]
fn a_pack_removed_mid_scan_misses_only_what_was_not_yet_opened() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..10);
    write(&cache(dir.path()), 10..20);
    let reader = cache(dir.path());
    assert!(reads_back(&reader, 0));
    for pack in packs(dir.path()) {
        fs::remove_file(pack).unwrap();
    }
    assert_eq!(hits_are_right(&reader, 0..10), 10);
    assert_eq!(hits_are_right(&reader, 10..20), 0);
}

// A scan in another process reads the index without the lock, so a publish can find it open.
// The publish still replaces it, as it does on Unix.
#[test]
fn a_publish_replaces_an_index_another_reader_holds_open() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()), 0..10);
    let _held = fs::File::open(dir.path().join(INDEX_NAME)).unwrap();
    let writer = cache(dir.path());
    write(&writer, 10..20);
    writer.publish().unwrap();
    assert_eq!(hits_are_right(&cache(dir.path()), 0..20), 20);
}

// The same with eviction as the remover: one handle compacts every pack out from under a
// reader's snapshot, and the reader still never reads an entry back wrong.
#[test]
fn eviction_mid_scan_never_serves_a_wrong_entry() {
    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()).with_now(hours_ago(5)), 0..40);
    write(&cache(dir.path()), 40..80);
    let reader = cache(dir.path());
    assert!(reads_back(&reader, 40));
    let total = reader.info().unwrap().bytes;
    cache(dir.path()).with_max_bytes(total / 2).evict().unwrap();
    hits_are_right(&reader, 0..80);
    let after = cache(dir.path());
    assert_eq!(hits_are_right(&after, 0..80), after.info().unwrap().entries);
}

// A pack cut inside a record's header, inside its payload, or to nothing: the records the cut
// reaches miss, the rest read back, and eviction drops the slots that run past the pack's end,
// so their phantom bytes never count against the cap.
#[test]
fn a_truncated_pack_record_misses_and_eviction_drops_it() {
    let lens: Vec<u64> = (0..10)
        .map(|i| (HEADER_LEN + payload(i).len()) as u64)
        .collect();
    let start = |i: usize| lens[..i].iter().sum::<u64>();
    let cuts = [
        (start(9) + 10, 9),
        (start(8) + HEADER_LEN as u64 + 2, 8),
        (0, 0),
    ];
    for (cut, intact) in cuts {
        let dir = TempDir::new().unwrap();
        let handle = cache(dir.path());
        write(&handle, 0..10);
        handle.publish().unwrap();
        let pack = &packs(dir.path())[0];
        fs::File::options()
            .write(true)
            .open(pack)
            .unwrap()
            .set_len(cut)
            .unwrap();
        let reader = cache(dir.path());
        assert_eq!(hits_are_right(&reader, 0..10), intact, "cut at {cut}");

        cache(dir.path()).evict().unwrap();
        let after = cache(dir.path());
        assert_eq!(after.info().unwrap().entries, intact, "cut at {cut}");
        assert_eq!(hits_are_right(&after, 0..10), intact, "cut at {cut}");
    }
}

const WRITER_DIR: &str = "DEADHEAD_TEST_PACK_WRITER_DIR";
const ROLE: &str = "DEADHEAD_TEST_PACK_ROLE";

/// Runs the test `name` of this binary in `n` child processes started together, child `i`
/// seeing `ROLE` set to `i` and the cache directory in `WRITER_DIR`.
fn spawn_children(name: &str, dir: &Path, n: usize) -> Vec<std::process::Child> {
    let exe = std::env::current_exe().unwrap();
    (0..n)
        .map(|i| {
            Command::new(&exe)
                .args(["--exact", name, "--test-threads=1"])
                .env(WRITER_DIR, dir)
                .env(ROLE, i.to_string())
                .output_spawn()
        })
        .collect()
}

/// The child's role and cache directory, when this run is a child of [`spawn_children`].
fn child_role() -> Option<(usize, PathBuf)> {
    let role = std::env::var(ROLE).ok()?.parse().ok()?;
    Some((role, PathBuf::from(std::env::var_os(WRITER_DIR)?)))
}

fn wait_all(children: Vec<std::process::Child>) {
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

fn temporaries(dir: &Path) -> Vec<String> {
    names(dir)
        .into_iter()
        .filter(|n| n.starts_with(TEMP_PREFIX))
        .collect()
}

/// Whether every slot the index at `dir` holds reads back, right, through a fresh handle.
fn every_indexed_entry_reads_back(dir: &Path, entries: std::ops::Range<usize>) {
    let reader = cache(dir);
    assert_eq!(
        hits_are_right(&reader, entries),
        reader.info().unwrap().entries
    );
}

// `cache clear` in one process while scans in others write, read and publish: no writer
// panics or reads an entry back wrong, a publish the clear overtook fails rather than naming
// a pack it removed, and what is left afterwards is consistent and clears to nothing.
#[test]
fn clear_racing_scans_in_other_processes() {
    const NAME: &str = "digest_cache::tests::clear_racing_scans_in_other_processes";
    if let Some((role, dir)) = child_role() {
        for round in 0..30 {
            let handle = cache(&dir);
            let start = role * 1000 + round * 10;
            hits_are_right(&handle, start.saturating_sub(10)..start + 10);
            write(&handle, start..start + 10);
            hits_are_right(&handle, start..start + 10);
            let _ = handle.publish();
        }
        return;
    }
    let dir = TempDir::new().unwrap();
    let mut children = spawn_children(NAME, dir.path(), 3);
    while !children.iter_mut().all(|c| c.try_wait().unwrap().is_some()) {
        cache(dir.path()).clear().unwrap();
        hits_are_right(&cache(dir.path()), 0..3000);
    }
    wait_all(children);
    every_indexed_entry_reads_back(dir.path(), 0..3000);
    cache(dir.path()).clear().unwrap();
    assert_eq!(names(dir.path()), vec![LOCK_NAME]);
}

// The same race between threads of one process, where a scan handle's temporary pack is
// removed under it: its writes still read back to it, and its publish fails without effect.
#[test]
fn clear_racing_a_scan_in_another_thread() {
    let dir = TempDir::new().unwrap();
    let scan = cache(dir.path());
    write(&scan, 0..10);
    cache(dir.path()).clear().unwrap();
    assert_eq!(hits_are_right(&scan, 0..10), 10);
    write(&scan, 10..20);
    assert_eq!(hits_are_right(&scan, 0..20), 20);
    assert!(scan.publish().is_err());
    every_indexed_entry_reads_back(dir.path(), 0..20);
    assert_eq!(temporaries(dir.path()), [] as [std::string::String; 0]);

    std::thread::scope(|s| {
        for t in 0..2 {
            let dir = dir.path();
            s.spawn(move || {
                for round in 0..20 {
                    let handle = cache(dir);
                    let start = t * 1000 + round * 10;
                    write(&handle, start..start + 10);
                    hits_are_right(&handle, start..start + 10);
                    let _ = handle.publish();
                }
            });
        }
        for _ in 0..20 {
            cache(dir.path()).clear().unwrap();
        }
    });
    every_indexed_entry_reads_back(dir.path(), 0..2000);
}

// Eviction at the cap in one process while others publish fresh entries: every entry a
// publish completed and eviction had no reason to drop is still indexed and reads back, and
// the cache ends within its cap with no temporary file left.
#[test]
fn eviction_while_other_processes_publish() {
    const NAME: &str = "digest_cache::tests::eviction_while_other_processes_publish";
    if let Some((role, dir)) = child_role() {
        let handle = cache(&dir);
        for round in 0..10 {
            let start = 10_000 + role * 100 + round * 10;
            write(&handle, start..start + 10);
            handle.publish().unwrap();
        }
        return;
    }
    let fresh: Vec<usize> = (0..3)
        .flat_map(|r| 10_000 + r * 100..10_100 + r * 100)
        .collect();
    let measure = TempDir::new().unwrap();
    for chunk in fresh.chunks(10) {
        write(&cache(measure.path()), chunk.iter().copied());
    }
    let kept = cache(measure.path()).info().unwrap().bytes;
    let cap = (kept..=2 * kept).find(|c| c - c / 4 >= kept).unwrap();

    let dir = TempDir::new().unwrap();
    write(&cache(dir.path()).with_now(hours_ago(72)), 0..600);
    assert!(cache(dir.path()).info().unwrap().bytes > cap);
    let children = spawn_children(NAME, dir.path(), 3);
    for _ in 0..30 {
        cache(dir.path()).with_max_bytes(cap).evict().unwrap();
        let unrefreshing = cache(dir.path()).with_now(hours_ago(72));
        hits_are_right(&unrefreshing, (0..600).chain(fresh.iter().copied()));
    }
    wait_all(children);
    cache(dir.path()).with_max_bytes(cap).evict().unwrap();

    let reader = cache(dir.path());
    assert!(fresh.iter().all(|&i| reads_back(&reader, i)));
    assert!(reader.info().unwrap().bytes <= cap);
    assert_eq!(temporaries(dir.path()), [] as [std::string::String; 0]);
    assert!(packs(dir.path()).len() <= MAX_PACKS);
}

// Processes publishing at once, every one writing the same shared entries beside its own:
// the index names each entry once and every one reads back, and the duplicate records the
// losing writers left are compacted away once the cache passes its cap, not kept for good.
#[test]
fn overlapping_publishers_keep_every_entry_and_shed_duplicates() {
    const NAME: &str =
        "digest_cache::tests::overlapping_publishers_keep_every_entry_and_shed_duplicates";
    if let Some((role, dir)) = child_role() {
        for round in 0..4 {
            let handle = cache(&dir);
            write(
                &handle,
                (0..50).chain(1000 + role * 10 + round..1001 + role * 10 + round),
            );
            handle.publish().unwrap();
        }
        return;
    }
    let dir = TempDir::new().unwrap();
    wait_all(spawn_children(NAME, dir.path(), 4));
    let expected: Vec<usize> = (0..50)
        .chain((0..4).flat_map(|r| 1000 + r * 10..1004 + r * 10))
        .collect();
    let reader = cache(dir.path());
    assert!(expected.iter().all(|&i| reads_back(&reader, i)));
    let before = reader.info().unwrap();
    assert_eq!(before.entries, expected.len());

    let single = TempDir::new().unwrap();
    write(&cache(single.path()), expected.iter().copied());
    let live = cache(single.path()).info().unwrap().bytes;
    assert!(before.bytes > 4 * live, "{} vs {live}", before.bytes);
    let cap = 2 * live;
    cache(dir.path()).with_max_bytes(cap).evict().unwrap();
    let after = cache(dir.path());
    assert!(expected.iter().all(|&i| reads_back(&after, i)));
    assert_eq!(after.info().unwrap().entries, expected.len());
    assert!(after.info().unwrap().bytes <= cap);
}
