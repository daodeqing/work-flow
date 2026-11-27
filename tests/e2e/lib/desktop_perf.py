"""Win32 WorkPlatform.exe + msedgewebview2.exe process-tree CPU, GPU & RAM sampler (stdlib only)."""

from __future__ import annotations

import ctypes
import os
import re
import subprocess
import sys
import threading
import time
from collections import defaultdict, deque
from dataclasses import dataclass, field
from typing import Any

from .audit_helpers import measure_process_footprint

BASELINE_MEMORY_MB = 184.7


@dataclass
class DesktopTreeSample:
    timestamp_s: float
    pids: list[int]
    process_names: list[str]
    working_set_mb: float
    private_mb: float
    cpu_percent: float
    gpu_percent: float | None
    private_working_set_mb: float = 0.0


@dataclass
class DesktopPerfReport:
    root_pid: int
    duration_s: float
    sample_count: int
    avg_cpu_percent: float
    max_cpu_percent: float
    gpu_available: bool
    avg_gpu_percent: float | None
    avg_working_set_mb: float
    avg_private_mb: float
    first_half_avg_mb: float
    second_half_avg_mb: float
    memory_growth_pct: float
    baseline_memory_mb: float
    memory_reduction_pct: float
    passed_cpu: bool
    passed_gpu: bool
    passed_memory: bool
    avg_private_working_set_mb: float = 0.0
    samples: list[DesktopTreeSample] = field(default_factory=list)


def check_desktop_singleton_mutex() -> bool:
    """Return True if Local\\WorkPlatformDesktopSingleton mutex already exists on Windows."""
    if sys.platform != "win32":
        return False
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenMutexW.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR]
    kernel32.OpenMutexW.restype = wintypes.HANDLE
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL
    handle = kernel32.OpenMutexW(0x00100000, False, "Local\\WorkPlatformDesktopSingleton")
    if handle:
        kernel32.CloseHandle(handle)
        return True
    return False


def find_process_tree_pids(root_pid: int) -> list[tuple[int, str]]:
    """Return [(pid, exe_name), ...] for root_pid and all descendant processes on Windows."""
    if sys.platform != "win32":
        return [(root_pid, "process")]

    from ctypes import wintypes

    TH32CS_SNAPPROCESS = 0x00000002
    INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value

    class PROCESSENTRY32W(ctypes.Structure):
        _fields_ = [
            ("dwSize", wintypes.DWORD),
            ("cntUsage", wintypes.DWORD),
            ("th32ProcessID", wintypes.DWORD),
            ("th32DefaultHeapID", ctypes.c_size_t),
            ("th32ModuleID", wintypes.DWORD),
            ("cntThreads", wintypes.DWORD),
            ("th32ParentProcessID", wintypes.DWORD),
            ("pcPriClassBase", ctypes.c_long),
            ("dwFlags", wintypes.DWORD),
            ("szExeFile", wintypes.WCHAR * 260),
        ]

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    kernel32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    kernel32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
    kernel32.Process32FirstW.restype = wintypes.BOOL
    kernel32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
    kernel32.Process32NextW.restype = wintypes.BOOL
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL

    snap = kernel32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if snap == INVALID_HANDLE_VALUE or not snap:
        return [(root_pid, "WorkPlatform.exe")]

    entries: list[tuple[int, int, str]] = []
    try:
        pe = PROCESSENTRY32W()
        pe.dwSize = ctypes.sizeof(PROCESSENTRY32W)
        ok = kernel32.Process32FirstW(snap, ctypes.byref(pe))
        while ok:
            entries.append((int(pe.th32ProcessID), int(pe.th32ParentProcessID), str(pe.szExeFile)))
            ok = kernel32.Process32NextW(snap, ctypes.byref(pe))
    finally:
        kernel32.CloseHandle(snap)

    by_parent: dict[int, list[tuple[int, str]]] = {}
    name_by_pid: dict[int, str] = {}
    for pid, ppid, name in entries:
        by_parent.setdefault(ppid, []).append((pid, name))
        name_by_pid[pid] = name

    if root_pid not in name_by_pid:
        return []

    result: list[tuple[int, str]] = [(root_pid, name_by_pid[root_pid])]
    queue = [root_pid]
    seen = {root_pid}
    while queue:
        cur = queue.pop(0)
        for child_pid, child_name in by_parent.get(cur, []):
            if child_pid not in seen:
                seen.add(child_pid)
                result.append((child_pid, child_name))
                queue.append(child_pid)
    return result


