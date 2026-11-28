"""Static decoupling/secret audit helpers and cross-platform process RSS/CPU measurement."""

from __future__ import annotations

import csv
import ctypes
import io
import os
import re
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

DECOUPLING_EXTENSIONS = frozenset(
    {".rs", ".ts", ".tsx", ".js", ".mjs", ".ps1", ".sh", ".yml", ".yaml", ".toml", ".json"}
)
SECRET_SKIP_DIRS = frozenset(
    {".git", "target", "node_modules", "dist", "dist-relay", "__pycache__", ".venv", "venv"}
)
BINARY_EXTENSIONS = frozenset(
    {
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".ico",
        ".icns",
        ".webp",
        ".woff",
        ".woff2",
        ".ttf",
        ".otf",
        ".db",
        ".sqlite",
        ".zst",
        ".zip",
        ".gz",
        ".tar",
        ".exe",
        ".dll",
        ".pdb",
        ".lib",
        ".rlib",
        ".so",
        ".lock",
    }
)

CPA_ENDPOINT_RE = re.compile(r"(?:127\.0\.0\.1|localhost):8317", re.IGNORECASE)
LLM_PROVIDER_URL_RE = re.compile(
    r"(?:api\.openai\.com|api\.anthropic\.com|generativelanguage\.googleapis\.com|"
    r"openrouter\.ai|api\.deepseek\.com|dashscope\.aliyuncs\.com)",
    re.IGNORECASE,
)
PROXY_MUTATION_RE = re.compile(
    r"\b(?:HTTP_PROXY|HTTPS_PROXY|ALL_PROXY|ANTHROPIC_BASE_URL|ANTHROPIC_AUTH_TOKEN|OPENAI_BASE_URL)\b"
)
LLM_SDK_DEP_RE = re.compile(
    r'(?:async-openai|@anthropic-ai/sdk|["\']openai["\']|^\s*openai\s*=|(?<![A-Za-z0-9_-])anthropic(?![A-Za-z0-9_-]))',
    re.IGNORECASE | re.MULTILINE,
)

