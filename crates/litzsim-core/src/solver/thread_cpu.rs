/// Read the current solver thread's cumulative Windows CPU cycles.
/// Take both readings on the same thread. The hardware cycle count is
/// implementation-dependent and has no fixed conversion to seconds.
pub fn thread_cycles() -> Option<u64> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut c_void;
            fn QueryThreadCycleTime(thread: *mut c_void, cycles: *mut u64) -> i32;
        }

        let mut cycles = 0;
        // SAFETY: The pseudo-handle is valid for the calling thread and
        // cycles is a writable ULONGLONG. The pseudo-handle is not owned.
        let ok = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        (ok != 0).then_some(cycles)
    }
    #[cfg(not(windows))]
    {
        None
    }
}
