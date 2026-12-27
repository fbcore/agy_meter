"""Parsers for agy acp /usage markdown, agy usage --json, and agy login --status."""

from __future__ import annotations

import json
import re
from datetime import datetime, timedelta, timezone, tzinfo

from agy_meter.storage.models import BucketReading

_TZ_OFFSETS: dict[str, int] = {
    "UTC": 0,
    "GMT": 0,
    "KST": 9,
    "JST": 9,
    "PST": -8,
    "PDT": -7,
    "EST": -5,
    "EDT": -4,
    "CST": -6,
    "CDT": -5,
    "MST": -7,
    "MDT": -6,
    "CET": 1,
    "CEST": 2,
    "IST": 5,  # fallback; handled below
}

_GROUP_RE = re.compile(r"^\s*-\s+\*\*(.+?)\*\*\s*$")
_BUCKET_RE = re.compile(r"^\s*-\s+([^:]+):\s*(.+?)\s*$")
_PCT_RE = re.compile(r"([0-9]+(?:\.[0-9]+)?)\s*%")
_RESET_RE = re.compile(
    r"\(resets\s+(\d{4}-\d{2}-\d{2}\s+\d{2}:\d{2}(?::\d{2})?)(?:\s+([A-Za-z0-9_+\-:]+))?\)",
    re.IGNORECASE,
)
_LOGIN_EMAIL_RE = re.compile(r"Signed in as\s+([^\s(]+)", re.IGNORECASE)
_LOG_EMAIL_RE = re.compile(
    r"(?:applyAuthResult:\s*email=|authenticated successfully as\s+)([^\s,]+)",
    re.IGNORECASE,
)


def _resolve_tz(label: str | None, fallback_tz: tzinfo | None = None) -> tzinfo:
    local_tz = fallback_tz or datetime.now().astimezone().tzinfo or timezone.utc
    if not label:
        return local_tz
    upper = label.upper()
    if upper == "Z":
        return timezone.utc
    if upper == "IST":
        return timezone(timedelta(hours=5, minutes=30))
    m = re.fullmatch(r"([+-])(\d{1,2}):?(\d{2})?", label)
    if m:
        sign = 1 if m.group(1) == "+" else -1
        hh = int(m.group(2))
        mm = int(m.group(3) or "0")
        return timezone(timedelta(minutes=sign * (hh * 60 + mm)))
    if upper in _TZ_OFFSETS:
        return timezone(timedelta(hours=_TZ_OFFSETS[upper]))
    local_name = datetime.now().astimezone().tzname() or ""
    if upper == local_name.upper():
        return local_tz
    return local_tz


def _parse_reset_datetime(dt_str: str, tz_label: str | None) -> float | None:
    fmt = "%Y-%m-%d %H:%M:%S" if dt_str.count(":") == 2 else "%Y-%m-%d %H:%M"
    try:
        naive = datetime.strptime(dt_str.strip(), fmt)
    except ValueError:
        return None
    tz = _resolve_tz(tz_label)
    return naive.replace(tzinfo=tz).timestamp()


def _parse_iso_ts(raw: str | None) -> float | None:
    if not raw:
        return None
    text = raw.strip()
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(text)
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.timestamp()


def _normalize_window(name: str) -> str | None:
    low = name.strip().lower()
    if "week" in low:
        return "weekly"
    if "five hour" in low or "5-hour" in low or "5 hour" in low or low == "5h":
        return "5h"
    return None


def parse_acp_usage_markdown(text: str) -> list[BucketReading]:
    """Parse markdown emitted by `agy acp` in response to `/usage`."""
    readings: list[BucketReading] = []
    in_quota = False
    current_group: str | None = None

    for raw_line in text.splitlines():
        stripped = raw_line.strip()
        if not stripped:
            continue
        if stripped.startswith("###"):
            in_quota = "quota" in stripped.lower()
            current_group = None
            continue
        if not in_quota:
            continue

        mg = _GROUP_RE.match(raw_line)
        if mg:
            current_group = mg.group(1).strip()
            continue

        if current_group is None:
            continue

        mb = _BUCKET_RE.match(raw_line)
        if not mb:
            continue

        label, value_part = mb.group(1).strip(), mb.group(2).strip()
        window = _normalize_window(label)
        if window is None:
            continue

        if "disabled" in value_part.lower():
            readings.append(
                BucketReading(
                    model_group=current_group,
                    bucket_window=window,
                    raw_remaining_pct=0.0,
                    reset_ts=None,
                    disabled=True,
                    raw_description=value_part,
                )
            )
            continue

        mp = _PCT_RE.search(value_part)
        if not mp:
            continue
        pct = float(mp.group(1))
        pct = max(0.0, min(100.0, pct))

        reset_ts: float | None = None
        mr = _RESET_RE.search(value_part)
        if mr:
            reset_ts = _parse_reset_datetime(mr.group(1), mr.group(2))

        readings.append(
            BucketReading(
                model_group=current_group,
                bucket_window=window,
                raw_remaining_pct=pct,
                reset_ts=reset_ts,
                disabled=False,
                raw_description=value_part,
            )
        )

    return readings


def parse_cli_usage_json(raw_json: str) -> list[BucketReading]:
    """Parse JSON emitted by `agy usage --json`."""
    raw_json = raw_json.strip()
    if not raw_json:
        return []
    payload = json.loads(raw_json)
    cmd = payload.get("command") or {}
    data = cmd.get("data") or {}
    groups = data.get("groups") or []
    readings: list[BucketReading] = []

    for group in groups:
        group_name = str(group.get("name") or "").strip()
        if not group_name:
            continue
        for bucket in group.get("buckets") or []:
            window = str(bucket.get("window") or "").strip().lower()
            if window not in ("weekly", "5h"):
                window = _normalize_window(str(bucket.get("name") or "")) or ""
            if window not in ("weekly", "5h"):
                continue
            disabled = bool(bucket.get("disabled", False))
            frac = bucket.get("remaining_fraction")
            if disabled or frac is None:
                pct = 0.0 if disabled else 100.0
            else:
                pct = max(0.0, min(100.0, float(frac) * 100.0))
            reset_ts = _parse_iso_ts(bucket.get("reset_time"))
            readings.append(
                BucketReading(
                    model_group=group_name,
                    bucket_window=window,
                    raw_remaining_pct=pct,
                    reset_ts=reset_ts,
                    disabled=disabled,
                    raw_description=str(bucket.get("description") or ""),
                )
            )
    return readings


def parse_login_status(text: str) -> str | None:
    """Extract account email from `agy login --status` output."""
    m = _LOGIN_EMAIL_RE.search(text or "")
    return m.group(1).strip() if m else None


def parse_email_from_acp_log(log_text: str) -> str | None:
    """Extract the latest authenticated account email from an ACP server log."""
    matches = _LOG_EMAIL_RE.findall(log_text or "")
    return matches[-1].strip() if matches else None
