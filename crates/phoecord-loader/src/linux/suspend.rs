//! Every other thread of the client held still around a patch, on Linux (task 3.4.3).
//!
//! Windows has `SuspendThread` and `GetThreadContext`; Linux has neither for threads of one's own
//! process. The same effect: each other thread (`/proc/self/task`) is sent a real-time signal with
//! `tgkill`; its handler records the thread's id and instruction pointer, then spins until the
//! round is released. Once every thread signalled has checked in, no thread runs client code, and
//! [`Suspended::any_inside`] can tell whether one was stopped inside a patch site, exactly as on
//! Windows (`hook::Suspended`).
//!
//! - The signal is a real-time one nobody handles (default disposition) when the first round
//!   runs; the handler stays installed afterwards, since a late copy of the signal reaching a
//!   default disposition would end the process. Outside a round it returns at once.
//! - A thread that blocks the signal (its `SigBlk` in `/proc`) is left running: it would never
//!   take it, and such threads (drivers, helpers) run none of the UI code the hooks patch. They
//!   are named for the log ([`left_running`]); the main thread, which runs the UI, never is. A
//!   thread that exits mid-round is not waited for. A thread seen blocking it is read again a
//!   few times first, since glibc blocks every signal for a moment around `pthread_create`.
//! - A thread that does not check in within [`ARRIVAL`] fails the round: the others are released
//!   and the error names it ([`HookError::Stuck`]); `hook::while_suspended` tries again a few
//!   times with a growing pause.
//! - The handler only touches atomics and makes `gettid` / `sched_yield` system calls, all of them
//!   async-signal-safe; it saves and restores `errno`.
//! - Nothing in the window may wait for a lock a stopped thread could hold, `malloc`'s included:
//!   [`super::detour`] prepares everything (the trampoline, the protection to put back) before,
//!   and its patch is two `mprotect` calls and a 5-byte copy.

use crate::hook::HookError;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Most threads one round records; a client with more fails the round instead of guessing.
const MAX_THREADS: usize = 2048;
/// How long the stopping thread waits for every other one to check in, per attempt
/// (`hook::while_suspended` tries again).
const ARRIVAL: Duration = Duration::from_millis(500);
/// How long it waits for them to leave the handler once released.
const DEPARTURE: Duration = Duration::from_millis(500);

/// The round in progress, or the last one; 0 before the first.
static ROUND: AtomicU64 = AtomicU64::new(0);
/// The last round released: a handler of a round at or below it returns.
static RELEASED: AtomicU64 = AtomicU64::new(0);
/// Slots taken this round.
static ARRIVED: AtomicUsize = AtomicUsize::new(0);
/// Handlers that left this round.
static DEPARTED: AtomicUsize = AtomicUsize::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const NO_TID: AtomicI32 = AtomicI32::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const NO_IP: AtomicU64 = AtomicU64::new(0);
/// Per slot: the thread that took it (written last, so its instruction pointer is visible).
static TIDS: [AtomicI32; MAX_THREADS] = [NO_TID; MAX_THREADS];
static IPS: [AtomicU64; MAX_THREADS] = [NO_IP; MAX_THREADS];

fn gettid() -> i32 {
    // SAFETY: `gettid` takes no arguments and cannot fail.
    unsafe { libc::syscall(libc::SYS_gettid) as i32 }
}

/// The instruction pointer the interrupted thread will return to.
///
/// # Safety
/// `ctx` is the `ucontext_t` the kernel handed a `SA_SIGINFO` handler.
#[cfg(target_arch = "x86_64")]
unsafe fn interrupted_ip(ctx: *mut libc::c_void) -> u64 {
    // SAFETY: forwarded: a valid `ucontext_t` for the duration of the handler.
    unsafe { (*ctx.cast::<libc::ucontext_t>()).uc_mcontext.gregs[libc::REG_RIP as usize] as u64 }
}

#[cfg(not(target_arch = "x86_64"))]
unsafe fn interrupted_ip(_ctx: *mut libc::c_void) -> u64 {
    0
}