def _get_win32_process_stems(pids: list[int]) -> set[str]:
    """Return lowercased executable stems (without .exe) for target PIDs via Toolhelp32."""
    target_set = set(pids)
    if not target_set:
        return set()
    from ctypes import wintypes

    TH32CS_SNAPPROCESS = 0x00000002
    INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value

    class PROCESSENTRY32W(ctypes.Structure):
        _fields_ = [
            ("dwSize", wintypes.DWORD),
            ("cntUsage", wintypes.DWORD),
            ("th32ProcessID", wintypes.DWORD),
            ("th32DefaultHeapID", ctypes.c_size_t),
            ("th32ModuleID", wintypes.DWORD),
            ("cntThreads", wintypes.DWORD),
            ("th32ParentProcessID", wintypes.DWORD),
            ("pcPriClassBase", ctypes.c_long),
            ("dwFlags", wintypes.DWORD),
            ("szExeFile", wintypes.WCHAR * 260),
        ]

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    kernel32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    kernel32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
    kernel32.Process32FirstW.restype = wintypes.BOOL
    kernel32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
    kernel32.Process32NextW.restype = wintypes.BOOL
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL

    snap = kernel32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if snap == INVALID_HANDLE_VALUE or not snap:
        return set()

    stems: set[str] = set()
    try:
        pe = PROCESSENTRY32W()
        pe.dwSize = ctypes.sizeof(PROCESSENTRY32W)
        ok = kernel32.Process32FirstW(snap, ctypes.byref(pe))
        while ok:
            if int(pe.th32ProcessID) in target_set:
                name = str(pe.szExeFile)
                if name.lower().endswith(".exe"):
                    name = name[:-4]
                if name:
                    stems.add(name.lower())
            ok = kernel32.Process32NextW(snap, ctypes.byref(pe))
    finally:
        kernel32.CloseHandle(snap)
    return stems


