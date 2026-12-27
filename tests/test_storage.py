"""Unit tests for SQLite cumulative storage, scale overrides, and reset events."""

from __future__ import annotations

from agy_meter.storage.db import UsageDatabase
from agy_meter.storage.models import BucketReading, ResetEvent, UsageSnapshot


def test_storage_accounts_snapshots_and_reset_events(tmp_path):
    db = UsageDatabase(tmp_path / "usage.db")
    try:
        a1 = db.upsert_account("pro@example.com", tier_id="g1-pro-tier", tier_name="Google AI Pro", now_ts=100.0)
        a2 = db.upsert_account("ultra@example.com", tier_id="g1-ultra-tier", tier_name="Google AI Ultra", now_ts=200.0)
        assert a1.effective_scale == 1.0
        assert a2.effective_scale == 5.0
        assert a1.color_hex != a2.color_hex

        # Manual override persists
        db.set_account_scale_override("pro@example.com", 5.0)
        a1_reloaded = db.get_account("pro@example.com")
        assert a1_reloaded is not None and a1_reloaded.effective_scale == 5.0

        # Save snapshot & query back
        snap = UsageSnapshot(
            ts=1000.0,
            account_email="ultra@example.com",
            tier_id="g1-ultra-tier",
            tier_name="Google AI Ultra",
            scale_factor=5.0,
            buckets=[
                BucketReading("Gemini Models", "5h", 94.0, reset_ts=19000.0),
                BucketReading("Gemini Models", "weekly", 80.0, reset_ts=500000.0),
            ],
        )
        db.save_snapshot(snap)
        latest = db.get_latest_snapshot_for_account("ultra@example.com")
        assert latest is not None
        assert len(latest.buckets) == 2
        samples = db.get_samples_in_range("Gemini Models", "5h")
        assert len(samples) == 1
        assert samples[0].scaled_remaining_pct == 470.0

        # Reset events
        db.record_reset_event(
            ResetEvent(
                ts=1100.0,
                account_email="ultra@example.com",
                model_group="Gemini Models",
                bucket_window="weekly",
                kind="early_reset",
                prev_raw_pct=40.0,
                curr_raw_pct=100.0,
                scale_factor=5.0,
                prev_scaled_pct=200.0,
                curr_scaled_pct=500.0,
                expected_reset_ts=500000.0,
                new_reset_ts=605900.0,
                early_by_sec=498900.0,
            )
        )
        db.record_reset_event(
            ResetEvent(
                ts=1200.0,
                account_email="ultra@example.com",
                model_group="Gemini Models",
                bucket_window="5h",
                kind="scheduled_reset",
                prev_raw_pct=0.0,
                curr_raw_pct=100.0,
                scale_factor=5.0,
                prev_scaled_pct=0.0,
                curr_scaled_pct=500.0,
                expected_reset_ts=1190.0,
                new_reset_ts=None,
                early_by_sec=0.0,
            )
        )
        assert db.count_early_resets() == 1
        assert len(db.list_reset_events(early_only=False)) == 2
        only_early = db.list_reset_events(early_only=True)
        assert len(only_early) == 1
        assert only_early[0].curr_scaled_pct == 500.0
    finally:
        db.close()