extern "C" fn on_signal(_sig: libc::c_int, _info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    // SAFETY: `__errno_location` returns this thread's `errno`, valid for the thread's life.
    let errno = unsafe { libc::__errno_location() };
    // SAFETY: as above.
    let saved = unsafe { *errno };
    let round = ROUND.load(Ordering::Acquire);
    if round != 0 && RELEASED.load(Ordering::Acquire) < round {
        let slot = ARRIVED.fetch_add(1, Ordering::AcqRel);
        if slot < MAX_THREADS {
            // SAFETY: the kernel hands an `SA_SIGINFO` handler its `ucontext_t`.
            IPS[slot].store(unsafe { interrupted_ip(ctx) }, Ordering::Relaxed);
            TIDS[slot].store(gettid(), Ordering::Release);
        }
        while RELEASED.load(Ordering::Acquire) < round {
            std::hint::spin_loop();
            // SAFETY: plain system call, async-signal-safe.
            unsafe { libc::sched_yield() };
        }
        DEPARTED.fetch_add(1, Ordering::AcqRel);
    }
    // SAFETY: as above.
    unsafe { *errno = saved };
}

/// The signal the rounds use, its handler installed on first use; `None` when every candidate
/// is taken by the client.
fn signal() -> Option<libc::c_int> {
    static SIGNAL: OnceLock<Option<libc::c_int>> = OnceLock::new();
    *SIGNAL.get_or_init(|| {
        // glibc keeps the first real-time signals for itself; the next ones are free for use.
        let (low, high) = (libc::SIGRTMIN() + 3, libc::SIGRTMAX() - 1);
        (low..=high).rev().find(|&sig| {
            // SAFETY: `sigaction` with a null new action only reads the current one into `old`,
            // a zeroed plain-data struct.
            let free = unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(sig, std::ptr::null(), &mut old) == 0
                    && old.sa_sigaction == libc::SIG_DFL
            };
            free && install(sig)
        })
    })
}

fn install(sig: libc::c_int) -> bool {
    // SAFETY: `act` is fully initialised: the handler has the `SA_SIGINFO` signature, every other
    // signal is blocked while it runs (no nested handler on a stopped thread), and interrupted
    // system calls restart.
    unsafe {
        let mut act: libc::sigaction = std::mem::zeroed();
        let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
            on_signal;
        act.sa_sigaction = handler as libc::sighandler_t;
        act.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigfillset(&mut act.sa_mask);
        libc::sigaction(sig, &act, std::ptr::null_mut()) == 0
    }
}

/// What `/proc/self/task/<tid>/status` says of a thread: its name, its state letter, and its
/// blocked and ignored signal masks.
struct Status {
    name: String,
    state: char,
    blocked: u64,
}

fn status(tid: i32) -> Option<Status> {
    let text = std::fs::read_to_string(format!("/proc/self/task/{tid}/status")).ok()?;
    parse_status(&text)
}

fn parse_status(text: &str) -> Option<Status> {
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
    };
    Some(Status {
        name: field("Name:").unwrap_or("?").to_string(),
        state: field("State:")?.chars().next()?,
        blocked: u64::from_str_radix(field("SigBlk:")?, 16).ok()?,
    })
}

/// Whether `mask` (a `SigBlk` / `SigIgn` word) holds `sig`.
fn masks(mask: u64, sig: libc::c_int) -> bool {
    (1..=64).contains(&sig) && mask & (1 << (sig - 1)) != 0
}

/// Every other live thread of this process that can be stopped, and a note on the ones that
/// cannot: a thread that blocks the round's signal (driver and helper threads often block every
/// signal) is left running, since it never takes the signal and runs none of the client's UI
/// code a hook patches; one that is exiting is not waited for. Read before the round, so the
/// window allocates nothing for it. A thread that vanishes while the folder is read is skipped.
fn other_threads(sig: libc::c_int) -> Result<(Vec<i32>, Vec<String>), HookError> {
    let me = gettid();
    // SAFETY: plain system call.
    let main = unsafe { libc::getpid() };
    let mut stop = Vec::new();
    let mut left = Vec::new();
    let dir = std::fs::read_dir("/proc/self/task")
        .map_err(|e| HookError::Stuck(format!("cannot list /proc/self/task: {e}")))?;
    for e in dir.flatten() {
        let Some(tid) = e.file_name().to_str().and_then(|t| t.parse::<i32>().ok()) else {
            continue;
        };
        if tid == me {
            continue;
        }
        match settled_status(tid, sig) {
            // Gone already.
            None => {}
            Some(st) if matches!(st.state, 'Z' | 'X') => {}
            // The main thread runs the client's UI, the code the hooks patch: never left running.
            Some(st) if masks(st.blocked, sig) && tid == main => {
                return Err(HookError::Stuck(
                    "the main thread blocks the stop signal".into(),
                ));
            }
            Some(st) if masks(st.blocked, sig) => left.push(format!("{tid} ({})", st.name)),
            Some(_) => stop.push(tid),
        }
    }
    Ok((stop, left))
}

