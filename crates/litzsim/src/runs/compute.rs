//! One budget for all solves started through a serve connection.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, LazyLock, Mutex};

pub(super) static OWNER: LazyLock<Budget> =
    LazyLock::new(|| Budget::new(super::batch::default_jobs()));

pub(super) struct Budget {
    rows: usize,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    active: usize,
    active_rows: usize,
    next: u64,
    waiting: VecDeque<u64>,
}

pub(super) struct Slot<'a> {
    budget: &'a Budget,
    row: bool,
}

impl Budget {
    fn new(rows: usize) -> Self {
        Self {
            rows,
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    // Keep one extra place for a short standalone solve even at full sweep
    // load. More singles share the same places as rows until child exit.
    pub(super) fn try_single(&self) -> Option<Slot<'_>> {
        let mut state = self.state.lock().unwrap();
        if state.active > self.rows {
            return None;
        }
        state.active += 1;
        Some(Slot {
            budget: self,
            row: false,
        })
    }

    // After the first FIFO slot, reserve only immediately available
    // capacity. Two concurrent sweeps must never wait on each other.
    pub(super) fn spare(&self) -> Option<Slot<'_>> {
        let mut state = self.state.lock().unwrap();
        if !state.waiting.is_empty() || state.active > self.rows || state.active_rows >= self.rows {
            return None;
        }
        state.active += 1;
        state.active_rows += 1;
        Some(Slot {
            budget: self,
            row: true,
        })
    }

    // parallel_rows queues only the head of each job. A fast job going
    // around again cannot overtake a smaller job already waiting.
    pub(super) fn acquire(&self, stop: &AtomicBool) -> Option<Slot<'_>> {
        let mut state = self.state.lock().unwrap();
        let ticket = state.next;
        state.next += 1;
        state.waiting.push_back(ticket);
        #[cfg(test)]
        self.changed.notify_all();
        loop {
            if stop.load(Ordering::Acquire) {
                state.waiting.retain(|&id| id != ticket);
                self.changed.notify_all();
                return None;
            }
            if state.active <= self.rows
                && state.active_rows < self.rows
                && state.waiting.front() == Some(&ticket)
            {
                state.waiting.pop_front();
                state.active += 1;
                self.changed.notify_all();
                state.active_rows += 1;
                return Some(Slot {
                    budget: self,
                    row: true,
                });
            }
            state = self.changed.wait(state).unwrap();
        }
    }

    #[cfg(test)]
    pub(super) fn wait_for_queue(&self, len: usize) {
        let state = self.state.lock().unwrap();
        drop(
            self.changed
                .wait_while(state, |s| s.waiting.len() < len)
                .unwrap(),
        );
    }

    pub(super) fn cancel(&self, stop: &AtomicBool) {
        // Serialize with the check immediately before wait, without ever
        // holding the budget lock during admission or status I/O.
        let _state = self.state.lock().unwrap();
        stop.store(true, Ordering::Release);
        self.changed.notify_all();
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut state = self.budget.state.lock().unwrap();
        state.active -= 1;
        if self.row {
            state.active_rows -= 1;
        }
        self.budget.changed.notify_all();
    }
}

// Only called on dedicated threads that exit after the job, or inside
// _solve. Scheduling hints must never prevent a solve.
pub(super) fn lower_priority() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
        // SAFETY: the pseudo-handle denotes the calling thread.
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, priority: i32) -> i32;
        }
        // SAFETY: PRIO_PROCESS with id zero targets this thread on Linux.
        unsafe {
            setpriority(0, 0, 5);
        }
    }
    #[cfg(target_vendor = "apple")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
        }
        const QOS_CLASS_UTILITY: u32 = 0x11;
        // SAFETY: changes only the calling thread's QoS.
        unsafe {
            pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
        }
    }
}