def _read_win32_private_working_set_pdh_fallback(pids: list[int]) -> dict[int, int]:
    """Fallback: query per-instance \\Process(...)\\Working Set - Private & ID Process via pdh.dll."""
    if not pids:
        return {}
    from ctypes import wintypes

    pdh = ctypes.WinDLL("pdh", use_last_error=False)
    PDH_FMT_DOUBLE = 0x00000200
    PDH_FMT_LARGE = 0x00000400
    PDH_MORE_DATA = 0x800007D2

    class PDH_FMT_COUNTERVALUE_DBL(ctypes.Structure):
        _fields_ = [("CStatus", wintypes.DWORD), ("doubleValue", ctypes.c_double)]

    class PDH_FMT_COUNTERVALUE_ITEM_DBL(ctypes.Structure):
        _fields_ = [("szName", wintypes.LPWSTR), ("FmtValue", PDH_FMT_COUNTERVALUE_DBL)]

    class PDH_FMT_COUNTERVALUE_LRG(ctypes.Structure):
        _fields_ = [("CStatus", wintypes.DWORD), ("largeValue", ctypes.c_int64)]

    class PDH_FMT_COUNTERVALUE_ITEM_LRG(ctypes.Structure):
        _fields_ = [("szName", wintypes.LPWSTR), ("FmtValue", PDH_FMT_COUNTERVALUE_LRG)]

    pdh.PdhExpandWildCardPathW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.LPCWSTR,
        wintypes.LPWSTR,
        ctypes.POINTER(wintypes.DWORD),
        wintypes.DWORD,
    ]
    pdh.PdhExpandWildCardPathW.restype = wintypes.LONG
    pdh.PdhOpenQueryW.argtypes = [wintypes.LPCWSTR, ctypes.c_size_t, ctypes.POINTER(wintypes.HANDLE)]
    pdh.PdhOpenQueryW.restype = wintypes.LONG
    pdh.PdhAddEnglishCounterW.argtypes = [
        wintypes.HANDLE,
        wintypes.LPCWSTR,
        ctypes.c_size_t,
        ctypes.POINTER(wintypes.HANDLE),
    ]
    pdh.PdhAddEnglishCounterW.restype = wintypes.LONG
    pdh.PdhCollectQueryData.argtypes = [wintypes.HANDLE]
    pdh.PdhCollectQueryData.restype = wintypes.LONG
    pdh.PdhGetFormattedCounterValue.argtypes = [
        wintypes.HANDLE,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
        ctypes.c_void_p,
    ]
    pdh.PdhGetFormattedCounterValue.restype = wintypes.LONG
    pdh.PdhGetFormattedCounterArrayW.argtypes = [
        wintypes.HANDLE,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
        ctypes.POINTER(wintypes.DWORD),
        ctypes.c_void_p,
    ]
    pdh.PdhGetFormattedCounterArrayW.restype = wintypes.LONG
    pdh.PdhCloseQuery.argtypes = [wintypes.HANDLE]
    pdh.PdhCloseQuery.restype = wintypes.LONG

    target_set = set(pids)

    # Primary PDH path: expand explicit #index instance paths so multi-instance processes
    # (e.g., msedgewebview2#1..#N) each have dedicated ID Process + Working Set - Private counters.
    exp_size = wintypes.DWORD(0)
    exp_st = pdh.PdhExpandWildCardPathW(None, r"\Process(*)\ID Process", None, ctypes.byref(exp_size), 0)
    if (exp_st & 0xFFFFFFFF) == PDH_MORE_DATA and exp_size.value > 0:
        exp_buf = ctypes.create_unicode_buffer(exp_size.value)
        if pdh.PdhExpandWildCardPathW(None, r"\Process(*)\ID Process", exp_buf, ctypes.byref(exp_size), 0) == 0:
            raw_paths = ctypes.wstring_at(exp_buf, exp_size.value)
            all_paths = [p for p in raw_paths.split("\0") if p]
            stems = _get_win32_process_stems(pids)
            filtered_paths: list[str] = []
            for p in all_paths:
                l_idx = p.find("(")
                r_idx = p.rfind(")")
                if l_idx != -1 and r_idx > l_idx:
                    inst = p[l_idx + 1 : r_idx]
                    base = inst.split("#", 1)[0].lower()
                    if base in ("_total", "idle"):
                        continue
                    if not stems or base in stems or any(s.startswith(base) for s in stems):
                        filtered_paths.append(p)
            if filtered_paths:
                hq_inst = wintypes.HANDLE()
                if pdh.PdhOpenQueryW(None, 0, ctypes.byref(hq_inst)) == 0:
                    try:
                        pairs: list[tuple[wintypes.HANDLE, wintypes.HANDLE]] = []
                        suffix = r"\ID Process"
                        for pid_path in filtered_paths:
                            if not pid_path.endswith(suffix):
                                continue
                            ws_path = pid_path[: -len(suffix)] + r"\Working Set - Private"
                            hc_pid = wintypes.HANDLE()
                            hc_ws = wintypes.HANDLE()
                            if (
                                pdh.PdhAddEnglishCounterW(hq_inst, pid_path, 0, ctypes.byref(hc_pid)) == 0
                                and pdh.PdhAddEnglishCounterW(hq_inst, ws_path, 0, ctypes.byref(hc_ws)) == 0
                            ):
                                pairs.append((hc_pid, hc_ws))
                        if pairs and pdh.PdhCollectQueryData(hq_inst) == 0:
                            inst_result: dict[int, int] = {}
                            v_pid = PDH_FMT_COUNTERVALUE_LRG()
                            v_ws = PDH_FMT_COUNTERVALUE_DBL()
                            for hc_pid, hc_ws in pairs:
                                if (
                                    pdh.PdhGetFormattedCounterValue(
                                        hc_pid, PDH_FMT_LARGE, None, ctypes.byref(v_pid)
                                    )
                                    == 0
                                    and v_pid.CStatus in (0, 1)
                                    and pdh.PdhGetFormattedCounterValue(
                                        hc_ws, PDH_FMT_DOUBLE, None, ctypes.byref(v_ws)
                                    )
                                    == 0
                                    and v_ws.CStatus in (0, 1)
                                ):
                                    pid_i = int(v_pid.largeValue)
                                    if pid_i in target_set:
                                        inst_result[pid_i] = max(0, int(v_ws.doubleValue))
                            if len(inst_result) == len(target_set) or inst_result:
                                return inst_result
                    finally:
                        pdh.PdhCloseQuery(hq_inst)

    # Secondary PDH path (locale-independent English wildcard arrays, paired per szName in instance order).
    hq = wintypes.HANDLE()
    hc_pid = wintypes.HANDLE()
    hc_ws = wintypes.HANDLE()
    if pdh.PdhOpenQueryW(None, 0, ctypes.byref(hq)) != 0:
        return {}
    try:
        if pdh.PdhAddEnglishCounterW(hq, r"\Process(*)\ID Process", 0, ctypes.byref(hc_pid)) != 0:
            return {}
        if (
            pdh.PdhAddEnglishCounterW(hq, r"\Process(*)\Working Set - Private", 0, ctypes.byref(hc_ws))
            != 0
        ):
            return {}
        if pdh.PdhCollectQueryData(hq) != 0:
            return {}

        def _collect_items(hc: wintypes.HANDLE, fmt: int, item_cls: type[ctypes.Structure]) -> list[tuple[str, int | None]]:
            bsize = wintypes.DWORD(0)
            icount = wintypes.DWORD(0)
            st = pdh.PdhGetFormattedCounterArrayW(hc, fmt, ctypes.byref(bsize), ctypes.byref(icount), None)
            if (st & 0xFFFFFFFF) != PDH_MORE_DATA or bsize.value == 0:
                return []
            arr_buf = (ctypes.c_ubyte * bsize.value)()
            if (
                pdh.PdhGetFormattedCounterArrayW(
                    hc, fmt, ctypes.byref(bsize), ctypes.byref(icount), arr_buf
                )
                != 0
            ):
                return []
            items = (item_cls * icount.value).from_buffer(arr_buf)
            out: list[tuple[str, int | None]] = []
            for i in range(icount.value):
                item = items[i]
                name = str(item.szName or "")
                if item.FmtValue.CStatus in (0, 1):
                    val = (
                        item.FmtValue.largeValue
                        if hasattr(item.FmtValue, "largeValue")
                        else item.FmtValue.doubleValue
                    )
                    out.append((name, int(val)))
                else:
                    out.append((name, None))
            return out

        pid_items = _collect_items(hc_pid, PDH_FMT_LARGE, PDH_FMT_COUNTERVALUE_ITEM_LRG)
        ws_items = _collect_items(hc_ws, PDH_FMT_DOUBLE, PDH_FMT_COUNTERVALUE_ITEM_DBL)
        ws_queues: dict[str, deque[int | None]] = defaultdict(deque)
        for name, ws_val in ws_items:
            ws_queues[name].append(ws_val)
        result: dict[int, int] = {}
        for inst_name, pid_val in pid_items:
            q = ws_queues.get(inst_name)
            ws_val = q.popleft() if q else None
            if pid_val is not None and ws_val is not None and pid_val in target_set:
                result[pid_val] = max(0, ws_val)
        return result
    finally:
        pdh.PdhCloseQuery(hq)


