"""Burn rate, exhaustion ETA, cycle splitting, and early Google reset detection."""

from __future__ import annotations

from collections import defaultdict

from agy_meter.storage.models import (
    AccountSeries,
    BucketSample,
    BurnRateEstimate,
    FiveHourBandSegment,
    ResetEvent,
    SeriesPoint,
    UsableRecoveryEvent,
)

DEFAULT_EARLY_RESET_TOLERANCE_SEC = 300.0
DEFAULT_MIN_RESET_JUMP_RAW_PCT = 2.0
DEFAULT_5H_TO_WEEKLY_RATIO = 0.28


def detect_reset_event(
    prev: BucketSample | None,
    curr: BucketSample,
    tolerance_sec: float = DEFAULT_EARLY_RESET_TOLERANCE_SEC,
    min_jump_raw_pct: float = DEFAULT_MIN_RESET_JUMP_RAW_PCT,
) -> ResetEvent | None:
    """Detect whether `curr` represents a scheduled or early/unscheduled quota reset."""
    if prev is None:
        return None
    if (
        prev.account_email != curr.account_email
        or prev.model_group != curr.model_group
        or prev.bucket_window != curr.bucket_window
    ):
        return None

    recovered = False
    if not prev.disabled and not curr.disabled:
        if (curr.raw_remaining_pct - prev.raw_remaining_pct) >= min_jump_raw_pct:
            recovered = True
    elif prev.disabled and not curr.disabled and curr.raw_remaining_pct > 0.0:
        recovered = True

    if not recovered:
        return None

    if prev.reset_ts is not None and curr.ts < (prev.reset_ts - tolerance_sec):
        kind = "early_reset"
        early_by_sec = float(prev.reset_ts - curr.ts)
    else:
        kind = "scheduled_reset"
        early_by_sec = 0.0

    return ResetEvent(
        ts=curr.ts,
        account_email=curr.account_email,
        model_group=curr.model_group,
        bucket_window=curr.bucket_window,
        kind=kind,
        prev_raw_pct=prev.raw_remaining_pct,
        curr_raw_pct=curr.raw_remaining_pct,
        scale_factor=curr.scale_factor,
        prev_scaled_pct=prev.raw_remaining_pct * curr.scale_factor,
        curr_scaled_pct=curr.scaled_remaining_pct,
        expected_reset_ts=prev.reset_ts,
        new_reset_ts=curr.reset_ts,
        early_by_sec=early_by_sec,
    )


def detect_usable_recovery(
    prev: BucketSample | None,
    curr: BucketSample,
) -> UsableRecoveryEvent | None:
    """Detect transition from unusable (0% or disabled) back to usable (> 0%)."""
    if prev is None:
        return None
    if (
        prev.account_email != curr.account_email
        or prev.model_group != curr.model_group
        or prev.bucket_window != curr.bucket_window
    ):
        return None

    was_unusable = prev.disabled or prev.raw_remaining_pct <= 0.0
    is_usable = (not curr.disabled) and curr.raw_remaining_pct > 0.0
    if not (was_unusable and is_usable):
        return None

    return UsableRecoveryEvent(
        ts=curr.ts,
        account_email=curr.account_email,
        model_group=curr.model_group,
        bucket_window=curr.bucket_window,
        prev_raw_pct=prev.raw_remaining_pct,
        prev_disabled=prev.disabled,
        curr_raw_pct=curr.raw_remaining_pct,
        scale_factor=curr.scale_factor,
        curr_scaled_pct=curr.scaled_remaining_pct,
        new_reset_ts=curr.reset_ts,
    )


def _is_cycle_boundary(prev: BucketSample, curr: BucketSample) -> bool:
    if (curr.raw_remaining_pct - prev.raw_remaining_pct) >= DEFAULT_MIN_RESET_JUMP_RAW_PCT:
        return True
    if prev.disabled and not curr.disabled and curr.raw_remaining_pct > 0.0:
        return True
    if prev.reset_ts is not None and curr.reset_ts is not None:
        if (curr.reset_ts - prev.reset_ts) > 120.0:
            return True
    return False


def detect_reset_cycles(samples: list[BucketSample]) -> list[list[BucketSample]]:
    """Split chronologically ordered samples for ONE account/bucket into reset cycles."""
    if not samples:
        return []
    ordered = sorted(samples, key=lambda s: s.ts)
    cycles: list[list[BucketSample]] = [[ordered[0]]]
    for curr in ordered[1:]:
        prev = cycles[-1][-1]
        if _is_cycle_boundary(prev, curr):
            cycles.append([curr])
        else:
            cycles[-1].append(curr)
    return cycles


