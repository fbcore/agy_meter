"""Unit tests for low-overhead post-reset auto-warmup decisions."""

from __future__ import annotations

from datetime import datetime

from agy_meter.cli.warmup_manager import evaluate_candidates
from agy_meter.config import AppConfig
from agy_meter.storage.db import UsageDatabase
from agy_meter.storage.models import BucketReading, WarmupRecord


def _cfg(**kwargs) -> AppConfig:
    cfg = AppConfig(
        warmup_enabled_groups={"Gemini Models": True, "Claude and GPT models": False},
        warmup_active_hours_enabled=True,
        warmup_start_hour=7,
        warmup_end_hour=23,
        warmup_cooldown_min=15,
        warmup_on_idle_100=False,
    )
    for k, v in kwargs.items():
        setattr(cfg, k, v)
    return cfg


def test_warmup_triggers_after_scheduled_reset(tmp_path):
    db = UsageDatabase(tmp_path / "u.db")
    try:
        cfg = _cfg()
        now = datetime(2026, 12, 27, 14, 0).timestamp()
        prev_reset = now - 30.0
        buckets = [
            BucketReading("Gemini Models", "weekly", 80.0, reset_ts=now + 86400),
            BucketReading("Gemini Models", "5h", 100.0, reset_ts=None),
        ]
        cands = evaluate_candidates("u@a.com", buckets, {"Gemini Models": prev_reset}, now, cfg, db)
        assert len(cands) == 1
        assert cands[0].model_group == "Gemini Models"
        assert cands[0].reason == "scheduled_reset"

        # Recording a success blocks duplicate firing for same reset cycle and cooldown
        db.record_warmup_event(
            WarmupRecord(
                ts=now,
                account_email="u@a.com",
                model_group="Gemini Models",
                reset_cycle_key=cands[0].reset_cycle_key,
                model_used="gemini-4-hydrogen",
                status="success",
                detail="ok",
            )
        )
        assert evaluate_candidates("u@a.com", buckets, {"Gemini Models": prev_reset}, now + 60, cfg, db) == []
        assert evaluate_candidates("u@a.com", buckets, {"Gemini Models": prev_reset}, now + 3600, cfg, db) == []
    finally:
        db.close()


def test_warmup_respects_guards(tmp_path):
    db = UsageDatabase(tmp_path / "u.db")
    try:
        cfg = _cfg()
        # Quiet hour (02:00)
        night = datetime(2026, 12, 27, 2, 0).timestamp()
        buckets = [
            BucketReading("Gemini Models", "weekly", 80.0, reset_ts=night + 86400),
            BucketReading("Gemini Models", "5h", 100.0, reset_ts=None),
        ]
        assert evaluate_candidates("u@a.com", buckets, {"Gemini Models": night - 30}, night, cfg, db) == []

        # Weekly 0% -> skip
        day = datetime(2026, 12, 27, 14, 0).timestamp()
        buckets_w0 = [
            BucketReading("Gemini Models", "weekly", 0.0, reset_ts=day + 86400),
            BucketReading("Gemini Models", "5h", 100.0, reset_ts=None),
        ]
        assert evaluate_candidates("u@a.com", buckets_w0, {"Gemini Models": day - 30}, day, cfg, db) == []

        # Disabled 5h -> skip
        buckets_dis = [
            BucketReading("Gemini Models", "weekly", 50.0, reset_ts=day + 86400),
            BucketReading("Gemini Models", "5h", 100.0, reset_ts=None, disabled=True),
        ]
        assert evaluate_candidates("u@a.com", buckets_dis, {"Gemini Models": day - 30}, day, cfg, db) == []

        # Already started future reset_ts -> skip
        buckets_started = [
            BucketReading("Gemini Models", "weekly", 50.0, reset_ts=day + 86400),
            BucketReading("Gemini Models", "5h", 100.0, reset_ts=day + 18000),
        ]
        assert evaluate_candidates("u@a.com", buckets_started, {"Gemini Models": day - 30}, day, cfg, db) == []

        # Early reset trigger works
        cands_early = evaluate_candidates(
            "u@a.com",
            buckets,
            {"Gemini Models": day + 3600},
            day,
            cfg,
            db,
            early_reset_groups={"Gemini Models"},
        )
        assert len(cands_early) == 1
        assert cands_early[0].reason == "early_reset"

        # idle_100 option
        cfg_idle = _cfg(warmup_on_idle_100=True)
        cands_idle = evaluate_candidates("u@a.com", buckets, {"Gemini Models": None}, day, cfg_idle, db)
        assert len(cands_idle) == 1
        assert cands_idle[0].reason == "idle_100"
    finally:
        db.close()