def _read_win32_private_working_set_bytes(pids: list[int]) -> dict[int, int]:
    """Return {pid: WorkingSetPrivateSize_bytes} matching Windows Task Manager Private Working Set."""
    if not pids:
        return {}
    if ctypes.sizeof(ctypes.c_void_p) == 8:
        from ctypes import wintypes

        ntdll = ctypes.WinDLL("ntdll", use_last_error=False)
        ntdll.NtQuerySystemInformation.argtypes = [
            wintypes.ULONG,
            ctypes.c_void_p,
            wintypes.ULONG,
            ctypes.POINTER(wintypes.ULONG),
        ]
        ntdll.NtQuerySystemInformation.restype = wintypes.LONG

        STATUS_INFO_LENGTH_MISMATCH = 0xC0000004
        SystemProcessInformation = 5
        buf_size = 512 * 1024
        target_set = set(pids)
        for _ in range(6):
            buf = (ctypes.c_ubyte * buf_size)()
            ret_len = wintypes.ULONG(0)
            status = ntdll.NtQuerySystemInformation(
                SystemProcessInformation, buf, buf_size, ctypes.byref(ret_len)
            )
            if status == 0:
                base = ctypes.addressof(buf)
                offset = 0
                result: dict[int, int] = {}
                while True:
                    next_off = ctypes.c_uint32.from_address(base + offset).value
                    ws_priv = ctypes.c_int64.from_address(base + offset + 0x08).value
                    pid_val = ctypes.c_void_p.from_address(base + offset + 0x50).value or 0
                    pid_i = int(pid_val)
                    if pid_i in target_set:
                        result[pid_i] = max(0, int(ws_priv))
                    if next_off == 0:
                        break
                    offset += next_off
                return result
            if (status & 0xFFFFFFFF) == STATUS_INFO_LENGTH_MISMATCH:
                buf_size = max(buf_size * 2, int(ret_len.value) + 65536)
                continue
            break

    return _read_win32_private_working_set_pdh_fallback(pids)