def _ols_drop_rate_per_hour(samples: list[BucketSample]) -> tuple[float, float]:
    """Compute OLS raw burn rate (%/hour, >= 0) and elapsed span in seconds."""
    if len(samples) < 2:
        return 0.0, 0.0
    t0 = samples[0].ts
    span = samples[-1].ts - t0
    if span <= 0.0:
        return 0.0, 0.0
    xs = [(s.ts - t0) / 3600.0 for s in samples]
    ys = [s.raw_remaining_pct for s in samples]
    n = len(xs)
    mean_x = sum(xs) / n
    mean_y = sum(ys) / n
    denom = sum((x - mean_x) ** 2 for x in xs)
    if denom <= 1e-12:
        return 0.0, span
    numer = sum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys))
    slope = numer / denom  # %/h (negative means burning)
    return max(0.0, -slope), span


def estimate_burn_rate(
    samples: list[BucketSample],
    now_ts: float,
    bucket_window: str,
    scale_factor: float,
    reset_ts: float | None = None,
    disabled: bool = False,
) -> BurnRateEstimate:
    """Estimate current burn rate (Pro-equivalent %/h) and exhaustion ETA.

    `samples` should belong to the current active account, same model group & window.
    """
    if disabled:
        return BurnRateEstimate(status="disabled")

    valid = [s for s in samples if not s.disabled]
    if not valid:
        return BurnRateEstimate(status="insufficient_data")

    cycles = detect_reset_cycles(valid)
    cycle = cycles[-1]
    latest = cycle[-1]
    if latest.raw_remaining_pct <= 0.0:
        return BurnRateEstimate(
            status="depleted",
            sample_count=len(cycle),
            span_seconds=cycle[-1].ts - cycle[0].ts,
        )

    if len(cycle) < 2:
        return BurnRateEstimate(status="insufficient_data", sample_count=len(cycle))

    # Choose lookback window
    if bucket_window == "5h":
        primary_lookback = 3600.0
        max_lookback = 5 * 3600.0
    else:
        primary_lookback = 24 * 3600.0
        max_lookback = 7 * 24 * 3600.0

    window_samples = [s for s in cycle if s.ts >= (latest.ts - primary_lookback)]
    distinct_levels = {round(s.raw_remaining_pct, 2) for s in window_samples}
    if len(distinct_levels) < 2:
        expanded = [s for s in cycle if s.ts >= (latest.ts - max_lookback)]
        if len(expanded) >= 2:
            window_samples = expanded

    if len(window_samples) < 2:
        return BurnRateEstimate(status="insufficient_data", sample_count=len(cycle))

    raw_rate, span = _ols_drop_rate_per_hour(window_samples)
    if span < 120.0:
        return BurnRateEstimate(
            status="insufficient_data",
            sample_count=len(window_samples),
            span_seconds=span,
        )

    # Guard against 1% integer step spikes when the window is very short (< 10 min)
    if span < 600.0 and len(cycle) >= 2:
        cycle_rate, cycle_span = _ols_drop_rate_per_hour(cycle)
        if cycle_span > span:
            weight = span / 600.0
            raw_rate = weight * raw_rate + (1.0 - weight) * cycle_rate

    if raw_rate <= 1e-4:
        return BurnRateEstimate(
            burn_rate_per_hour=0.0,
            raw_burn_rate_per_hour=0.0,
            eta_ts=None,
            seconds_until_empty=None,
            will_exhaust_before_reset=False if reset_ts is not None else None,
            status="idle",
            sample_count=len(window_samples),
            span_seconds=span,
        )

    # ETA is mathematically invariant to Pro/Ultra scaling factor
    seconds_until_empty = (latest.raw_remaining_pct / raw_rate) * 3600.0
    # Anchor ETA from latest sample timestamp
    eta_ts = latest.ts + seconds_until_empty
    remaining_from_now = max(0.0, eta_ts - now_ts)
    will_exhaust: bool | None = None
    if reset_ts is not None:
        will_exhaust = eta_ts < reset_ts

    scaled_rate = raw_rate * float(scale_factor)
    return BurnRateEstimate(
        burn_rate_per_hour=scaled_rate,
        raw_burn_rate_per_hour=raw_rate,
        eta_ts=eta_ts,
        seconds_until_empty=remaining_from_now,
        will_exhaust_before_reset=will_exhaust,
        status="burning",
        sample_count=len(window_samples),
        span_seconds=span,
    )


def _rolling_window_sec(bucket_window: str, range_key: str) -> float:
    if bucket_window == "weekly":
        return 12 * 3600.0 if range_key in ("7d", "all") else 4 * 3600.0
    if range_key in ("1h", "5h"):
        return 1800.0
    if range_key == "24h":
        return 2 * 3600.0
    return 6 * 3600.0


