//! A time limit on every script callback. One thread watches each Lua state's running call.
//! Past the limit it sets a hook that raises an error at the next instruction the
//! interpreter runs, and the call fails as any script error does. LuaJIT never runs a hook
//! inside compiled code, so a call still running a grace period later is stuck in a trace
//! nothing can interrupt, and the watchdog ends the process with an error instead of letting
//! the scan hang.

use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mlua::ffi::{self, lua_Debug, lua_State};

/// The environment variable that sets every callback's limit, in seconds.
pub const TIMEOUT_ENV: &str = "DEADHEAD_SCRIPT_TIMEOUT";

/// The limit on a per-file callback, `measure` or `test`, or loading a script.
const FILE_LIMIT: Duration = Duration::from_mins(1);
/// The limit on a corpus pass's `run`, which reads the whole corpus in one call.
const CORPUS_LIMIT: Duration = Duration::from_mins(10);
/// How long a call may outlast the hook before the watchdog gives up on it.
const GRACE: Duration = Duration::from_secs(5);

/// What a callback reads: one file or the whole corpus.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Reach {
    File,
    Corpus,
}

impl Reach {
    /// This reach's limit: `DEADHEAD_SCRIPT_TIMEOUT` when set to a positive number of seconds.
    pub(crate) fn limit(self) -> Duration {
        static SET: LazyLock<Option<Duration>> = LazyLock::new(|| {
            let value = std::env::var(TIMEOUT_ENV).ok()?;
            let limit = value
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(|s| Duration::try_from_secs_f64(s).ok())
                .filter(|d| !d.is_zero());
            if limit.is_none() {
                eprintln!(
                    "warning: ignoring {TIMEOUT_ENV}={value}: not a positive number of seconds"
                );
            }
            limit
        });
        SET.unwrap_or(match self {
            Self::File => FILE_LIMIT,
            Self::Corpus => CORPUS_LIMIT,
        })
    }
}

/// One Lua state as the watchdog sees it.
pub(crate) struct Slot {
    /// Set only through `lua_sethook`, the one LuaJIT call documented as safe from outside
    /// the thread running the state, as a signal handler calls it.
    state: *mut lua_State,
    running: Mutex<Option<Call>>,
}

// SAFETY: another thread reads `state` only to pass it to `lua_sethook`, under `running`'s
// lock while a call is in flight; everything else happens on the state's own thread.
unsafe impl Send for Slot {}
// SAFETY: as above.
unsafe impl Sync for Slot {}

struct Call {
    started: Instant,
    limit: Duration,
    script: Arc<str>,
    function: &'static str,
    /// When the watchdog set the hook, if it has.
    stopped: Option<Instant>,
}

/// A call past its limit, reported by [`Slot::finish`].
#[derive(Debug)]
pub(crate) struct Overrun {
    pub limit: Duration,
}

impl Slot {
    /// Watches `state`, which must outlive the slot's registration with the watchdog.
    pub(crate) fn watch(state: *mut lua_State) -> Arc<Self> {
        let slot = Arc::new(Self {
            state,
            running: Mutex::new(None),
        });
        lock(&WATCHDOG.slots).push(Arc::clone(&slot));
        slot
    }

    /// Stops watching, before the state closes.
    pub(crate) fn unwatch(self: &Arc<Self>) {
        lock(&WATCHDOG.slots).retain(|s| !Arc::ptr_eq(s, self));
    }

    /// Starts timing a call of `function` from `script`.
    pub(crate) fn start(&self, reach: Reach, script: Arc<str>, function: &'static str) {
        *lock(&self.running) = Some(Call {
            started: Instant::now(),
            limit: reach.limit(),
            script,
            function,
            stopped: None,
        });
    }

    /// Ends the call [`Self::start`] timed, removing the hook if the watchdog set one, so it
    /// never fires in a later call. Returns the overrun when the watchdog stopped the call.
    pub(crate) fn finish(&self) -> Option<Overrun> {
        let call = lock(&self.running).take()?;
        call.stopped?;
        // SAFETY: on the state's own thread, with no Lua code running.
        unsafe { ffi::lua_sethook(self.state, None, 0, 0) };
        Some(Overrun { limit: call.limit })
    }

    /// Sets the hook on a call past its limit, and ends the process on one the hook has not
    /// stopped within the grace period.
    fn check(&self, now: Instant) {
        let mut running = lock(&self.running);
        let Some(call) = running.as_mut() else {
            return;
        };
        match call.stopped {
            None if now.duration_since(call.started) >= call.limit => {
                // SAFETY: the call holds the state, which outlives it, and `lua_sethook` is
                // safe while another thread runs the state; the lock keeps `finish` from
                // clearing the hook before it is set.
                unsafe {
                    ffi::lua_sethook(
                        self.state,
                        Some(stop),
                        ffi::LUA_MASKCALL | ffi::LUA_MASKRET | ffi::LUA_MASKCOUNT,
                        1,
                    );
                };
                call.stopped = Some(now);
            }
            Some(at) if now.duration_since(at) >= GRACE.min(call.limit) => {
                eprintln!(
                    "error: `{}` in script {} ran past the {} limit on a script callback and \
                     could not be interrupted; set {TIMEOUT_ENV} to raise the limit",
                    call.function,
                    call.script,
                    seconds(call.limit)
                );
                std::process::exit(1);
            }
            _ => {}
        }
    }
}

/// `limit` as `60 s` or `0.5 s`.
pub(crate) fn seconds(limit: Duration) -> String {
    format!("{} s", limit.as_secs_f64())
}

/// The hook: clears itself and raises an error in the running call.
unsafe extern "C-unwind" fn stop(state: *mut lua_State, _: *mut lua_Debug) {
    // SAFETY: LuaJIT calls the hook on the state's own thread, where raising is allowed.
    unsafe {
        ffi::lua_sethook(state, None, 0, 0);
        ffi::lua_pushstring(state, c"script stopped at its time limit".as_ptr());
        ffi::lua_error(state);
    }
}

struct Watchdog {
    slots: Mutex<Vec<Arc<Slot>>>,
}

static WATCHDOG: LazyLock<Watchdog> = LazyLock::new(|| {
    std::thread::Builder::new()
        .name("deadhead-lua-watchdog".into())
        .spawn(tick)
        .expect("spawning the script watchdog thread");
    Watchdog {
        slots: Mutex::new(Vec::new()),
    }
});

/// Checks every slot, as often as the shortest limit needs.
fn tick() -> ! {
    let every = (Reach::File.limit().min(GRACE) / 4)
        .clamp(Duration::from_millis(10), Duration::from_secs(1));
    loop {
        std::thread::sleep(every);
        let slots = lock(&WATCHDOG.slots).clone();
        let now = Instant::now();
        for slot in &slots {
            slot.check(now);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
