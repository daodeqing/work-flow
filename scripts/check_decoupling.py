#!/usr/bin/env python3
"""Static decoupling, secret, and host-path hygiene check for work-platform (stdlib only)."""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from dataclasses import asdict, dataclass
from pathlib import Path

DECOUPLING_EXTENSIONS = frozenset(
    {".rs", ".ts", ".tsx", ".js", ".mjs", ".ps1", ".sh", ".yml", ".yaml", ".toml", ".json"}
)
SKIP_DIRS = frozenset(
    {".git", "target", "node_modules", "dist", "dist-relay", "__pycache__", ".venv", "venv"}
)
DECOUPLING_SKIP_DIRS = SKIP_DIRS | {"tests"}
BINARY_EXTENSIONS = frozenset(
    {
        ".png", ".jpg", ".jpeg", ".gif", ".ico", ".icns", ".webp", ".woff", ".woff2", ".ttf", ".otf",
        ".db", ".sqlite", ".zst", ".zip", ".gz", ".tar", ".exe", ".dll", ".pdb",
        ".lib", ".rlib", ".so", ".lock",
    }
)

# First-class embedded EasyCLIProxyAPI fork paths exempt from legacy anti-CPA/LLM-proxy
# decoupling rules (still strictly scanned by check_secrets).
ECPA_EMBED_EXEMPT_PREFIXES = (
    "crates/wp-desktop/",
    "web/src/ecpa/",
)

CPA_ENDPOINT_RE = re.compile(r"(?:127\.0\.0\.1|localhost):83" + r"17", re.IGNORECASE)
READ_ONLY_CPA_USAGE_FILES = frozenset(
    {
        "crates/wp-core/src/config.rs",
        "crates/wp-core/src/usage.rs",
        "crates/wp-hub/src/routes/usage.rs",
    }
)
LLM_PROVIDER_URL_RE = re.compile(
    r"(?:"
    + r"api\.open" + r"ai\.com|"
    + r"api\.anthro" + r"pic\.com|"
    + r"generativelanguage\.google" + r"apis\.com|"
    + r"openrouter\.ai|"
    + r"api\.deep" + r"seek\.com|"
    + r"dashscope\.aliyun" + r"cs\.com"
    + r")",
    re.IGNORECASE,
)
PROXY_MUTATION_RE = re.compile(
    r"\b(?:"
    + r"HTTP_" + r"PROXY|"
    + r"HTTPS_" + r"PROXY|"
    + r"ALL_" + r"PROXY|"
    + r"ANTHROPIC_" + r"BASE_URL|"
    + r"ANTHROPIC_" + r"AUTH_TOKEN|"
    + r"OPENAI_" + r"BASE_URL"
    + r")\b"
)
LLM_SDK_DEP_RE = re.compile(
    r"(?:"
    + r"async-" + r"openai|"
    + r"@anthropic-ai/" + r"sdk|"
    + r"[\"']open" + r"ai[\"']|"
    + r"^\s*open" + r"ai\s*=|"
    + r"(?<![A-Za-z0-9_-])anthro" + r"pic(?![A-Za-z0-9_-])"
    + r")",
    re.IGNORECASE | re.MULTILINE,
)

