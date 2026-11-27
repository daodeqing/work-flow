"""Session ZIP export integrity, manifest.json, and SHA-256 verification helpers (stdlib only)."""

from __future__ import annotations

import hashlib
import io
import json
import zipfile
from typing import Any


def assert_safe_zip_member_path(member_name: str) -> None:
    if not member_name or member_name.startswith(("/", "\\")):
        raise AssertionError(f"Unsafe ZIP member path (absolute): {member_name!r}")
    if "\\" in member_name:
        raise AssertionError(f"Unsafe ZIP member path (backslash): {member_name!r}")
    if ":" in member_name:
        raise AssertionError(f"Unsafe ZIP member path (colon/drive): {member_name!r}")
    parts = member_name.split("/")
    if any(p == ".." for p in parts):
        raise AssertionError(f"Unsafe ZIP member path (traversal '..'): {member_name!r}")


def validate_session_export_zip(
    zip_bytes: bytes,
    *,
    expected_min_sessions: int = 1,
    expected_ids: list[str] | None = None,
) -> dict[str, Any]:
    """Validate an exported session .zip archive against PROJECT.md § Interface Contracts #2."""
    assert len(zip_bytes) > 22, f"ZIP payload too small ({len(zip_bytes)} bytes)"
    assert zip_bytes[:2] == b"PK", f"Missing ZIP magic PK header: {zip_bytes[:4]!r}"

    with zipfile.ZipFile(io.BytesIO(zip_bytes), "r") as zf:
        bad_member = zf.testzip()
        assert bad_member is None, f"ZIP CRC/integrity failure on member: {bad_member}"

        names = zf.namelist()
        assert "manifest.json" in names, f"ZIP missing manifest.json; entries={names}"

        for info in zf.infolist():
            assert_safe_zip_member_path(info.filename)

        manifest_raw = zf.read("manifest.json").decode("utf-8")
        manifest = json.loads(manifest_raw)
        assert isinstance(manifest, dict), f"manifest.json must be JSON object: {manifest!r}"
        assert manifest.get("kind") == "wp-session-export", (
            f"Expected kind=='wp-session-export', got {manifest.get('kind')!r}"
        )
        assert manifest.get("packageVersion") == 1, (
            f"Expected packageVersion==1, got {manifest.get('packageVersion')!r}"
        )
        assert isinstance(manifest.get("exportedAt"), str) and manifest["exportedAt"].strip(), (
            f"manifest.exportedAt missing/empty: {manifest!r}"
        )

        sessions = manifest.get("sessions")
        assert isinstance(sessions, list), f"manifest.sessions must be list: {manifest!r}"
        assert len(sessions) >= expected_min_sessions, (
            f"Expected >= {expected_min_sessions} exported sessions, got {len(sessions)}"
        )

        extracted: dict[str, dict[str, Any]] = {}
        seen_ids: list[str] = []
        seen_file_entries: set[str] = set()

        for entry in sessions:
            assert isinstance(entry, dict)
            for req_key in (
                "id",
                "client",
                "externalSessionId",
                "title",
                "updatedAt",
                "messageCount",
                "fileEntry",
                "sizeBytes",
                "sha256",
            ):
                assert req_key in entry, f"manifest session entry missing {req_key!r}: {entry!r}"

            sid = str(entry["id"])
            seen_ids.append(sid)
            file_entry = str(entry["fileEntry"])
            assert_safe_zip_member_path(file_entry)
            assert file_entry.startswith("files/"), (
                f"Expected fileEntry under files/, got {file_entry!r}"
            )
            assert file_entry not in seen_file_entries, f"Duplicate fileEntry in ZIP: {file_entry}"
            seen_file_entries.add(file_entry)
            assert file_entry in names, f"Missing fileEntry {file_entry!r} in ZIP archive"

            file_bytes = zf.read(file_entry)
            actual_size = len(file_bytes)
            actual_sha = hashlib.sha256(file_bytes).hexdigest()
            assert int(entry["sizeBytes"]) == actual_size, (
                f"sizeBytes mismatch for {file_entry}: manifest={entry['sizeBytes']} actual={actual_size}"
            )
            assert str(entry["sha256"]).lower() == actual_sha, (
                f"sha256 mismatch for {file_entry}: manifest={entry['sha256']} actual={actual_sha}"
            )

            conv_json = json.loads(file_bytes.decode("utf-8"))
            assert isinstance(conv_json, dict), f"{file_entry} must parse as JSON object"
            assert isinstance(conv_json.get("messages"), list), (
                f"{file_entry} missing messages[] list"
            )

            folder_prefix = file_entry.rsplit("/", 1)[0]
            md_entry = f"{folder_prefix}/conversation.md"
            assert md_entry in names, f"Missing {md_entry!r} beside {file_entry!r}"
            md_text = zf.read(md_entry).decode("utf-8")
            assert len(md_text.strip()) > 0, f"Empty {md_entry}"

            raw_bytes: bytes | None = None
            raw_entry = entry.get("rawEntry")
            if raw_entry:
                assert_safe_zip_member_path(str(raw_entry))
                assert str(raw_entry) in names, f"Manifest rawEntry {raw_entry!r} missing from ZIP"
                raw_bytes = zf.read(str(raw_entry))

            extracted[sid] = {
                "entry": entry,
                "conversation_json": conv_json,
                "conversation_md": md_text,
                "raw_bytes": raw_bytes,
            }

        if expected_ids is not None:
            for exp_id in expected_ids:
                assert exp_id in extracted, (
                    f"Expected session id {exp_id!r} not found in manifest sessions {seen_ids}"
                )

    return {
        "manifest": manifest,
        "sessions": extracted,
        "names": names,
    }
