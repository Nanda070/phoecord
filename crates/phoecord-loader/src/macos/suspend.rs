//! Holding every other thread of the process while code is patched, on macOS (P.89): Mach's own
//! `thread_suspend`, as `SuspendThread` on Windows, with each thread's `pc` read by
//! `thread_get_state`.
//!
//! Every allocation (the thread list `task_threads` hands back) happens before the first thread
//! is suspended; the list is freed after the last one is resumed.

use super::mach;

/// The other threads of this process, suspended; resumed on drop.
pub struct Suspended {
    list: *mut mach::mach_port_t,
    count: usize,
    me: mach::mach_port_t,
    /// Which entries of `list` this guard suspended.
    held: Vec<bool>,
}

// SAFETY: the list is a Mach allocation owned by the guard; thread ports are plain integers.
unsafe impl Send for Suspended {}

impl Suspended {
    /// Suspends every thread but the caller's.
    pub fn all_other_threads() -> Option<Suspended> {
        let mut list: *mut mach::mach_port_t = std::ptr::null_mut();
        let mut count: mach::mach_msg_type_number_t = 0;
        // SAFETY: `task_threads` fills `list` with a fresh Mach allocation of `count` ports.
        let kr = unsafe { libc::task_threads(mach::task(), &mut list, &mut count) };
        if kr != mach::KERN_SUCCESS || list.is_null() {
            return None;
        }
        // SAFETY: the caller's own thread port; one more send right, released in `drop`.
        let me = unsafe { mach::mach_thread_self() };
        let count = count as usize;
        let mut guard = Suspended {
            list,
            count,
            me,
            held: vec![false; count],
        };
        for i in 0..count {
            let thread = guard.port(i);
            // A thread that ended since the list was taken fails the call and is skipped.
            // SAFETY: a thread port of this task.
            guard.held[i] =
                thread != me && unsafe { mach::thread_suspend(thread) } == mach::KERN_SUCCESS;
        }
        Some(guard)
    }

    fn port(&self, i: usize) -> mach::mach_port_t {
        // SAFETY: `i < count`, inside the list `task_threads` returned.
        unsafe { *self.list.add(i) }
    }

    /// True if any held thread's `pc` is within `span` bytes after one of `sites`; also true when
    /// a thread's state cannot be read (assume the worst).
    pub fn any_inside(&self, sites: &[usize], span: usize) -> bool {
        (0..self.count).filter(|&i| self.held[i]).any(|i| {
            let mut state = mach::ArmThreadState64::default();
            let mut words = mach::ARM_THREAD_STATE64_COUNT;
            // SAFETY: `state` is `arm_thread_state64_t`, `words` its size in 32-bit words; the
            // thread is suspended.
            let kr = unsafe {
                mach::thread_get_state(
                    self.port(i),
                    mach::ARM_THREAD_STATE64,
                    std::ptr::from_mut(&mut state).cast::<libc::c_uint>(),
                    &mut words,
                )
            };
            if kr != mach::KERN_SUCCESS {
                return true;
            }
            let pc = state.pc as usize;
            sites.iter().any(|&s| pc >= s && pc < s + span)
        })
    }
}

impl Drop for Suspended {
    fn drop(&mut self) {
        let task = mach::task();
        for i in 0..self.count {
            let thread = self.port(i);
            // SAFETY: threads this guard suspended, then every port `task_threads` gave us.
            unsafe {
                if self.held[i] {
                    mach::thread_resume(thread);
                }
                mach::mach_port_deallocate(task, thread);
            }
        }
        // SAFETY: the caller's thread port from `mach_thread_self`, and the list's own memory.
        unsafe {
            mach::mach_port_deallocate(task, self.me);
            libc::vm_deallocate(
                task,
                self.list as libc::vm_address_t,
                self.count * std::mem::size_of::<mach::mach_port_t>(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    #[test]
    fn held_threads_stop_and_run_again() {
        let ticks = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker = {
            let (ticks, stop) = (ticks.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    ticks.fetch_add(1, Ordering::Relaxed);
                }
            })
        };
        while ticks.load(Ordering::Relaxed) == 0 {
            std::thread::yield_now();
        }
        {
            // Two threads holding "every other thread" at once hold each other: the hook
            // engine's lock keeps this test and the detour test apart, as it does the loader.
            #[cfg(all(target_arch = "aarch64", feature = "dll"))]
            let _serial = crate::hook::serial();
            let held = Suspended::all_other_threads().expect("threads");
            let before = ticks.load(Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert_eq!(ticks.load(Ordering::Relaxed), before);
            assert!(!held.any_inside(&[0x10], 16));
        }
        let after = ticks.load(Ordering::Relaxed);
        while ticks.load(Ordering::Relaxed) == after {
            std::thread::yield_now();
        }
        stop.store(true, Ordering::Relaxed);
        worker.join().unwrap();
    }
}
