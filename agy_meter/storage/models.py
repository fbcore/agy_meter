"""Data models for accounts, quota samples, reset events, and analytics."""

from __future__ import annotations

from dataclasses import dataclass, field
from datetime import datetime, timedelta

ACCOUNT_PALETTE: tuple[str, ...] = (
    "#5B8DEF",  # muted slate blue
    "#8B7ED8",  # muted indigo-violet
    "#4E9F78",  # muted sage green
    "#C98A4B",  # muted ochre
    "#B86B82",  # muted dusty rose
    "#4B9AA0",  # muted teal
    "#8E94A3",  # neutral slate
    "#C96A6A",  # muted brick
)


def infer_scale_factor(tier_id: str | None, tier_name: str | None) -> float:
    """Return 20.0 for Ultra 20x, 5.0 for Ultra / Team Premium, 1.0 otherwise."""
    tid = (tier_id or "").lower()
    tname = (tier_name or "").lower()
    if "20x" in tid or "20x" in tname:
        return 20.0
    if "ultra" in tid or "ultra" in tname or "team premium" in tname:
        return 5.0
    return 1.0


def format_duration_ko(seconds: float) -> str:
    """Format a duration in seconds as concise Korean text."""
    sec = max(0, int(round(seconds)))
    days, rem = divmod(sec, 86400)
    hours, rem = divmod(rem, 3600)
    minutes, s = divmod(rem, 60)
    if days > 0:
        if hours > 0:
            return f"{days}일 {hours}시간"
        return f"{days}일"
    if hours > 0:
        if minutes > 0:
            return f"{hours}시간 {minutes}분"
        return f"{hours}시간"
    if minutes > 0:
        return f"{minutes}분"
    return f"{s}초"


def format_duration_compact(seconds: float) -> str:
    sec = max(0, int(round(seconds)))
    days, rem = divmod(sec, 86400)
    hours, rem = divmod(rem, 3600)
    minutes = rem // 60
    if days > 0:
        return f"{days}d {hours}h"
    if hours > 0:
        return f"{hours}h {minutes:02d}m"
    return f"{minutes}m"


def short_account_label(email: str) -> str:
    if not email:
        return "알 수 없음"
    local = email.split("@", 1)[0]
    return local if len(local) <= 18 else local[:16] + "…"


_WEEKDAYS_KO: tuple[str, ...] = ("월", "화", "수", "목", "금", "토", "일")


def format_absolute_reset_time(
    reset_ts: float,
    now_ts: float,
    bucket_window: str = "5h",
    compact: bool = False,
) -> str:
    """Format a reset timestamp as human-readable absolute local time."""
    reset_dt = datetime.fromtimestamp(reset_ts)
    now_dt = datetime.fromtimestamp(now_ts)
    hm = reset_dt.strftime("%H:%M")
    if reset_dt.date() == now_dt.date():
        return hm if compact else f"오늘 {hm}"
    if reset_dt.date() == (now_dt + timedelta(days=1)).date():
        return f"내일 {hm}"
    if compact:
        return reset_dt.strftime("%m/%d %H:%M")
    wd = _WEEKDAYS_KO[reset_dt.weekday()]
    return f"{reset_dt.strftime('%m/%d')}({wd}) {hm}"


def format_reset_display(
    reset_ts: float | None,
    now_ts: float,
    bucket_window: str = "5h",
    fmt: str = "absolute",
    compact: bool = False,
) -> tuple[str, str]:
    """Return (label_text, tooltip_text) for a bucket reset timestamp."""
    if reset_ts is None:
        return "타이머 미시작", "첫 요청 시 5시간 타이머가 시작됩니다."

    rem = reset_ts - now_ts
    abs_str = format_absolute_reset_time(reset_ts, now_ts, bucket_window, compact=compact)
    full_dt = datetime.fromtimestamp(reset_ts)
    wd = _WEEKDAYS_KO[full_dt.weekday()]
    full_dt_str = f"{full_dt.strftime('%Y-%m-%d')}({wd}) {full_dt.strftime('%H:%M')}"

    if rem <= 0:
        if compact:
            return f"리셋 대기 {abs_str}", f"예정 리셋 시각: {full_dt_str}"
        return f"리셋 대기 ({abs_str})", f"예정 리셋 시각 경과: {full_dt_str}"

    rel_compact = format_duration_compact(rem)
    rel_ko = format_duration_ko(rem)

    if fmt == "relative":
        if compact:
            return f"리셋 {rel_compact}", f"리셋 시각: {full_dt_str}"
        return f"{rel_compact} 후 리셋", f"리셋 시각: {full_dt_str}"
    if fmt == "both":
        if compact:
            return f"리셋 {abs_str}", f"{full_dt_str} · 남은 시간 {rel_ko}"
        return f"{abs_str} ({rel_compact})", f"{full_dt_str} · 남은 시간 {rel_ko}"
    # default: absolute
    if compact:
        return f"리셋 {abs_str}", f"{full_dt_str} · 남은 시간 {rel_ko}"
    return f"{abs_str} 리셋", f"남은 시간: {rel_ko} ({full_dt_str})"


