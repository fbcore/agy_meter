"""Unit tests for burn rate, Ultra 5x scaling, ETA, account series, and early reset detection."""

from __future__ import annotations

from agy_meter.analytics.burn_rate import (
    build_account_series,
    build_five_hour_bands,
    detect_reset_cycles,
    detect_reset_event,
    estimate_5h_to_weekly_ratio,
    estimate_burn_rate,
)
from agy_meter.storage.models import BucketSample, infer_scale_factor


def _sample(
    ts: float,
    email: str,
    raw_pct: float,
    scale: float = 1.0,
    reset_ts: float | None = None,
    window: str = "5h",
    group: str = "Gemini Models",
    disabled: bool = False,
) -> BucketSample:
    return BucketSample(
        ts=ts,
        account_email=email,
        model_group=group,
        bucket_window=window,
        raw_remaining_pct=raw_pct,
        scale_factor=scale,
        scaled_remaining_pct=raw_pct * scale,
        reset_ts=reset_ts,
        disabled=disabled,
    )


def test_infer_scale_factor():
    assert infer_scale_factor("g1-pro-tier", "Google AI Pro") == 1.0
    assert infer_scale_factor("g1-ultra-tier", "Google AI Ultra") == 5.0
    assert infer_scale_factor("g1-ultra-20x-tier", "Google AI Ultra 20x") == 20.0
    assert infer_scale_factor(None, "Team Premium") == 5.0
    assert infer_scale_factor("free", "Free") == 1.0


def test_five_hour_band_and_ratio_math():
    t0 = 1_700_000_000.0
    r5 = t0 + 5 * 3600.0
    rw = t0 + 7 * 86400.0
    # Empirical drop: 5h drops 40% raw (100->60), weekly drops 10% raw (80->70) -> ratio = 0.25
    weekly = [
        _sample(t0 + 0, "u@a.com", 80.0, scale=20.0, reset_ts=rw, window="weekly"),
        _sample(t0 + 1800, "u@a.com", 75.0, scale=20.0, reset_ts=rw, window="weekly"),
        _sample(t0 + 3600, "u@a.com", 70.0, scale=20.0, reset_ts=rw, window="weekly"),
    ]
    fiveh = [
        _sample(t0 + 0, "u@a.com", 100.0, scale=20.0, reset_ts=r5, window="5h"),
        _sample(t0 + 1800, "u@a.com", 80.0, scale=20.0, reset_ts=r5, window="5h"),
        _sample(t0 + 3600, "u@a.com", 60.0, scale=20.0, reset_ts=r5, window="5h"),
    ]
    ratio = estimate_5h_to_weekly_ratio(weekly, fiveh, "u@a.com")
    assert abs(ratio - 0.25) < 0.001

    bands = build_five_hour_bands(
        weekly, fiveh, "u@a.com", scale_factor=20.0, t_min=t0, t_max=t0 + 7200.0
    )
    assert len(bands) == 1
    b = bands[0]
    # Latest pair: w=70% * 20 = 1400%, f=60%, k = 0.25 * 20 = 5.0% weekly per 1% 5h
    # floor = 1400 - 60*5 = 1100%, ceil = 1100 + 100*5 = 1600%
    assert abs(b.floor_scaled_pct - 1100.0) < 0.5
    assert abs(b.ceil_scaled_pct - 1600.0) < 0.5
    assert b.is_current is True
    assert b.t_end == t0 + 7200.0

    # At 5h == 0%, floor must equal current weekly scaled %
    weekly_end = weekly + [_sample(t0 + 5400, "u@a.com", 55.0, scale=20.0, reset_ts=rw, window="weekly")]
    fiveh_end = fiveh + [_sample(t0 + 5400, "u@a.com", 0.0, scale=20.0, reset_ts=r5, window="5h")]
    bands_end = build_five_hour_bands(
        weekly_end, fiveh_end, "u@a.com", scale_factor=20.0, t_min=t0, t_max=t0 + 7200.0
    )
    assert abs(bands_end[0].floor_scaled_pct - 1100.0) < 0.5


def test_burn_rate_and_eta_scale_invariance():
    t0 = 1_700_000_000.0
    reset_ts = t0 + 5 * 3600.0
    # Drop 20% raw per hour (from 100% -> 80% over 1 hour)
    pro_samples = [_sample(t0 + i * 600, "pro@a.com", 100.0 - (20.0 / 6.0) * i, 1.0, reset_ts) for i in range(7)]
    ultra_samples = [_sample(t0 + i * 600, "ultra@a.com", 100.0 - (20.0 / 6.0) * i, 5.0, reset_ts) for i in range(7)]

    est_pro = estimate_burn_rate(pro_samples, now_ts=t0 + 3600, bucket_window="5h", scale_factor=1.0, reset_ts=reset_ts)
    est_ultra = estimate_burn_rate(ultra_samples, now_ts=t0 + 3600, bucket_window="5h", scale_factor=5.0, reset_ts=reset_ts)

    assert est_pro.status == "burning"
    assert est_ultra.status == "burning"
    assert abs(est_pro.burn_rate_per_hour - 20.0) < 0.05
    assert abs(est_ultra.burn_rate_per_hour - 100.0) < 0.25  # 5x Pro-equivalent burn rate
    assert est_pro.will_exhaust_before_reset is False
    # ETA must be identical for Pro and Ultra given identical raw fractions
    assert abs((est_pro.eta_ts or 0) - (est_ultra.eta_ts or 0)) < 1.0