PEM_PRIVATE_KEY_RE = re.compile(r"-----BEGIN (?:RSA|OPENSSH|EC|DSA|PGP) PRIVATE KEY-----")
GITHUB_PAT_RE = re.compile(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b")
SK_API_KEY_RE = re.compile(r"\bsk-[A-Za-z0-9_-]{20,}\b")
AWS_KEY_RE = re.compile(r"\bAKIA[0-9A-Z]{16}\b")
JWT_RE = re.compile(r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b")
HARDCODED_SECRET_RE = re.compile(
    r"""(?i)\b(password|passwd|secret_key|private_key|api_key)\s*[:=]\s*["']([^"'\s]{8,})["']"""
)
SAFE_PLACEHOLDER_RE = re.compile(
    r"^(?:<.*>|changeme|example.*|dummy.*|synthetic.*|wp-e2e-synthetic-.*)$",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class AuditViolation:
    rule: str
    file: str
    line: int
    excerpt: str


@dataclass
class DecouplingReport:
    scanned_files: int
    violations: list[AuditViolation] = field(default_factory=list)

    @property
    def passed(self) -> bool:
        return len(self.violations) == 0


@dataclass
class SecretScanReport:
    scanned_files: int
    violations: list[AuditViolation] = field(default_factory=list)

    @property
    def passed(self) -> bool:
        return len(self.violations) == 0


@dataclass
class ProcessFootprint:
    pid: int
    rss_bytes: int
    peak_rss_bytes: int
    private_bytes: int
    cpu_percent: float
    cpu_single_core_percent: float
    sample_duration_s: float
    method: str


def _is_comment_line(line: str) -> bool:
    stripped = line.lstrip()
    return stripped.startswith("//") or stripped.startswith("#")


def scan_text_decoupling(text: str, label: str = "<text>", *, is_manifest: bool = False) -> list[AuditViolation]:
    violations: list[AuditViolation] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if "DECOUPLING_ALLOW" in line:
            continue
        if CPA_ENDPOINT_RE.search(line):
            violations.append(
                AuditViolation("CPA_ENDPOINT", label, lineno, line.strip()[:160])
            )
        if LLM_PROVIDER_URL_RE.search(line):
            violations.append(
                AuditViolation("LLM_PROVIDER_URL", label, lineno, line.strip()[:160])
            )
        if not _is_comment_line(line) and PROXY_MUTATION_RE.search(line):
            violations.append(
                AuditViolation("PROXY_MUTATION", label, lineno, line.strip()[:160])
            )
        if is_manifest and not _is_comment_line(line) and LLM_SDK_DEP_RE.search(line):
            violations.append(
                AuditViolation("LLM_SDK_DEP", label, lineno, line.strip()[:160])
            )
    return violations


DECOUPLING_SKIP_DIRS = SECRET_SKIP_DIRS | {"tests"}

# First-class embedded EasyCLIProxyAPI fork paths exempt from legacy anti-CPA/LLM-proxy
# decoupling rules (still strictly scanned by scan_secrets).
ECPA_EMBED_EXEMPT_PREFIXES = (
    "crates/wp-desktop/",
    "web/src/ecpa/",
)


def _is_ecpa_exempt(rel_posix: str) -> bool:
    return any(rel_posix.startswith(prefix) for prefix in ECPA_EMBED_EXEMPT_PREFIXES)


def scan_decoupling(repo_root: Path) -> DecouplingReport:
    roots: list[Path] = [
        repo_root / "web" / "src",
        repo_root / "deploy",
        repo_root / ".github",
        repo_root / "scripts",
    ]
    manifest_files: list[Path] = [
        repo_root / "Cargo.toml",
        repo_root / "web" / "package.json",
    ]
    extra_files: list[Path] = []
    crates_dir = repo_root / "crates"
    if crates_dir.is_dir():
        for crate_dir in sorted(crates_dir.iterdir()):
            if not crate_dir.is_dir():
                continue
            if crate_dir.name == "wp-desktop":
                continue
            crate_manifest = crate_dir / "Cargo.toml"
            if crate_manifest.is_file():
                manifest_files.append(crate_manifest)
            crate_build_rs = crate_dir / "build.rs"
            if crate_build_rs.is_file():
                extra_files.append(crate_build_rs)
            crate_src = crate_dir / "src"
            if crate_src.is_dir():
                roots.append(crate_src)

    files_to_scan: list[tuple[Path, bool]] = []
    for mf in manifest_files:
        if mf.is_file():
            files_to_scan.append((mf, True))
    for ef in extra_files:
        if ef.is_file():
            files_to_scan.append((ef, False))

    ecpa_web_dir = (repo_root / "web" / "src" / "ecpa").resolve()
    for base in roots:
        if not base.exists():
            continue
        for root_str, dirs, filenames in os.walk(base):
            cur_dir = Path(root_str).resolve()
            dirs[:] = sorted(
                d for d in dirs
                if d not in DECOUPLING_SKIP_DIRS and (cur_dir / d) != ecpa_web_dir
            )
            for fname in sorted(filenames):
                fpath = Path(root_str) / fname
                rel_posix = fpath.relative_to(repo_root).as_posix()
                if rel_posix == "scripts/check_decoupling.py" or _is_ecpa_exempt(rel_posix):
                    continue
                if fpath.suffix.lower() not in DECOUPLING_EXTENSIONS:
                    continue
                is_mf = fname in ("Cargo.toml", "package.json")
                files_to_scan.append((fpath, is_mf))

    violations: list[AuditViolation] = []
    for fpath, is_mf in files_to_scan:
        try:
            content = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        rel = fpath.relative_to(repo_root).as_posix()
        violations.extend(scan_text_decoupling(content, rel, is_manifest=is_mf))

    return DecouplingReport(scanned_files=len(files_to_scan), violations=violations)


def scan_text_secrets(text: str, label: str = "<text>") -> list[AuditViolation]:
    violations: list[AuditViolation] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if "SYNTHETIC_FIXTURE_ONLY" in line:
            continue
        if PEM_PRIVATE_KEY_RE.search(line):
            violations.append(AuditViolation("PEM_PRIVATE_KEY", label, lineno, "<redacted PEM header>"))
        if GITHUB_PAT_RE.search(line):
            violations.append(AuditViolation("GITHUB_PAT", label, lineno, "<redacted GitHub token>"))
        if SK_API_KEY_RE.search(line):
            violations.append(AuditViolation("SK_API_KEY", label, lineno, "<redacted sk- key>"))
        if AWS_KEY_RE.search(line):
            violations.append(AuditViolation("AWS_ACCESS_KEY", label, lineno, "<redacted AKIA key>"))
        if JWT_RE.search(line):
            violations.append(AuditViolation("JWT_TOKEN", label, lineno, "<redacted JWT>"))
        m = HARDCODED_SECRET_RE.search(line)
        if m:
            val = m.group(2)
            if not SAFE_PLACEHOLDER_RE.match(val):
                violations.append(
                    AuditViolation("HARDCODED_SECRET", label, lineno, f"{m.group(1)}=<redacted>")
                )
    return violations


def scan_secrets(root: Path, *, include_fixtures: bool = False) -> SecretScanReport:
    scanned = 0
    violations: list[AuditViolation] = []
    fixtures_root = (root / "tests" / "fixtures").resolve()

    for cur_str, dirs, filenames in os.walk(root):
        cur_path = Path(cur_str).resolve()
        dirs[:] = sorted(
            d
            for d in dirs
            if d not in SECRET_SKIP_DIRS
            and (include_fixtures or (cur_path / d) != fixtures_root)
        )
        for fname in sorted(filenames):
            fpath = cur_path / fname
            if fpath.suffix.lower() in BINARY_EXTENSIONS:
                continue
            try:
                raw = fpath.read_bytes()
            except OSError:
                continue
            if b"\x00" in raw[:4096]:
                continue
            scanned += 1
            text = raw.decode("utf-8", errors="replace")
            try:
                label = fpath.relative_to(root).as_posix()
            except ValueError:
                label = str(fpath)
            violations.extend(scan_text_secrets(text, label))

    return SecretScanReport(scanned_files=scanned, violations=violations)


def _measure_windows(pid: int, sample_duration_s: float) -> ProcessFootprint:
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
        _fields_ = [
            ("dwLowDateTime", wintypes.DWORD),
            ("dwHighDateTime", wintypes.DWORD),
        ]

    def _ft_to_int(ft: FILETIME) -> int:
        return (ft.dwHighDateTime << 32) | ft.dwLowDateTime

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

    handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
    if not handle:
        handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)

    if handle:
        try:
            ct0, et0, kt0, ut0 = FILETIME(), FILETIME(), FILETIME(), FILETIME()
            ct1, et1, kt1, ut1 = FILETIME(), FILETIME(), FILETIME(), FILETIME()
            has_t0 = bool(
                kernel32.GetProcessTimes(
                    handle, ctypes.byref(ct0), ctypes.byref(et0), ctypes.byref(kt0), ctypes.byref(ut0)
                )
            )
            t_wall0 = time.perf_counter_ns()
            if sample_duration_s > 0:
                time.sleep(sample_duration_s)
            t_wall1 = time.perf_counter_ns()
            has_t1 = bool(
                kernel32.GetProcessTimes(
                    handle, ctypes.byref(ct1), ctypes.byref(et1), ctypes.byref(kt1), ctypes.byref(ut1)
                )
            )

            counters = PROCESS_MEMORY_COUNTERS_EX()
            counters.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS_EX)
            ok_mem = bool(psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb))
            if ok_mem:
                cpu_single = 0.0
                cpu_total = 0.0
                if has_t0 and has_t1:
                    delta_cpu_ns = (
                        (_ft_to_int(kt1) + _ft_to_int(ut1))
                        - (_ft_to_int(kt0) + _ft_to_int(ut0))
                    ) * 100
                    delta_wall_ns = max(1, t_wall1 - t_wall0)
                    cpu_single = (delta_cpu_ns / delta_wall_ns) * 100.0
                    cpu_count = max(1, os.cpu_count() or 1)
                    cpu_total = cpu_single / cpu_count

                return ProcessFootprint(
                    pid=pid,
                    rss_bytes=int(counters.WorkingSetSize),
                    peak_rss_bytes=int(counters.PeakWorkingSetSize),
                    private_bytes=int(counters.PrivateUsage or counters.PagefileUsage),
                    cpu_percent=round(cpu_total, 3),
                    cpu_single_core_percent=round(cpu_single, 3),
                    sample_duration_s=sample_duration_s,
                    method="win32_ctypes_psapi",
                )
        finally:
            kernel32.CloseHandle(handle)

    # Fallback via tasklist
    proc = subprocess.run(
        ["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=True,
    )
    rows = list(csv.reader(io.StringIO(proc.stdout.strip())))
    if not rows or len(rows[0]) < 5:
        raise RuntimeError(f"Unable to measure PID {pid} via tasklist: {proc.stdout!r}")
    mem_str = rows[0][4]
    digits = re.sub(r"[^0-9]", "", mem_str)
    rss_bytes = int(digits) * 1024 if digits else 0
    return ProcessFootprint(
        pid=pid,
        rss_bytes=rss_bytes,
        peak_rss_bytes=rss_bytes,
        private_bytes=rss_bytes,
        cpu_percent=0.0,
        cpu_single_core_percent=0.0,
        sample_duration_s=sample_duration_s,
        method="win32_tasklist_fallback",
    )


def _read_linux_proc_cpu_ticks(pid: int) -> int:
    stat_text = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
    rparen = stat_text.rfind(")")
    fields = stat_text[rparen + 2 :].split()
    # fields[11] = utime, fields[12] = stime (0-indexed after state)
    return int(fields[11]) + int(fields[12])


def _measure_linux(pid: int, sample_duration_s: float) -> ProcessFootprint:
    ticks0 = _read_linux_proc_cpu_ticks(pid)
    wall0 = time.perf_counter()
    if sample_duration_s > 0:
        time.sleep(sample_duration_s)
    ticks1 = _read_linux_proc_cpu_ticks(pid)
    wall1 = time.perf_counter()

    clk_tck = os.sysconf(os.sysconf_names["SC_CLK_TCK"])
    delta_cpu_s = (ticks1 - ticks0) / max(1, clk_tck)
    delta_wall_s = max(1e-6, wall1 - wall0)
    cpu_single = (delta_cpu_s / delta_wall_s) * 100.0
    cpu_total = cpu_single / max(1, os.cpu_count() or 1)

    status_text = Path(f"/proc/{pid}/status").read_text(encoding="utf-8")
    rss_kb = 0
    hwm_kb = 0
    for line in status_text.splitlines():
        if line.startswith("VmRSS:"):
            rss_kb = int(line.split()[1])
        elif line.startswith("VmHWM:"):
            hwm_kb = int(line.split()[1])

    return ProcessFootprint(
        pid=pid,
        rss_bytes=rss_kb * 1024,
        peak_rss_bytes=(hwm_kb or rss_kb) * 1024,
        private_bytes=rss_kb * 1024,
        cpu_percent=round(cpu_total, 3),
        cpu_single_core_percent=round(cpu_single, 3),
        sample_duration_s=sample_duration_s,
        method="linux_procfs",
    )


def measure_process_footprint(pid: int, sample_duration_s: float = 1.0) -> ProcessFootprint:
    if sys.platform == "win32":
        return _measure_windows(pid, sample_duration_s)
    if sys.platform.startswith("linux"):
        return _measure_linux(pid, sample_duration_s)
    raise NotImplementedError(f"Unsupported platform for RSS/CPU measurement: {sys.platform}")