/// How many times a thread that blocks the round's signal is read again before it is left
/// running, and the pause between reads.
const BLOCK_RECHECKS: u32 = 5;
const BLOCK_RECHECK_PAUSE: Duration = Duration::from_millis(1);

/// A thread's status, read again a few times while it blocks `sig`: glibc blocks every signal in
/// a thread for the moment it spends in `pthread_create` (and in the new thread until its start
/// routine runs), which must not leave it running or, for the main thread, fail the round.
fn settled_status(tid: i32, sig: libc::c_int) -> Option<Status> {
    let mut st = status(tid)?;
    for _ in 0..BLOCK_RECHECKS {
        if !masks(st.blocked, sig) {
            break;
        }
        std::thread::sleep(BLOCK_RECHECK_PAUSE);
        st = status(tid)?;
    }
    Some(st)
}

/// Whether thread `tid` of this process still exists: signal 0 checks without sending, and
/// allocates nothing.
fn alive(tid: i32) -> bool {
    // SAFETY: plain system calls; signal 0 only checks that the thread exists.
    unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, 0) == 0 }
}

/// The threads the last round left running because they block its signal, for the log.
static LEFT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The threads the last round left running (they block its signal), as `tid (name)`.
pub fn left_running() -> Vec<String> {
    LEFT.lock().map(|l| l.clone()).unwrap_or_default()
}

/// All other threads of this process held in the handler; released on drop.
pub(crate) struct Suspended {
    round: u64,
    tids: Vec<i32>,
}

impl Suspended {
    /// Stops every other thread. Fails, with every thread running again, when one cannot be
    /// signalled or does not check in.
    pub(crate) fn all_other_threads() -> Result<Suspended, HookError> {
        let sig = signal().ok_or(HookError::Stuck("no free real-time signal".into()))?;
        let (candidates, left) = other_threads(sig)?;
        if candidates.len() > MAX_THREADS {
            return Err(HookError::Stuck(format!("{} threads", candidates.len())));
        }
        if let Ok(mut l) = LEFT.lock() {
            *l = left;
        }
        let round = ROUND.load(Ordering::Acquire) + 1;
        for t in &TIDS {
            t.store(0, Ordering::Relaxed);
        }
        ARRIVED.store(0, Ordering::Release);
        DEPARTED.store(0, Ordering::Release);
        ROUND.store(round, Ordering::Release);
        let mut guard = Suspended {
            round,
            tids: Vec::with_capacity(candidates.len()),
        };
        // SAFETY: plain system call.
        let pid = unsafe { libc::getpid() };
        for tid in candidates {
            // SAFETY: `tgkill` to a thread of our own process with the signal whose handler is
            // installed; a thread that exited meanwhile gives `ESRCH` and is skipped.
            let r = unsafe { libc::syscall(libc::SYS_tgkill, pid, tid, sig) };
            if r == 0 {
                guard.tids.push(tid);
            } else if std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
                drop(guard);
                return Err(HookError::Stuck(format!("tgkill {tid} refused")));
            }
        }
        let until = Instant::now() + ARRIVAL;
        loop {
            // A thread that exited after the signal was sent never checks in: not waited for.
            guard.tids.retain(|&t| alive(t));
            if guard.all_in() {
                return Ok(guard);
            }
            if Instant::now() >= until {
                break;
            }
            std::thread::yield_now();
        }
        // Released first: what follows allocates and reads files.
        let missing = guard.missing();
        drop(guard);
        let named: Vec<String> = missing
            .iter()
            .map(|&t| match status(t) {
                Some(st) => format!("{t} ({}, state {})", st.name, st.state),
                None => format!("{t} (gone)"),
            })
            .collect();
        Err(HookError::Stuck(format!(
            "thread(s) did not stop within {} ms: {}",
            ARRIVAL.as_millis(),
            named.join(", ")
        )))
    }

    /// The signalled threads that have not checked in. Allocates: call it outside the window or
    /// right before releasing it.
    fn missing(&self) -> Vec<i32> {
        let n = self.slots();
        self.tids
            .iter()
            .copied()
            .filter(|&t| !TIDS[..n].iter().any(|s| s.load(Ordering::Acquire) == t))
            .collect()
    }

    fn slots(&self) -> usize {
        ARRIVED.load(Ordering::Acquire).min(MAX_THREADS)
    }

    fn all_in(&self) -> bool {
        let n = self.slots();
        self.tids
            .iter()
            .all(|&t| TIDS[..n].iter().any(|s| s.load(Ordering::Acquire) == t))
    }

    /// True if any stopped thread is executing within `span` bytes after one of `sites`.
    pub(crate) fn any_inside(&self, sites: &[usize], span: usize) -> bool {
        let n = self.slots();
        (0..n).any(|i| {
            let tid = TIDS[i].load(Ordering::Acquire);
            if !self.tids.contains(&tid) {
                return false;
            }
            let ip = IPS[i].load(Ordering::Relaxed) as usize;
            sites.iter().any(|&s| ip >= s && ip < s + span)
        })
    }
}

