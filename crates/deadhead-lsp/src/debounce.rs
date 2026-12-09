//! When a burst of edits is quiet enough to analyse. Time is passed in, never read, so the
//! tests drive it with a fake clock.

use std::time::{Duration, Instant};

/// A trailing debounce: each event pushes the deadline to `delay` after it, but never past
/// `delay * MAX_WAIT_FACTOR` after the first event of the burst, so a stream of events that
/// never pauses (a build writing files) still gets analysed.
pub struct Debounce {
    delay: Duration,
    first: Option<Instant>,
    deadline: Option<Instant>,
}

const MAX_WAIT_FACTOR: u32 = 10;

impl Debounce {
    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            first: None,
            deadline: None,
        }
    }

    /// Records an event at `now`.
    pub fn touch(&mut self, now: Instant) {
        let first = *self.first.get_or_insert(now);
        let cap = first + self.delay * MAX_WAIT_FACTOR;
        self.deadline = Some((now + self.delay).min(cap));
    }

    /// When the pending burst is due, `None` with nothing pending.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Whether the pending burst is due at `now`; a burst that is due is taken, and the
    /// next event starts a new one.
    pub fn take_due(&mut self, now: Instant) -> bool {
        if self.deadline.is_some_and(|d| d <= now) {
            self.first = None;
            self.deadline = None;
            return true;
        }
        false
    }

    /// Takes the pending burst whether due or not, as a request that must see every edit
    /// does.
    pub fn flush(&mut self) -> bool {
        self.first = None;
        self.deadline.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn nothing_is_due_until_the_delay_passes_after_the_last_event() {
        let t0 = Instant::now();
        let mut d = Debounce::new(300 * MS);
        assert!(!d.take_due(t0 + 10_000 * MS));
        d.touch(t0);
        d.touch(t0 + 200 * MS);
        assert!(!d.take_due(t0 + 499 * MS));
        assert!(d.take_due(t0 + 500 * MS));
        assert!(!d.take_due(t0 + 600 * MS));
    }

    #[test]
    fn a_burst_that_never_pauses_is_due_at_the_cap() {
        let t0 = Instant::now();
        let mut d = Debounce::new(300 * MS);
        for i in 0..20 {
            d.touch(t0 + i * 200 * MS);
        }
        assert_eq!(d.deadline(), Some(t0 + 3000 * MS));
        assert!(d.take_due(t0 + 3000 * MS));
        d.touch(t0 + 4000 * MS);
        assert_eq!(d.deadline(), Some(t0 + 4300 * MS));
    }

    #[test]
    fn a_zero_delay_is_due_at_once_and_flush_takes_a_pending_burst() {
        let t0 = Instant::now();
        let mut d = Debounce::new(Duration::ZERO);
        d.touch(t0);
        assert!(d.take_due(t0));
        let mut d = Debounce::new(300 * MS);
        assert!(!d.flush());
        d.touch(t0);
        assert!(d.flush());
        assert_eq!(d.deadline(), None);
    }
}
