"""Windows process and per-logical-CPU counters for bench_4pt."""
from contextlib import contextmanager
import ctypes as ct
from ctypes import wintypes as win
import os


MUTEX = r"Global\LitzSim.Bench4pt"
ES_CONTINUOUS = 0x80000000
ES_SYSTEM_REQUIRED = 0x00000001
TICKS_PER_SECOND = 10_000_000


class ProcessorTimes(ct.Structure):
    _fields_ = [("idle", ct.c_int64), ("kernel", ct.c_int64), ("user", ct.c_int64),
                ("reserved", ct.c_int64 * 2), ("reserved2", win.ULONG)]


class JobBasicLimits(ct.Structure):
    _fields_ = [("processTime", ct.c_int64), ("jobTime", ct.c_int64), ("flags", win.DWORD),
                ("minWorkingSet", ct.c_size_t), ("maxWorkingSet", ct.c_size_t),
                ("activeProcesses", win.DWORD), ("affinity", ct.c_size_t),
                ("priority", win.DWORD), ("scheduling", win.DWORD)]


class JobExtendedLimits(ct.Structure):
    _fields_ = [("basic", JobBasicLimits), ("io", ct.c_uint64 * 6),
                ("processMemory", ct.c_size_t), ("jobMemory", ct.c_size_t),
                ("peakProcessMemory", ct.c_size_t), ("peakJobMemory", ct.c_size_t)]


class WindowsBench:
    def __init__(self):
        if os.name != "nt":
            raise OSError("bench_4pt requires Windows")
        kernel = ct.WinDLL("kernel32", use_last_error=True)

        def api(name, result, *types):
            function = getattr(kernel, name)
            function.argtypes = types
            function.restype = result
            return function

        self.create_mutex = api("CreateMutexW", win.HANDLE, ct.c_void_p, win.BOOL, win.LPCWSTR)
        self.wait = api("WaitForSingleObject", win.DWORD, win.HANDLE, win.DWORD)
        self.release_mutex = api("ReleaseMutex", win.BOOL, win.HANDLE)
        self.close = api("CloseHandle", win.BOOL, win.HANDLE)
        self.execution_state = api("SetThreadExecutionState", win.DWORD, win.DWORD)
        self.process = api("GetCurrentProcess", win.HANDLE)()
        self.get_mask = api("GetProcessAffinityMask", win.BOOL, win.HANDLE,
                            ct.POINTER(ct.c_size_t), ct.POINTER(ct.c_size_t))
        self.set_mask = api("SetProcessAffinityMask", win.BOOL, win.HANDLE, ct.c_size_t)
        self.process_times = api("GetProcessTimes", win.BOOL, win.HANDLE,
                                 *([ct.POINTER(win.FILETIME)] * 4))
        self.create_job = api("CreateJobObjectW", win.HANDLE, ct.c_void_p, win.LPCWSTR)
        self.set_job = api("SetInformationJobObject", win.BOOL, win.HANDLE, win.DWORD,
                           ct.c_void_p, win.DWORD)
        self.assign_job = api("AssignProcessToJobObject", win.BOOL, win.HANDLE, win.HANDLE)
        if api("GetActiveProcessorGroupCount", win.WORD)() != 1:
            raise OSError("bench_4pt requires one Windows processor group")
        self.cpu_count = api("GetActiveProcessorCount", win.DWORD, win.WORD)(0)
        self.query = ct.WinDLL("ntdll").NtQuerySystemInformation
        self.query.argtypes = (win.ULONG, ct.c_void_p, win.ULONG, ct.POINTER(win.ULONG))
        self.query.restype = win.LONG

    @staticmethod
    def checked(result):
        if not result:
            raise ct.WinError(ct.get_last_error())
        return result

    def protect_children(self):
        """Bind this one-shot benchmark process and every child before spawning."""
        job = self.checked(self.create_job(None, None))
        limits = JobExtendedLimits()
        limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        try:
            self.checked(self.set_job(job, 9, ct.byref(limits), ct.sizeof(limits)))
            self.checked(self.assign_job(job, self.process))
        except BaseException:
            self.close(job)
            raise
        # The handle is non-inheritable. Only OS process teardown may close it:
        # closing it here would also terminate this benchmark process.
        self.job = job

    @contextmanager
    def lock(self, timeout_seconds):
        handle = self.checked(self.create_mutex(None, False, MUTEX))
        try:
            outcome = self.wait(handle, round(timeout_seconds * 1000))
            if outcome == 258:
                raise TimeoutError("another bench_4pt holds the machine-wide lock")
            if outcome not in (0, 0x80):  # Acquired or acquired after the previous owner exited.
                raise ct.WinError(ct.get_last_error())
            try:
                yield
            finally:
                self.checked(self.release_mutex(handle))
        finally:
            self.close(handle)

    @contextmanager
    def keep_awake(self):
        self.checked(self.execution_state(ES_CONTINUOUS | ES_SYSTEM_REQUIRED))
        try:
            yield
        finally:
            self.checked(self.execution_state(ES_CONTINUOUS))

    @contextmanager
    def pinned(self, requested):
        process, system = ct.c_size_t(), ct.c_size_t()
        self.checked(self.get_mask(self.process, ct.byref(process), ct.byref(system)))
        cpu = process.value.bit_length() - 1 if requested is None else requested
        if not 0 <= cpu < self.cpu_count or not process.value & (1 << cpu):
            raise ValueError(f"logical CPU {cpu} is outside the available affinity mask")
        # The child inherits the mask at process creation, including its startup work.
        self.checked(self.set_mask(self.process, 1 << cpu))
        try:
            yield cpu
        finally:
            self.checked(self.set_mask(self.process, process.value))

    def busy_times(self):
        times = (ProcessorTimes * self.cpu_count)()
        size = win.ULONG()
        # SystemProcessorPerformanceInformation returns one row per logical CPU.
        status = self.query(8, times, ct.sizeof(times), ct.byref(size))
        if status != 0 or size.value != ct.sizeof(times):
            raise OSError(f"could not query Windows per-CPU times (NTSTATUS {status:#x})")
        return [(cpu.kernel + cpu.user - cpu.idle) / TICKS_PER_SECOND for cpu in times]

    def cpu_seconds(self, process):
        created, exited, kernel, user = (win.FILETIME() for _ in range(4))
        self.checked(self.process_times(int(process._handle), ct.byref(created), ct.byref(exited),
                                        ct.byref(kernel), ct.byref(user)))
        return sum((t.dwHighDateTime << 32) | t.dwLowDateTime for t in (kernel, user)) / TICKS_PER_SECOND
