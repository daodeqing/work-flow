"""Modular 4-tier E2E test suites for WorkPlatform enhancements F1–F8 (E01–E08)."""

from .e01_skills_batch import get_tier1_tests as e01_tier1, get_tier2_tests as e01_tier2
from .e02_sessions_denoise import get_tier1_tests as e02_tier1, get_tier2_tests as e02_tier2
from .e03_sessions_zip import get_tier1_tests as e03_tier1, get_tier2_tests as e03_tier2
from .e04_usage_backend import get_tier1_tests as e04_tier1, get_tier2_tests as e04_tier2
from .e05_usage_ui import get_tier1_tests as e05_tier1, get_tier2_tests as e05_tier2
from .e06_ideas_capture import get_tier1_tests as e06_tier1, get_tier2_tests as e06_tier2
from .e07_perf_low_overhead import get_tier1_tests as e07_tier1, get_tier2_tests as e07_tier2
from .e08_compact_copy import get_tier1_tests as e08_tier1, get_tier2_tests as e08_tier2
from .e_tier3_pairwise import get_tier3_tests
from .e_tier4_scenarios import get_tier4_tests


def get_enhancement_tier1_tests():
    return [
        *e01_tier1(),
        *e02_tier1(),
        *e03_tier1(),
        *e04_tier1(),
        *e05_tier1(),
        *e06_tier1(),
        *e07_tier1(),
        *e08_tier1(),
    ]


def get_enhancement_tier2_tests():
    return [
        *e01_tier2(),
        *e02_tier2(),
        *e03_tier2(),
        *e04_tier2(),
        *e05_tier2(),
        *e06_tier2(),
        *e07_tier2(),
        *e08_tier2(),
    ]


__all__ = [
    "get_enhancement_tier1_tests",
    "get_enhancement_tier2_tests",
    "get_tier3_tests",
    "get_tier4_tests",
]