impl Drop for Suspended {
    fn drop(&mut self) {
        RELEASED.store(self.round, Ordering::Release);
        // Waits for the handlers to leave, so the next round's reset never races one of them.
        let arrived = self.slots();
        let until = Instant::now() + DEPARTURE;
        while DEPARTED.load(Ordering::Acquire) < arrived && Instant::now() < until {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    /// A round, tried again a few times as `hook::while_suspended` does: the test harness's own
    /// threads come and go.
    fn hold() -> Result<Suspended, HookError> {
        let mut last = None;
        for _ in 0..3 {
            match Suspended::all_other_threads() {
                Ok(s) => return Ok(s),
                Err(e) => last = Some(e),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(last.expect("tried at least once"))
    }

    #[test]
    fn a_thread_s_status_and_masks_read() {
        let st = parse_status(
            "Name:\tGFX worker\nUmask:\t0022\nState:\tS (sleeping)\nSigBlk:\tfffffffe7ffbfeff\n",
        )
        .unwrap();
        assert_eq!(st.name, "GFX worker");
        assert_eq!(st.state, 'S');
        assert!(masks(st.blocked, 60), "every real-time signal blocked");
        assert!(!masks(0, 60));
        assert!(!masks(u64::MAX, 0));
        assert!(parse_status("Name:\tx\n").is_none());
    }

    /// A thread that blocks the round's signal is left running instead of failing the round.
    #[test]
    fn a_thread_blocking_the_signal_is_left_running() {
        let _serial = crate::hook::serial();
        let sig = signal().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let blocker = std::thread::spawn(move || {
            // SAFETY: a local signal set, blocking one signal on this thread only.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, sig);
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            }
            tx.send(gettid()).unwrap();
            while !stop2.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let tid = rx.recv().unwrap();
        let held = hold().expect("the blocker does not fail the round");
        drop(held);
        assert!(
            left_running()
                .iter()
                .any(|l| l.starts_with(&tid.to_string()))
        );
        stop.store(true, Ordering::Relaxed);
        blocker.join().unwrap();
    }

    /// Busy threads stop and go on; the counter does not move while they are held.
    #[test]
    fn busy_threads_are_held_and_released() {
        let _serial = crate::hook::serial();
        let stop = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicU64::new(0));
        let started = Arc::new(AtomicUsize::new(0));
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let (stop, count, started) = (stop.clone(), count.clone(), started.clone());
                std::thread::spawn(move || {
                    started.fetch_add(1, Ordering::AcqRel);
                    while !stop.load(Ordering::Relaxed) {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                })
            })
            .collect();
        // Every worker in its loop first: glibc starts a thread with every signal blocked until
        // its start routine runs, and a round leaves such a thread running.
        while started.load(Ordering::Acquire) < 4 || count.load(Ordering::Relaxed) < 1000 {
            std::thread::yield_now();
        }
        for _ in 0..20 {
            let held = hold().expect("every thread checks in");
            let before = count.load(Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(5));
            assert_eq!(
                count.load(Ordering::Relaxed),
                before,
                "nothing ran while held"
            );
            assert!(!held.any_inside(&[0x10], 16));
            drop(held);
        }
        let after = count.load(Ordering::Relaxed);
        while count.load(Ordering::Relaxed) == after {
            std::thread::yield_now();
        }
        stop.store(true, Ordering::Relaxed);
        for w in workers {
            w.join().unwrap();
        }
    }
}