def build_account_series(
    samples: list[BucketSample],
    account_colors: dict[str, str],
    account_scales: dict[str, float],
    mode: str,
    bucket_window: str,
    range_key: str,
    gap_threshold_sec: float = 300.0,
    active_account: str | None = None,
    active_estimate: BurnRateEstimate | None = None,
    now_ts: float | None = None,
    horizon_ts: float | None = None,
) -> list[AccountSeries]:
    """Build disconnected per-account chart series (never bridges across account switches)."""
    if not samples:
        return []

    ordered = sorted(samples, key=lambda s: s.ts)
    # Build contiguous active-run blocks per account: whenever the active account changes
    # or dt > gap_threshold_sec, we start a new segment so lines never falsely connect.
    by_account: dict[str, AccountSeries] = {}
    roll_sec = _rolling_window_sec(bucket_window, range_key)

    # Track per-account current reset-cycle history for rolling burn rate calculation
    cycle_hist: dict[str, list[BucketSample]] = defaultdict(list)
    prev_global_account: str | None = None
    prev_global_ts: float | None = None
    active_seg: dict[str, list[SeriesPoint]] = {}

    for s in ordered:
        if s.disabled:
            prev_global_account = s.account_email
            prev_global_ts = s.ts
            continue

        acct = s.account_email
        eff_scale = float(account_scales.get(acct, s.scale_factor or 1.0))
        scaled_pct = s.raw_remaining_pct * eff_scale

        if acct not in by_account:
            by_account[acct] = AccountSeries(
                account_email=acct,
                color_hex=account_colors.get(acct, "#38BDF8"),
                scale_factor=eff_scale,
            )

        series = by_account[acct]
        series.scale_factor = max(series.scale_factor, eff_scale)

        hist = cycle_hist[acct]
        reset_boundary = False
        if hist and _is_cycle_boundary(hist[-1], s):
            reset_boundary = True
            series.reset_markers.append(s.ts)
            hist.clear()
        hist.append(s)

        # Rolling burn rate within the same account and same reset cycle
        sub = [p for p in hist if p.ts >= (s.ts - roll_sec)]
        if len(sub) >= 2:
            raw_rate, span = _ols_drop_rate_per_hour(sub)
            burn_rate = (raw_rate * eff_scale) if span >= 60.0 else 0.0
        else:
            burn_rate = 0.0

        val = burn_rate if mode == "burn_rate" else scaled_pct
        pt = SeriesPoint(
            ts=s.ts,
            value=val,
            raw_pct=s.raw_remaining_pct,
            scaled_pct=scaled_pct,
            burn_rate_per_hour=burn_rate,
            reset_ts=s.reset_ts,
            scale_factor=eff_scale,
        )

        # Break segment if account switched, time gap exceeded, or reset occurred (remaining mode)
        switched = prev_global_account is not None and prev_global_account != acct
        gap = False
        curr_seg = active_seg.get(acct)
        if curr_seg:
            dt = s.ts - curr_seg[-1].ts
            if dt > gap_threshold_sec:
                gap = True
        should_split = (
            not curr_seg
            or switched
            or gap
            or (mode == "remaining" and reset_boundary)
        )
        if should_split:
            new_seg = [pt]
            series.segments.append(new_seg)
            active_seg[acct] = new_seg
        else:
            curr_seg.append(pt)

        prev_global_account = acct
        prev_global_ts = s.ts

    # Optional exhaustion projection line on Remaining view for the active account
    if (
        mode == "remaining"
        and active_account
        and active_account in by_account
        and active_estimate is not None
        and active_estimate.status == "burning"
        and active_estimate.eta_ts is not None
        and by_account[active_account].segments
    ):
        last_pt = by_account[active_account].segments[-1][-1]
        end_ts = active_estimate.eta_ts
        end_val = 0.0
        if horizon_ts is not None and end_ts > horizon_ts and end_ts > last_pt.ts:
            ratio = (horizon_ts - last_pt.ts) / (end_ts - last_pt.ts)
            ratio = max(0.0, min(1.0, ratio))
            end_val = last_pt.scaled_pct * (1.0 - ratio)
            end_ts = horizon_ts
        if end_ts > last_pt.ts:
            by_account[active_account].projection = [(last_pt.ts, last_pt.scaled_pct), (end_ts, end_val)]

    return list(by_account.values())


