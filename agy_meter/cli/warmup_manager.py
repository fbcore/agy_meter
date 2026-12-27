"""Low-overhead post-reset auto-warmup manager (runs strictly on regular polls)."""

from __future__ import annotations

import time
from dataclasses import dataclass
from datetime import datetime

from agy_meter.cli.acp_client import AcpClientError, PersistentAcpClient
from agy_meter.config import AppConfig
from agy_meter.i18n import format_absolute_time, tr
from agy_meter.storage.db import UsageDatabase
from agy_meter.storage.models import (
    BucketReading,
    ResetEvent,
    UsageSnapshot,
    WarmupRecord,
)

MAX_WARMUP_SESSION_TURNS = 8


@dataclass
class WarmupCandidate:
    model_group: str
    reason: str  # "scheduled_reset" | "early_reset" | "idle_100"
    reset_cycle_key: str


def is_within_active_hours(ts: float, config: AppConfig) -> bool:
    return is_hour_in_active_window(
        datetime.fromtimestamp(ts).hour,
        config.warmup_active_hours_enabled,
        config.warmup_start_hour,
        config.warmup_end_hour,
    )


def is_hour_in_active_window(
    hour: int,
    active_hours_enabled: bool,
    start_hour: int,
    end_hour: int,
) -> bool:
    if not active_hours_enabled:
        return True
    start = int(start_hour) % 24
    end = int(end_hour)
    if end == 24:
        return hour >= start
    end = end % 24
    if start == end:
        return True
    if start < end:
        return start <= hour < end
    return hour >= start or hour < end


def describe_warmup_preview(
    enabled_groups: dict[str, bool],
    warmup_models: dict[str, tuple[str, str]],
    warmup_on_idle_100: bool,
    active_hours_enabled: bool,
    start_hour: int,
    end_hour: int,
    latest_snapshot: UsageSnapshot | None,
    now_ts: float,
) -> str:
    """Build a concise localized preview of what auto-warmup will do next."""
    active_groups = [g for g, on in enabled_groups.items() if on]
    if not active_groups:
        return tr("warmup_prev_all_off")

    hour_now = datetime.fromtimestamp(now_ts).hour
    if not active_hours_enabled:
        time_line = tr("warmup_prev_24h")
    elif is_hour_in_active_window(hour_now, True, start_hour, end_hour):
        time_line = tr("warmup_prev_active", start=start_hour, end=end_hour)
    else:
        time_line = tr("warmup_prev_quiet", start=start_hour, end=end_hour)

    lines = [time_line]
    for group in active_groups:
        m_id, effort = warmup_models.get(group, ("gemini-4-hydrogen", "low"))
        model_label = f"{m_id} / {effort}"
        b5 = latest_snapshot.find_bucket(group, "5h") if latest_snapshot else None
        bw = latest_snapshot.find_bucket(group, "weekly") if latest_snapshot else None

        if b5 is not None and b5.disabled:
            lines.append(tr("warmup_prev_skip_dis", group=group))
        elif bw is not None and (bw.disabled or bw.raw_remaining_pct <= 0.0):
            lines.append(tr("warmup_prev_skip_wk", group=group))
        elif b5 is not None and b5.raw_remaining_pct >= 100.0 and b5.reset_ts is None:
            if warmup_on_idle_100:
                lines.append(tr("warmup_prev_idle_go", group=group, model=model_label))
            else:
                lines.append(tr("warmup_prev_idle_wait", group=group))
        elif b5 is not None and b5.reset_ts is not None:
            abs_rst = format_absolute_time(b5.reset_ts, now_ts, compact=True)
            lines.append(tr("warmup_prev_after", group=group, rst=abs_rst, model=model_label))
        else:
            lines.append(tr("warmup_prev_wait", group=group, model=model_label))

    return "\n".join(lines)