def _read_win32_tree_snapshot(pids: list[int]) -> tuple[dict[int, int], int, int, int]:
    """Return ({pid: cpu_time_100ns}, total_ws_bytes, total_priv_commit_bytes, total_ws_private_bytes)."""
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)

    PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
    PROCESS_VM_READ = 0x0010

    class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
        _fields_ = [
            ("cb", wintypes.DWORD),
            ("PageFaultCount", wintypes.DWORD),
            ("PeakWorkingSetSize", ctypes.c_size_t),
            ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t),
            ("PeakPagefileUsage", ctypes.c_size_t),
            ("PrivateUsage", ctypes.c_size_t),
        ]

    class FILETIME(ctypes.Structure):
        _fields_ = [("dwLowDateTime", wintypes.DWORD), ("dwHighDateTime", wintypes.DWORD)]

    kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel32.OpenProcess.restype = wintypes.HANDLE
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL
    kernel32.GetProcessTimes.argtypes = [
        wintypes.HANDLE,
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
    ]
    kernel32.GetProcessTimes.restype = wintypes.BOOL
    psapi.GetProcessMemoryInfo.argtypes = [
        wintypes.HANDLE,
        ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX),
        wintypes.DWORD,
    ]
    psapi.GetProcessMemoryInfo.restype = wintypes.BOOL

    ws_priv_map = _read_win32_private_working_set_bytes(pids)
    cpu_times: dict[int, int] = {}
    total_ws = 0
    total_priv = 0
    total_ws_priv = 0
    for pid in pids:
        handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
        if not handle:
            handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
        if not handle:
            continue
        try:
            ct, et, kt, ut = FILETIME(), FILETIME(), FILETIME(), FILETIME()
            if kernel32.GetProcessTimes(handle, ctypes.byref(ct), ctypes.byref(et), ctypes.byref(kt), ctypes.byref(ut)):
                cpu_times[pid] = ((kt.dwHighDateTime << 32) | kt.dwLowDateTime) + (
                    (ut.dwHighDateTime << 32) | ut.dwLowDateTime
                )
            pmc = PROCESS_MEMORY_COUNTERS_EX()
            pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS_EX)
            if psapi.GetProcessMemoryInfo(handle, ctypes.byref(pmc), pmc.cb):
                total_ws += int(pmc.WorkingSetSize)
                total_priv += int(pmc.PrivateUsage or pmc.PagefileUsage)
                total_ws_priv += ws_priv_map.get(pid, 0)
        finally:
            kernel32.CloseHandle(handle)
    return cpu_times, total_ws, total_priv, total_ws_priv