def _pair_weekly_and_5h(
    weekly_samples: list[BucketSample],
    five_hour_samples: list[BucketSample],
    account_email: str,
    max_dt_sec: float = 30.0,
) -> list[tuple[BucketSample, BucketSample]]:
    """Pair same-account non-disabled weekly and 5h samples captured in the same poll."""
    w_list = sorted(
        (s for s in weekly_samples if s.account_email == account_email and not s.disabled),
        key=lambda s: s.ts,
    )
    f_list = sorted(
        (s for s in five_hour_samples if s.account_email == account_email and not s.disabled),
        key=lambda s: s.ts,
    )
    pairs: list[tuple[BucketSample, BucketSample]] = []
    wi = 0
    wn = len(w_list)
    for f in f_list:
        while wi + 1 < wn and abs(w_list[wi + 1].ts - f.ts) <= abs(w_list[wi].ts - f.ts):
            wi += 1
        if wi < wn and abs(w_list[wi].ts - f.ts) <= max_dt_sec:
            pairs.append((w_list[wi], f))
    return pairs


def estimate_5h_to_weekly_ratio(
    weekly_samples: list[BucketSample],
    five_hour_samples: list[BucketSample],
    account_email: str | None = None,
    default_ratio: float = DEFAULT_5H_TO_WEEKLY_RATIO,
) -> float:
    """Estimate Δweekly_raw / Δ5h_raw within contiguous 5h cycles."""
    accounts = (
        [account_email]
        if account_email
        else sorted({s.account_email for s in weekly_samples} & {s.account_email for s in five_hour_samples})
    )
    total_dw = 0.0
    total_d5 = 0.0
    for acct in accounts:
        pairs = _pair_weekly_and_5h(weekly_samples, five_hour_samples, acct)
        if len(pairs) < 2:
            continue
        f_by_ts = {f.ts: w for w, f in pairs}
        cycles = detect_reset_cycles([f for _, f in pairs])
        for cyc in cycles:
            if len(cyc) < 2:
                continue
            f_start, f_end = cyc[0], cyc[-1]
            w_start, w_end = f_by_ts[f_start.ts], f_by_ts[f_end.ts]
            d5 = f_start.raw_remaining_pct - f_end.raw_remaining_pct
            dw = w_start.raw_remaining_pct - w_end.raw_remaining_pct
            if d5 >= 5.0 and dw >= 1.0:
                total_d5 += d5
                total_dw += dw

    if total_d5 >= 5.0 and total_dw >= 1.0:
        ratio = total_dw / total_d5
        return max(0.05, min(1.0, ratio))
    return default_ratio


def build_five_hour_bands(
    weekly_samples: list[BucketSample],
    five_hour_samples: list[BucketSample],
    active_account: str | None,
    scale_factor: float,
    t_min: float,
    t_max: float,
    gap_threshold_sec: float = 300.0,
) -> list[FiveHourBandSegment]:
    """Compute horizontal 5-hour highlight bands projected onto the weekly scaled axis.

    Touching `floor_scaled_pct` means the 5-hour bucket is exhausted (0% remaining).
    """
    if not active_account:
        return []
    pairs = _pair_weekly_and_5h(weekly_samples, five_hour_samples, active_account)
    if not pairs:
        return []

    ratio = estimate_5h_to_weekly_ratio(weekly_samples, five_hour_samples, active_account)
    max_pct = 100.0 * float(scale_factor)
    k = ratio * float(scale_factor)

    f_to_w = {f.ts: w for w, f in pairs}
    cycles = detect_reset_cycles([f for _, f in pairs])
    bands: list[FiveHourBandSegment] = []

    for ci, cyc in enumerate(cycles):
        is_current = ci == len(cycles) - 1
        # Further split inside a cycle only if there is a very large time gap? No, a 5h band
        # spans the whole 5h cycle window continuously.
        anchor_f = cyc[-1]
        anchor_w = f_to_w[anchor_f.ts]
        w_scaled = anchor_w.raw_remaining_pct * float(scale_factor)
        floor_pct = max(0.0, w_scaled - k * anchor_f.raw_remaining_pct)
        ceil_pct = min(max_pct, floor_pct + k * 100.0)

        t_start = max(t_min, cyc[0].ts)
        t_end = t_max if is_current else min(t_max, cyc[-1].ts)
        if t_end <= t_min or t_start >= t_max:
            continue
        if t_end <= t_start:
            # Single-point cycle: give it a slim visible width
            t_end = min(t_max, t_start + max(60.0, (t_max - t_min) * 0.015))

        bands.append(
            FiveHourBandSegment(
                t_start=t_start,
                t_end=t_end,
                ceil_scaled_pct=ceil_pct,
                floor_scaled_pct=floor_pct,
                raw_5h_remaining=anchor_f.raw_remaining_pct,
                is_current=is_current,
                account_email=active_account,
            )
        )
    return bands