def test_burn_rate_idle_and_insufficient():
    t0 = 1_700_000_000.0
    single = [_sample(t0, "a@a.com", 90.0)]
    assert estimate_burn_rate(single, t0, "5h", 1.0).status == "insufficient_data"

    flat = [_sample(t0 + i * 300, "a@a.com", 90.0) for i in range(5)]
    est = estimate_burn_rate(flat, t0 + 1200, "5h", 1.0)
    assert est.status == "idle"
    assert est.burn_rate_per_hour == 0.0


def test_detect_reset_event_early_vs_scheduled():
    t0 = 1_700_000_000.0
    expected_reset = t0 + 2 * 86400.0  # 2 days later

    # Early unscheduled Google reset on Ultra 5x (35% -> 100% raw = 175% -> 500%)
    prev_u = _sample(t0, "u@a.com", 35.0, scale=5.0, reset_ts=expected_reset, window="weekly")
    curr_u = _sample(t0 + 60, "u@a.com", 100.0, scale=5.0, reset_ts=t0 + 7 * 86400.0, window="weekly")
    ev = detect_reset_event(prev_u, curr_u)
    assert ev is not None
    assert ev.kind == "early_reset"
    assert abs(ev.early_by_sec - (2 * 86400.0 - 60.0)) < 1.0
    assert ev.prev_scaled_pct == 175.0
    assert ev.curr_scaled_pct == 500.0

    # Recovery from disabled before expected reset -> early_reset
    prev_dis = _sample(t0, "u@a.com", 0.0, scale=1.0, reset_ts=expected_reset, window="5h", disabled=True)
    curr_en = _sample(t0 + 120, "u@a.com", 100.0, scale=1.0, reset_ts=None, window="5h", disabled=False)
    ev_dis = detect_reset_event(prev_dis, curr_en)
    assert ev_dis is not None
    assert ev_dis.kind == "early_reset"

    # Scheduled reset within tolerance -> scheduled_reset
    prev_s = _sample(expected_reset - 60, "p@a.com", 10.0, scale=1.0, reset_ts=expected_reset, window="5h")
    curr_s = _sample(expected_reset - 30, "p@a.com", 100.0, scale=1.0, reset_ts=None, window="5h")
    ev_s = detect_reset_event(prev_s, curr_s)
    assert ev_s is not None
    assert ev_s.kind == "scheduled_reset"
    assert ev_s.early_by_sec == 0.0

    # 1% rounding noise -> ignored
    prev_j = _sample(t0, "p@a.com", 94.0, scale=1.0, reset_ts=expected_reset)
    curr_j = _sample(t0 + 60, "p@a.com", 95.0, scale=1.0, reset_ts=expected_reset)
    assert detect_reset_event(prev_j, curr_j) is None

    # Account switch -> ignored
    prev_a = _sample(t0, "a@a.com", 20.0, scale=1.0, reset_ts=expected_reset)
    curr_b = _sample(t0 + 60, "b@b.com", 100.0, scale=1.0, reset_ts=None)
    assert detect_reset_event(prev_a, curr_b) is None


def test_account_series_splits_on_switch():
    t0 = 1_700_000_000.0
    # Account A -> Account B -> Account A
    samples = [
        _sample(t0 + 0, "a@a.com", 90.0, scale=1.0),
        _sample(t0 + 60, "a@a.com", 88.0, scale=1.0),
        _sample(t0 + 120, "b@b.com", 95.0, scale=5.0),
        _sample(t0 + 180, "b@b.com", 94.0, scale=5.0),
        _sample(t0 + 240, "a@a.com", 87.0, scale=1.0),
        _sample(t0 + 300, "a@a.com", 85.0, scale=1.0),
    ]
    series = build_account_series(
        samples=samples,
        account_colors={"a@a.com": "#38BDF8", "b@b.com": "#A78BFA"},
        account_scales={"a@a.com": 1.0, "b@b.com": 5.0},
        mode="remaining",
        bucket_window="5h",
        range_key="5h",
    )
    by_email = {s.account_email: s for s in series}
    # Account A MUST have 2 separate segments because Account B ran in between
    assert len(by_email["a@a.com"].segments) == 2
    assert len(by_email["b@b.com"].segments) == 1
    assert by_email["b@b.com"].segments[0][0].value == 475.0  # 95% * 5x


def test_detect_reset_cycles_splits_on_jump():
    t0 = 1_700_000_000.0
    samples = [
        _sample(t0, "a@a.com", 50.0, reset_ts=t0 + 3600),
        _sample(t0 + 60, "a@a.com", 48.0, reset_ts=t0 + 3600),
        _sample(t0 + 120, "a@a.com", 100.0, reset_ts=t0 + 18000),
        _sample(t0 + 180, "a@a.com", 99.0, reset_ts=t0 + 18000),
    ]
    cycles = detect_reset_cycles(samples)
    assert len(cycles) == 2