class _Win32GpuPdhSampler:
    """Win32 pdh.dll sampler for \\GPU Engine(*)\\Utilization Percentage across target PIDs."""

    PDH_FMT_DOUBLE = 0x00000200
    PDH_MORE_DATA = 0x800007D2

    def __init__(self) -> None:
        from ctypes import wintypes

        class PDH_FMT_COUNTERVALUE(ctypes.Structure):
            _fields_ = [("CStatus", wintypes.DWORD), ("doubleValue", ctypes.c_double)]

        class PDH_FMT_COUNTERVALUE_ITEM_W(ctypes.Structure):
            _fields_ = [("szName", wintypes.LPWSTR), ("FmtValue", PDH_FMT_COUNTERVALUE)]

        self._wintypes = wintypes
        self._item_cls = PDH_FMT_COUNTERVALUE_ITEM_W
        self._pdh = ctypes.WinDLL("pdh", use_last_error=False)
        self._pdh.PdhOpenQueryW.argtypes = [
            wintypes.LPCWSTR,
            ctypes.c_size_t,
            ctypes.POINTER(wintypes.HANDLE),
        ]
        self._pdh.PdhOpenQueryW.restype = wintypes.LONG
        self._pdh.PdhAddEnglishCounterW.argtypes = [
            wintypes.HANDLE,
            wintypes.LPCWSTR,
            ctypes.c_size_t,
            ctypes.POINTER(wintypes.HANDLE),
        ]
        self._pdh.PdhAddEnglishCounterW.restype = wintypes.LONG
        self._pdh.PdhCollectQueryData.argtypes = [wintypes.HANDLE]
        self._pdh.PdhCollectQueryData.restype = wintypes.LONG
        self._pdh.PdhGetFormattedCounterArrayW.argtypes = [
            wintypes.HANDLE,
            wintypes.DWORD,
            ctypes.POINTER(wintypes.DWORD),
            ctypes.POINTER(wintypes.DWORD),
            ctypes.c_void_p,
        ]
        self._pdh.PdhGetFormattedCounterArrayW.restype = wintypes.LONG
        self._pdh.PdhCloseQuery.argtypes = [wintypes.HANDLE]
        self._pdh.PdhCloseQuery.restype = wintypes.LONG

        self._hq: Any = None
        self._hc: Any = None
        self._pid_set: set[int] = set()
        self.available = False

    def close(self) -> None:
        if self._hq is not None:
            try:
                self._pdh.PdhCloseQuery(self._hq)
            except Exception:
                pass
            self._hq = None
            self._hc = None

    def refresh_if_pids_changed(self, pids: list[int]) -> bool:
        """Open/re-open PDH query if PID set changed so new GPU engine instances are bound.

        Returns True when query was freshly opened and seeded (requires 1 interval before collect).
        """
        cur_set = set(pids)
        if self._hq is not None and cur_set == self._pid_set:
            return False
        self.close()
        self.available = False
        self._pid_set = cur_set
        hq = self._wintypes.HANDLE()
        hc = self._wintypes.HANDLE()
        if self._pdh.PdhOpenQueryW(None, 0, ctypes.byref(hq)) != 0:
            return False
        if (
            self._pdh.PdhAddEnglishCounterW(
                hq, r"\GPU Engine(*)\Utilization Percentage", 0, ctypes.byref(hc)
            )
            != 0
        ):
            self._pdh.PdhCloseQuery(hq)
            return False
        if self._pdh.PdhCollectQueryData(hq) != 0:
            self._pdh.PdhCloseQuery(hq)
            return False
        self._hq = hq
        self._hc = hc
        self.available = True
        return True

    def collect_for_pids(self, pids: list[int]) -> float | None:
        if not self.available or self._hq is None or self._hc is None or not pids:
            return None
        if self._pdh.PdhCollectQueryData(self._hq) != 0:
            return None
        bsize = self._wintypes.DWORD(0)
        icount = self._wintypes.DWORD(0)
        st = self._pdh.PdhGetFormattedCounterArrayW(
            self._hc, self.PDH_FMT_DOUBLE, ctypes.byref(bsize), ctypes.byref(icount), None
        )
        if st == 0 and icount.value == 0:
            return 0.0
        if (st & 0xFFFFFFFF) != self.PDH_MORE_DATA or bsize.value == 0:
            return None
        arr_buf = (ctypes.c_ubyte * bsize.value)()
        if (
            self._pdh.PdhGetFormattedCounterArrayW(
                self._hc, self.PDH_FMT_DOUBLE, ctypes.byref(bsize), ctypes.byref(icount), arr_buf
            )
            != 0
        ):
            return None
        items = (self._item_cls * icount.value).from_buffer(arr_buf)
        pid_tokens = tuple(f"pid_{p}_" for p in pids)
        total = 0.0
        for i in range(icount.value):
            item = items[i]
            name = item.szName or ""
            if any(tok in name for tok in pid_tokens) and item.FmtValue.CStatus in (0, 1):
                total += float(item.FmtValue.doubleValue)
        return round(total, 3)