def evaluate_candidates(
    account_email: str,
    buckets: list[BucketReading],
    prev_reset_by_group: dict[str, float | None],
    now_ts: float,
    config: AppConfig,
    db: UsageDatabase,
    early_reset_groups: set[str] | None = None,
) -> list[WarmupCandidate]:
    """Pure decision helper evaluated strictly on normal poll ticks."""
    if not account_email or not is_within_active_hours(now_ts, config):
        return []

    early_groups = early_reset_groups or set()
    by_group: dict[str, dict[str, BucketReading]] = {}
    for b in buckets:
        by_group.setdefault(b.model_group, {})[b.bucket_window] = b

    cooldown_sec = max(5, int(config.warmup_cooldown_min)) * 60.0
    candidates: list[WarmupCandidate] = []

    for group_name, windows in by_group.items():
        if not config.is_group_warmup_enabled(group_name):
            continue
        b5 = windows.get("5h")
        bw = windows.get("weekly")
        if b5 is None or b5.disabled:
            continue
        if bw is not None and (bw.disabled or bw.raw_remaining_pct <= 0.0):
            continue
        if b5.raw_remaining_pct < 100.0:
            continue

        prev_reset_ts = prev_reset_by_group.get(group_name)
        reason: str | None = None
        cycle_key: str | None = None

        if group_name in early_groups and (b5.reset_ts is None or (prev_reset_ts is not None and b5.reset_ts <= prev_reset_ts)):
            reason = "early_reset"
            cycle_key = f"early:{int(now_ts // 300)}"
        elif prev_reset_ts is not None and now_ts >= prev_reset_ts:
            if b5.reset_ts is None or b5.reset_ts <= prev_reset_ts:
                reason = "scheduled_reset"
                cycle_key = f"reset:{int(prev_reset_ts)}"
        elif config.warmup_on_idle_100 and b5.reset_ts is None:
            reason = "idle_100"
            # Bucket idle key per hour to avoid repeated firings in the same hour
            cycle_key = f"idle:{int(now_ts // 3600)}"

        if reason is None or cycle_key is None:
            continue

        # Idempotency: already succeeded for this cycle key
        if db.get_last_successful_warmup_for_cycle(account_email, group_name, cycle_key) is not None:
            continue

        # Cooldown guard across all attempts
        last_evt = db.get_last_warmup_event(account_email, group_name)
        if last_evt is not None and (now_ts - last_evt.ts) < cooldown_sec:
            continue

        candidates.append(
            WarmupCandidate(model_group=group_name, reason=reason, reset_cycle_key=cycle_key)
        )

    return candidates


class WarmupManager:
    def __init__(self, db: UsageDatabase) -> None:
        self.db = db

    def run_warmup_for_group(
        self,
        acp: PersistentAcpClient,
        account_email: str,
        model_group: str,
        config: AppConfig,
        reset_cycle_key: str = "manual",
        now_ts: float | None = None,
    ) -> WarmupRecord:
        ts = now_ts if now_ts is not None else time.time()
        acct = self.db.get_account(account_email)
        warmup_sid = acct.warmup_session_id if acct else None
        turn_count = acct.warmup_turn_count if acct else 0
        if turn_count >= MAX_WARMUP_SESSION_TURNS:
            warmup_sid = None
            turn_count = 0

        model_id, effort = config.get_warmup_model(model_group)
        try:
            new_sid, model_used, ok, detail = acp.send_warmup_prompt(
                warmup_session_id=warmup_sid,
                model_id=model_id,
                thought_level=effort,
            )
            self.db.set_account_warmup_session(account_email, new_sid, turn_count + 1)
            rec = WarmupRecord(
                ts=ts,
                account_email=account_email,
                model_group=model_group,
                reset_cycle_key=reset_cycle_key,
                model_used=model_used,
                status="success" if ok else "error",
                detail=detail,
            )
        except AcpClientError as exc:
            rec = WarmupRecord(
                ts=ts,
                account_email=account_email,
                model_group=model_group,
                reset_cycle_key=reset_cycle_key,
                model_used=model_id,
                status="error",
                detail=str(exc),
            )
        rec.id = self.db.record_warmup_event(rec)
        return rec

    def process_poll(
        self,
        acp: PersistentAcpClient,
        account_email: str,
        buckets: list[BucketReading],
        prev_reset_by_group: dict[str, float | None],
        reset_events: list[ResetEvent],
        config: AppConfig,
        now_ts: float,
    ) -> list[WarmupRecord]:
        early_groups = {
            e.model_group
            for e in reset_events
            if e.kind == "early_reset" and e.bucket_window == "5h"
        }
        candidates = evaluate_candidates(
            account_email=account_email,
            buckets=buckets,
            prev_reset_by_group=prev_reset_by_group,
            now_ts=now_ts,
            config=config,
            db=self.db,
            early_reset_groups=early_groups,
        )
        records: list[WarmupRecord] = []
        for cand in candidates:
            rec = self.run_warmup_for_group(
                acp=acp,
                account_email=account_email,
                model_group=cand.model_group,
                config=config,
                reset_cycle_key=cand.reset_cycle_key,
                now_ts=now_ts,
            )
            records.append(rec)
        return records