@dataclass
class AccountInfo:
    email: str
    tier_id: str | None = None
    tier_name: str | None = None
    detected_scale: float = 1.0
    scale_override: float | None = None
    color_hex: str = ACCOUNT_PALETTE[0]
    meter_session_id: str | None = None
    warmup_session_id: str | None = None
    warmup_turn_count: int = 0
    first_seen_ts: float = 0.0
    last_seen_ts: float = 0.0

    @property
    def effective_scale(self) -> float:
        if self.scale_override is not None and self.scale_override > 0:
            return float(self.scale_override)
        return float(self.detected_scale or 1.0)

    @property
    def max_pct(self) -> float:
        return 100.0 * self.effective_scale

    @property
    def tier_display(self) -> str:
        scale = self.effective_scale
        if scale >= 19.5:
            return "Ultra 20x"
        if scale >= 4.5:
            return "Ultra 5x"
        name = (self.tier_name or "").strip()
        if not name or name.lower() == "google ai pro":
            return "Pro"
        if name.lower().startswith("google ai "):
            return name[10:].strip()
        return name


@dataclass
class BucketReading:
    model_group: str
    bucket_window: str  # "5h" or "weekly"
    raw_remaining_pct: float  # 0..100
    reset_ts: float | None = None
    disabled: bool = False
    raw_description: str = ""


@dataclass
class BucketSample:
    ts: float
    account_email: str
    model_group: str
    bucket_window: str
    raw_remaining_pct: float
    scale_factor: float
    scaled_remaining_pct: float
    reset_ts: float | None = None
    disabled: bool = False
    source: str = "acp"
    id: int | None = None


@dataclass
class UsageSnapshot:
    ts: float
    account_email: str
    tier_id: str | None
    tier_name: str | None
    scale_factor: float
    buckets: list[BucketReading] = field(default_factory=list)
    source: str = "acp"

    def find_bucket(self, model_group: str, bucket_window: str) -> BucketReading | None:
        for b in self.buckets:
            if b.model_group == model_group and b.bucket_window == bucket_window:
                return b
        return None


@dataclass
class WarmupRecord:
    ts: float
    account_email: str
    model_group: str
    reset_cycle_key: str | None
    model_used: str
    status: str  # "success" | "error" | "skipped"
    detail: str = ""
    id: int | None = None


@dataclass
class ResetEvent:
    ts: float
    account_email: str
    model_group: str
    bucket_window: str
    kind: str  # "early_reset" | "scheduled_reset"
    prev_raw_pct: float
    curr_raw_pct: float
    scale_factor: float
    prev_scaled_pct: float
    curr_scaled_pct: float
    expected_reset_ts: float | None = None
    new_reset_ts: float | None = None
    early_by_sec: float = 0.0
    id: int | None = None


@dataclass
class UsableRecoveryEvent:
    ts: float
    account_email: str
    model_group: str
    bucket_window: str
    prev_raw_pct: float
    prev_disabled: bool
    curr_raw_pct: float
    scale_factor: float
    curr_scaled_pct: float
    new_reset_ts: float | None = None


@dataclass
class BurnRateEstimate:
    burn_rate_per_hour: float = 0.0  # Pro-equivalent %/h (scaled)
    raw_burn_rate_per_hour: float = 0.0  # raw 0..100 %/h
    eta_ts: float | None = None
    seconds_until_empty: float | None = None
    will_exhaust_before_reset: bool | None = None
    status: str = "insufficient_data"  # "burning" | "idle" | "depleted" | "disabled" | "insufficient_data"
    sample_count: int = 0
    span_seconds: float = 0.0


@dataclass
class SeriesPoint:
    ts: float
    value: float  # scaled %/h for burn_rate, scaled % for remaining
    raw_pct: float
    scaled_pct: float
    burn_rate_per_hour: float | None = None
    reset_ts: float | None = None
    scale_factor: float = 1.0


@dataclass
class AccountSeries:
    account_email: str
    color_hex: str
    scale_factor: float
    segments: list[list[SeriesPoint]] = field(default_factory=list)
    reset_markers: list[float] = field(default_factory=list)
    projection: list[tuple[float, float]] = field(default_factory=list)


@dataclass
class FiveHourBandSegment:
    t_start: float
    t_end: float
    ceil_scaled_pct: float
    floor_scaled_pct: float
    raw_5h_remaining: float
    is_current: bool = False
    account_email: str = ""