PEM_PRIVATE_KEY_RE = re.compile(
    r"-----BEGIN (?:RSA|OPENSSH|EC|DSA|PGP) PRI" + r"VATE KEY-----"
)
GITHUB_PAT_RE = re.compile(r"\bgh" + r"[pousr]_[A-Za-z0-9]{20,}\b")
SK_API_KEY_RE = re.compile(r"\bsk" + r"-[A-Za-z0-9_-]{20,}\b")
AWS_KEY_RE = re.compile(r"\bAK" + r"IA[0-9A-Z]{16}\b")
JWT_RE = re.compile(r"\bey" + r"J[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b")
HARDCODED_SECRET_RE = re.compile(
    r"(?i)\b("
    + r"pass" + r"word|"
    + r"pass" + r"wd|"
    + r"secret_" + r"key|"
    + r"private_" + r"key|"
    + r"api_" + r"key"
    + r""")\s*[:=]\s*["']([^"'\s]{8,})["']"""
)
SAFE_PLACEHOLDER_RE = re.compile(
    r"^(?:<.*>|changeme|example.*|dummy.*|synthetic.*|wp-e2e-synthetic-.*)$",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class Violation:
    category: str
    rule: str
    file: str
    line: int
    excerpt: str


def _is_comment(line: str) -> bool:
    stripped = line.lstrip()
    return stripped.startswith("//") or stripped.startswith("#")


def _is_ecpa_exempt(rel: str) -> bool:
    return any(rel.startswith(prefix) for prefix in ECPA_EMBED_EXEMPT_PREFIXES)


def check_decoupling(repo_root: Path) -> tuple[int, list[Violation]]:
    roots = [
        repo_root / "web" / "src",
        repo_root / "deploy",
        repo_root / ".github",
        repo_root / "scripts",
    ]
    files_to_scan: list[tuple[Path, bool]] = []
    for mf in (repo_root / "Cargo.toml", repo_root / "web" / "package.json"):
        if mf.is_file():
            files_to_scan.append((mf, True))

    crates_dir = repo_root / "crates"
    if crates_dir.is_dir():
        for crate_dir in sorted(crates_dir.iterdir()):
            if not crate_dir.is_dir():
                continue
            if crate_dir.name == "wp-desktop":
                continue
            manifest = crate_dir / "Cargo.toml"
            if manifest.is_file():
                files_to_scan.append((manifest, True))
            build_rs = crate_dir / "build.rs"
            if build_rs.is_file():
                files_to_scan.append((build_rs, False))
            src_dir = crate_dir / "src"
            if src_dir.is_dir():
                roots.append(src_dir)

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
                rel = fpath.relative_to(repo_root).as_posix()
                if rel == "scripts/check_decoupling.py" or _is_ecpa_exempt(rel):
                    continue
                if fpath.suffix.lower() not in DECOUPLING_EXTENSIONS:
                    continue
                files_to_scan.append((fpath, fname in ("Cargo.toml", "package.json")))

    for doc_path in (repo_root / "docs" / "ARCHITECTURE.md", repo_root / "README.md"):
        if doc_path.is_file():
            files_to_scan.append((doc_path, False))

    violations: list[Violation] = []
    for fpath, is_manifest in files_to_scan:
        try:
            text = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        rel = fpath.relative_to(repo_root).as_posix()
        is_doc = fpath.suffix.lower() == ".md"
        for lineno, line in enumerate(text.splitlines(), start=1):
            allow_cpa_probe = rel in READ_ONLY_CPA_USAGE_FILES and "DECOUPLING_ALLOW" in line
            if CPA_ENDPOINT_RE.search(line) and not allow_cpa_probe:
                violations.append(Violation("decoupling", "CPA_ENDPOINT", rel, lineno, line.strip()[:160]))
            if "DECOUPLING_ALLOW" in line:
                continue
            if LLM_PROVIDER_URL_RE.search(line):
                violations.append(Violation("decoupling", "LLM_PROVIDER_URL", rel, lineno, line.strip()[:160]))
            if not is_doc and not _is_comment(line) and PROXY_MUTATION_RE.search(line):
                violations.append(Violation("decoupling", "PROXY_MUTATION", rel, lineno, line.strip()[:160]))
            if is_manifest and not _is_comment(line) and LLM_SDK_DEP_RE.search(line):
                violations.append(Violation("decoupling", "LLM_SDK_DEP", rel, lineno, line.strip()[:160]))

    return len(files_to_scan), violations


def check_secrets(repo_root: Path) -> tuple[int, list[Violation]]:
    scanned = 0
    violations: list[Violation] = []
    fixtures_root = (repo_root / "tests" / "fixtures").resolve()

    for cur_str, dirs, filenames in os.walk(repo_root):
        cur_path = Path(cur_str).resolve()
        dirs[:] = sorted(
            d for d in dirs
            if d not in SKIP_DIRS and (cur_path / d) != fixtures_root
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
            rel = fpath.relative_to(repo_root.resolve()).as_posix()
            for lineno, line in enumerate(text.splitlines(), start=1):
                if "SYNTHETIC_FIXTURE_ONLY" in line:
                    continue
                if PEM_PRIVATE_KEY_RE.search(line):
                    violations.append(Violation("secret", "PEM_PRIVATE_KEY", rel, lineno, "<redacted>"))
                if GITHUB_PAT_RE.search(line):
                    violations.append(Violation("secret", "GITHUB_PAT", rel, lineno, "<redacted>"))
                if SK_API_KEY_RE.search(line):
                    violations.append(Violation("secret", "SK_API_KEY", rel, lineno, "<redacted>"))
                if AWS_KEY_RE.search(line):
                    violations.append(Violation("secret", "AWS_ACCESS_KEY", rel, lineno, "<redacted>"))
                if JWT_RE.search(line):
                    violations.append(Violation("secret", "JWT_TOKEN", rel, lineno, "<redacted>"))
                match = HARDCODED_SECRET_RE.search(line)
                if match and not SAFE_PLACEHOLDER_RE.match(match.group(2)):
                    violations.append(Violation("secret", "HARDCODED_SECRET", rel, lineno, f"{match.group(1)}=<redacted>"))

    return scanned, violations


def check_home_paths(repo_root: Path) -> tuple[int, list[Violation]]:
    targets: list[Path] = [
        repo_root / ".github" / "workflows" / "ci.yml",
        repo_root / "docs" / "ARCHITECTURE.md",
        repo_root / "README.md",
    ]
    for folder in (repo_root / "scripts", repo_root / "deploy"):
        if folder.is_dir():
            targets.extend(sorted(p for p in folder.iterdir() if p.is_file()))

    home_str = str(Path.home())
    violations: list[Violation] = []
    checked = 0
    for fpath in targets:
        if not fpath.is_file():
            continue
        checked += 1
        rel = fpath.relative_to(repo_root).as_posix()
        text = fpath.read_text(encoding="utf-8", errors="replace")
        for lineno, line in enumerate(text.splitlines(), start=1):
            if home_str and home_str in line:
                violations.append(Violation("hygiene", "HOME_PATH_LEAK", rel, lineno, line.strip()[:160]))
    return checked, violations


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify strict decoupling, secret hygiene, and path isolation.")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent, help="Repository root path")
    parser.add_argument("--json", action="store_true", help="Emit JSON report")
    args = parser.parse_args()

    repo_root = args.root.resolve()
    dec_count, dec_violations = check_decoupling(repo_root)
    sec_count, sec_violations = check_secrets(repo_root)
    home_count, home_violations = check_home_paths(repo_root)
    all_violations = dec_violations + sec_violations + home_violations
    passed = len(all_violations) == 0

    if args.json:
        print(
            json.dumps(
                {
                    "passed": passed,
                    "decoupling_scanned": dec_count,
                    "secrets_scanned": sec_count,
                    "home_path_checked": home_count,
                    "violations": [asdict(v) for v in all_violations],
                },
                indent=2,
            )
        )
    else:
        print(
            f"[check_decoupling] passed={passed} "
            f"(decoupling={dec_count} files, secrets={sec_count} files, home_paths={home_count} files)"
        )
        for v in all_violations:
            print(f"  - [{v.category}:{v.rule}] {v.file}:{v.line} -> {v.excerpt}")

    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
