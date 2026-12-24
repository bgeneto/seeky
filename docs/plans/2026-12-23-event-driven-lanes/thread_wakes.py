"""Context switches and processor time per thread of running processes (Windows).

Usage: python thread_wakes.py <seconds> <pid> [<pid> ...]

It only reads; it changes nothing in the measured process. A context switch is
one wake-up of a waiting thread, or one time slice of a busy one.
"""

import collections
import ctypes
import sys
import time
from ctypes import wintypes

ntdll = ctypes.WinDLL("ntdll")
kernel32 = ctypes.WinDLL("kernel32")
kernel32.OpenThread.restype = wintypes.HANDLE
kernel32.GetThreadDescription.argtypes = [
    wintypes.HANDLE,
    ctypes.POINTER(ctypes.c_void_p),
]
kernel32.GetThreadDescription.restype = ctypes.c_long
kernel32.LocalFree.argtypes = [ctypes.c_void_p]
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]


class Thread(ctypes.Structure):
    _fields_ = [
        ("kernel", ctypes.c_longlong),
        ("user", ctypes.c_longlong),
        ("create", ctypes.c_longlong),
        ("wait_time", ctypes.c_ulong),
        ("start", ctypes.c_void_p),
        ("pid", ctypes.c_void_p),
        ("tid", ctypes.c_void_p),
        ("priority", ctypes.c_long),
        ("base", ctypes.c_long),
        ("switches", ctypes.c_ulong),
        ("state", ctypes.c_ulong),
        ("reason", ctypes.c_ulong),
    ]


PROCESS_HEADER = 0x100  # SYSTEM_PROCESS_INFORMATION before its threads, x64


def snapshot(pids):
    size = 1 << 22
    while True:
        buffer = ctypes.create_string_buffer(size)
        used = ctypes.c_ulong()
        status = ntdll.NtQuerySystemInformation(5, buffer, size, ctypes.byref(used))
        if status == 0:
            break
        size *= 2
    found, offset = {}, 0
    base = ctypes.addressof(buffer)
    while True:
        following, count = (ctypes.c_ulong * 2).from_address(base + offset)
        pid = ctypes.c_ulonglong.from_address(base + offset + 0x50).value
        if pid in pids:
            for row in (Thread * count).from_address(base + offset + PROCESS_HEADER):
                found[pid, row.tid] = (row.switches, (row.kernel + row.user) / 10_000)
        if not following:
            return found
        offset += following


def name(tid):
    handle = kernel32.OpenThread(0x0800, False, tid)
    if not handle:
        return "?"
    text = ctypes.c_void_p()
    kernel32.GetThreadDescription(handle, ctypes.byref(text))
    result = ctypes.wstring_at(text.value) if text.value else ""
    kernel32.LocalFree(text)
    kernel32.CloseHandle(handle)
    return result or "(unnamed)"


def main():
    seconds, pids = float(sys.argv[1]), {int(pid) for pid in sys.argv[2:]}
    before, started = snapshot(pids), time.perf_counter()
    time.sleep(seconds)
    after, elapsed = snapshot(pids), time.perf_counter() - started
    rows = collections.defaultdict(lambda: [0, 0, 0.0])
    for key, (switches, cpu) in after.items():
        old = before.get(key, (0, 0.0))
        row = rows[key[0], name(key[1])]
        row[0] += 1
        row[1] += switches - old[0]
        row[2] += cpu - old[1]
    print(f"{elapsed:.0f} s\npid\tthread\tthreads\tswitches/s\tcpu ms/min")
    for (pid, thread), (count, switches, cpu) in sorted(
        rows.items(), key=lambda item: -item[1][1]
    ):
        if switches:
            print(
                f"{pid}\t{thread}\t{count}\t{switches / elapsed:.2f}\t{cpu / elapsed * 60:.1f}"
            )
    total = sum(row[1] for row in rows.values()) / elapsed
    print(f"total\t\t\t{total:.2f}\t{sum(row[2] for row in rows.values()) / elapsed * 60:.1f}")


main()
