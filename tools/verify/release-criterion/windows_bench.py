"""Windows benchmark lock, sleep prevention and processor affinity."""
from contextlib import contextmanager
import ctypes as ct
from ctypes import wintypes as win
import os


MUTEX = r"Global\LitzSim.Bench4pt"
ES_CONTINUOUS = 0x80000000
ES_SYSTEM_REQUIRED = 0x00000001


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
        if api("GetActiveProcessorGroupCount", win.WORD)() != 1:
            raise OSError("bench_4pt requires one Windows processor group")
        self.cpu_count = api("GetActiveProcessorCount", win.DWORD, win.WORD)(0)

    @staticmethod
    def checked(result):
        if not result:
            raise ct.WinError(ct.get_last_error())
        return result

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
