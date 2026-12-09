//! The line-range vocabulary a diff scope is expressed in. Reading a revision into these
//! ranges is `deadhead-git`'s job and is tested there.

use deadhead_core::{coalesce_lines, in_ranges, intersects};

#[test]
fn coalesce_lines_merges_runs_and_drops_duplicates() {
    assert_eq!(
        coalesce_lines(&[5, 1, 2, 3, 3, 9, 10]),
        vec![1..=3, 5..=5, 9..=10]
    );
}

#[test]
fn coalesce_lines_of_nothing_is_empty() {
    assert_eq!(
        coalesce_lines(&[]),
        [] as [std::ops::RangeInclusive<usize>; 0]
    );
}

#[test]
fn in_ranges_reads_inclusive_bounds() {
    let ranges = vec![2..=4, 10..=10];
    assert!(in_ranges(&ranges, 2));
    assert!(in_ranges(&ranges, 4));
    assert!(in_ranges(&ranges, 10));
    assert!(!in_ranges(&ranges, 5));
    assert!(!in_ranges(&[], 1));
}

#[test]
fn intersects_reads_any_overlap_with_a_span() {
    let ranges = vec![5..=6];
    assert!(intersects(&ranges, 1, 5));
    assert!(intersects(&ranges, 6, 9));
    assert!(intersects(&ranges, 1, 9));
    assert!(!intersects(&ranges, 1, 4));
    assert!(!intersects(&ranges, 7, 9));
}