def _sample_win32_gpu_typeperf_fallback(
    pids: list[int],
    stop_event: threading.Event | None = None,
) -> float | None:
    """Fallback typeperf GPU Engine sampler with >= 12.0s startup budget."""
    proc: subprocess.Popen[str] | None = None
    try:
        proc = subprocess.Popen(
            ["typeperf", r"\GPU Engine(*)\Utilization Percentage", "-sc", "1"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        wait_deadline = time.monotonic() + 12.0
        while proc.poll() is None:
            if stop_event is not None and stop_event.is_set():
                try:
                    proc.terminate()
                    proc.communicate(timeout=1.0)
                except Exception:
                    try:
                        proc.kill()
                        proc.communicate(timeout=1.0)
                    except Exception:
                        pass
                return None
            if time.monotonic() >= wait_deadline:
                try:
                    proc.kill()
                    proc.communicate(timeout=1.0)
                except Exception:
                    pass
                return None
            time.sleep(0.1)
        stdout, _ = proc.communicate(timeout=1.0)
        if proc.returncode != 0:
            return None
        lines = [ln.strip() for ln in stdout.splitlines() if ln.strip().startswith('"')]
        if len(lines) < 2:
            return None
        headers = [h.strip('"') for h in lines[0].split('","')]
        values = [v.strip('"') for v in lines[1].split('","')]
        pid_tokens = {f"pid_{p}_" for p in pids}
        total = 0.0
        for h, v in zip(headers[1:], values[1:]):
            if any(tok in h for tok in pid_tokens):
                try:
                    total += float(v)
                except ValueError:
                    pass
        return round(total, 3)
    except Exception:
        if proc is not None and proc.poll() is None:
            try:
                proc.kill()
                proc.communicate(timeout=1.0)
            except Exception:
                pass
        return None


def _sample_win32_gpu_for_pids(
    pids: list[int],
    stop_event: threading.Event | None = None,
) -> float | None:
    """Query GPU Engine utilization counter via Win32 pdh.dll (with typeperf fallback)."""
    if sys.platform != "win32" or not pids:
        return None
    sampler = _Win32GpuPdhSampler()
    try:
        if sampler.refresh_if_pids_changed(pids) and sampler.available:
            if stop_event is not None:
                if stop_event.wait(timeout=1.0):
                    return None
            else:
                time.sleep(1.0)
            val = sampler.collect_for_pids(pids)
            if val is not None:
                return val
    except Exception:
        pass
    finally:
        sampler.close()
    return _sample_win32_gpu_typeperf_fallback(pids, stop_event=stop_event)


def sample_process_tree_idle(
    root_pid: int,
    *,
    duration_s: float = 30.0,
    interval_s: float = 1.0,
    sample_gpu: bool = True,
) -> DesktopPerfReport:
    """Sample CPU%, RAM (Working Set / Private Bytes), and optional GPU% across process tree."""
    samples: list[DesktopTreeSample] = []
    cpu_count = max(1, os.cpu_count() or 1)
    start_wall = time.monotonic()

    if sys.platform != "win32":
        steps = max(2, int(round(duration_s / max(0.2, interval_s))))
        for idx in range(steps):
            fp = measure_process_footprint(root_pid, sample_duration_s=interval_s)
            rss_mb = round(fp.rss_bytes / (1024 * 1024), 3)
            samples.append(
                DesktopTreeSample(
                    timestamp_s=round(time.monotonic() - start_wall, 3),
                    pids=[root_pid],
                    process_names=["process"],
                    working_set_mb=rss_mb,
                    private_mb=round(fp.private_bytes / (1024 * 1024), 3),
                    cpu_percent=fp.cpu_percent,
                    gpu_percent=None,
                    private_working_set_mb=rss_mb,
                )
            )
    else:
        tree0 = find_process_tree_pids(root_pid)
        pids0 = [p for p, _ in tree0]
        prev_cpu, _, _, _ = _read_win32_tree_snapshot(pids0)
        prev_wall_ns = time.perf_counter_ns()
        deadline = start_wall + duration_s

        pids_lock = threading.Lock()
        latest_pids = list(pids0)
        gpu_results: list[float] = []
        gpu_stop = threading.Event()
        gpu_thread: threading.Thread | None = None

        if sample_gpu:
            def _gpu_worker() -> None:
                sampler: _Win32GpuPdhSampler | None = None
                try:
                    sampler = _Win32GpuPdhSampler()
                    with pids_lock:
                        init_pids = list(latest_pids)
                    sampler.refresh_if_pids_changed(init_pids)
                except Exception:
                    if sampler is not None:
                        sampler.close()
                    sampler = None

                try:
                    while not gpu_stop.wait(timeout=1.0):
                        with pids_lock:
                            cur_pids = list(latest_pids)
                        val: float | None = None
                        if sampler is not None:
                            if sampler.refresh_if_pids_changed(cur_pids):
                                continue
                            val = sampler.collect_for_pids(cur_pids)
                            if val is None and not sampler.available:
                                val = _sample_win32_gpu_typeperf_fallback(
                                    cur_pids, stop_event=gpu_stop
                                )
                        else:
                            val = _sample_win32_gpu_typeperf_fallback(
                                cur_pids, stop_event=gpu_stop
                            )
                        if val is not None:
                            with pids_lock:
                                gpu_results.append(val)
                finally:
                    if sampler is not None:
                        sampler.close()

            gpu_thread = threading.Thread(target=_gpu_worker, daemon=True)
            gpu_thread.start()

        try:
            while time.monotonic() < deadline:
                sleep_for = min(interval_s, max(0.05, deadline - time.monotonic()))
                time.sleep(sleep_for)
                tree = find_process_tree_pids(root_pid)
                if not tree:
                    raise RuntimeError(f"Root process {root_pid} exited during idle sampling")
                pids = [p for p, _ in tree]
                names = [n for _, n in tree]
                with pids_lock:
                    latest_pids[:] = pids
                cur_cpu, ws_bytes, priv_bytes, ws_priv_bytes = _read_win32_tree_snapshot(pids)
                cur_wall_ns = time.perf_counter_ns()
                delta_wall_ns = max(1, cur_wall_ns - prev_wall_ns)

                delta_cpu_100ns = 0
                for p, t1 in cur_cpu.items():
                    if p in prev_cpu and t1 >= prev_cpu[p]:
                        delta_cpu_100ns += t1 - prev_cpu[p]
                cpu_pct = ((delta_cpu_100ns * 100.0) / delta_wall_ns) * 100.0 / cpu_count

                gpu_val: float | None = None
                if sample_gpu:
                    with pids_lock:
                        if gpu_results:
                            gpu_val = round(sum(gpu_results) / len(gpu_results), 3)
                            gpu_results.clear()

                samples.append(
                    DesktopTreeSample(
                        timestamp_s=round(time.monotonic() - start_wall, 3),
                        pids=pids,
                        process_names=names,
                        working_set_mb=round(ws_bytes / (1024 * 1024), 3),
                        private_mb=round(priv_bytes / (1024 * 1024), 3),
                        cpu_percent=round(cpu_pct, 3),
                        gpu_percent=gpu_val,
                        private_working_set_mb=round(ws_priv_bytes / (1024 * 1024), 3),
                    )
                )
                prev_cpu = cur_cpu
                prev_wall_ns = cur_wall_ns
        finally:
            if gpu_thread is not None:
                gpu_stop.set()
                gpu_thread.join(timeout=1.5)
                with pids_lock:
                    if gpu_results and samples and samples[-1].gpu_percent is None:
                        samples[-1].gpu_percent = round(sum(gpu_results) / len(gpu_results), 3)
                        gpu_results.clear()

    assert samples, "Expected >= 1 process tree sample"
    if duration_s >= interval_s * 2:
        assert len(samples) >= 2, (
            f"Expected >= 2 samples over {duration_s}s (interval={interval_s}s), got {len(samples)}"
        )
    avg_cpu = round(sum(s.cpu_percent for s in samples) / len(samples), 3)
    max_cpu = round(max(s.cpu_percent for s in samples), 3)
    gpu_vals = [s.gpu_percent for s in samples if s.gpu_percent is not None]
    gpu_available = len(gpu_vals) > 0
    avg_gpu = round(sum(gpu_vals) / len(gpu_vals), 3) if gpu_vals else None

    avg_ws = round(sum(s.working_set_mb for s in samples) / len(samples), 3)
    avg_priv = round(sum(s.private_mb for s in samples) / len(samples), 3)
    avg_priv_ws = round(sum(s.private_working_set_mb for s in samples) / len(samples), 3)

    if len(samples) >= 2:
        mid = len(samples) // 2
        first_half = samples[:mid]
        second_half = samples[mid:]
    else:
        first_half = samples
        second_half = samples
    first_half_avg = round(sum(s.private_working_set_mb for s in first_half) / len(first_half), 3)
    second_half_avg = round(sum(s.private_working_set_mb for s in second_half) / len(second_half), 3)
    growth_pct = (
        round(((second_half_avg - first_half_avg) / max(0.1, first_half_avg)) * 100.0, 3)
        if first_half_avg > 0
        else 0.0
    )
    reduction_pct = round(((BASELINE_MEMORY_MB - avg_priv_ws) / BASELINE_MEMORY_MB) * 100.0, 2)

    return DesktopPerfReport(
        root_pid=root_pid,
        duration_s=round(time.monotonic() - start_wall, 3),
        sample_count=len(samples),
        avg_cpu_percent=avg_cpu,
        max_cpu_percent=max_cpu,
        gpu_available=gpu_available,
        avg_gpu_percent=avg_gpu,
        avg_working_set_mb=avg_ws,
        avg_private_mb=avg_priv,
        first_half_avg_mb=first_half_avg,
        second_half_avg_mb=second_half_avg,
        memory_growth_pct=growth_pct,
        baseline_memory_mb=BASELINE_MEMORY_MB,
        memory_reduction_pct=reduction_pct,
        passed_cpu=avg_cpu <= 1.0,
        passed_gpu=(avg_gpu is None or avg_gpu <= 1.0),
        passed_memory=(
            avg_priv_ws > 0.0
            and second_half_avg > 0.0
            and second_half_avg < BASELINE_MEMORY_MB
            and growth_pct <= 5.0
        ),
        avg_private_working_set_mb=avg_priv_ws,
        samples=samples,
    )
