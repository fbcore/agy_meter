"""Thread-safe SQLite storage for cumulative Antigravity usage."""

from __future__ import annotations

import sqlite3
import threading
import time
from pathlib import Path

from agy_meter.config import get_db_path
from agy_meter.storage.models import (
    ACCOUNT_PALETTE,
    AccountInfo,
    BucketReading,
    BucketSample,
    ResetEvent,
    UsageSnapshot,
    WarmupRecord,
    infer_scale_factor,
)


SCHEMA_SQL = """
CREATE TABLE IF NOT EXISTS accounts (
    email TEXT PRIMARY KEY,
    tier_id TEXT,
    tier_name TEXT,
    detected_scale REAL NOT NULL DEFAULT 1.0,
    scale_override REAL,
    color_hex TEXT NOT NULL,
    meter_session_id TEXT,
    warmup_session_id TEXT,
    warmup_turn_count INTEGER NOT NULL DEFAULT 0,
    first_seen_ts REAL NOT NULL,
    last_seen_ts REAL NOT NULL
);

CREATE TABLE IF NOT EXISTS usage_samples (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts REAL NOT NULL,
    account_email TEXT NOT NULL,
    model_group TEXT NOT NULL,
    bucket_window TEXT NOT NULL,
    raw_remaining_pct REAL NOT NULL,
    scale_factor REAL NOT NULL,
    scaled_remaining_pct REAL NOT NULL,
    reset_ts REAL,
    disabled INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_usage_samples_ts
    ON usage_samples(ts, account_email, model_group, bucket_window);

CREATE INDEX IF NOT EXISTS idx_usage_samples_acct
    ON usage_samples(account_email, model_group, bucket_window, ts);

CREATE TABLE IF NOT EXISTS warmup_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts REAL NOT NULL,
    account_email TEXT NOT NULL,
    model_group TEXT NOT NULL,
    reset_cycle_key TEXT,
    model_used TEXT,
    status TEXT NOT NULL,
    detail TEXT
);

CREATE INDEX IF NOT EXISTS idx_warmup_events_acct
    ON warmup_events(account_email, model_group, ts);

CREATE TABLE IF NOT EXISTS reset_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts REAL NOT NULL,
    account_email TEXT NOT NULL,
    model_group TEXT NOT NULL,
    bucket_window TEXT NOT NULL,
    kind TEXT NOT NULL,
    prev_raw_pct REAL NOT NULL,
    curr_raw_pct REAL NOT NULL,
    scale_factor REAL NOT NULL,
    prev_scaled_pct REAL NOT NULL,
    curr_scaled_pct REAL NOT NULL,
    expected_reset_ts REAL,
    new_reset_ts REAL,
    early_by_sec REAL NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_reset_events_ts
    ON reset_events(ts);

CREATE INDEX IF NOT EXISTS idx_reset_events_acct
    ON reset_events(account_email, model_group, bucket_window, ts);
"""


class UsageDatabase:
    def __init__(self, db_path: Path | str | None = None) -> None:
        self.db_path = Path(db_path) if db_path is not None else get_db_path()
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.RLock()
        self._conn = sqlite3.connect(str(self.db_path), check_same_thread=False)
        self._conn.row_factory = sqlite3.Row
        with self._lock:
            self._conn.execute("PRAGMA journal_mode=WAL;")
            self._conn.execute("PRAGMA synchronous=NORMAL;")
            self._conn.executescript(SCHEMA_SQL)
            self._conn.commit()

    def close(self) -> None:
        with self._lock:
            self._conn.close()

    def _pick_next_color(self) -> str:
        row = self._conn.execute("SELECT COUNT(*) AS cnt FROM accounts").fetchone()
        idx = int(row["cnt"]) if row else 0
        return ACCOUNT_PALETTE[idx % len(ACCOUNT_PALETTE)]

    @staticmethod
    def _row_to_account(row: sqlite3.Row) -> AccountInfo:
        return AccountInfo(
            email=row["email"],
            tier_id=row["tier_id"],
            tier_name=row["tier_name"],
            detected_scale=float(row["detected_scale"]),
            scale_override=float(row["scale_override"]) if row["scale_override"] is not None else None,
            color_hex=row["color_hex"],
            meter_session_id=row["meter_session_id"],
            warmup_session_id=row["warmup_session_id"],
            warmup_turn_count=int(row["warmup_turn_count"]),
            first_seen_ts=float(row["first_seen_ts"]),
            last_seen_ts=float(row["last_seen_ts"]),
        )

    @staticmethod
    def _row_to_sample(row: sqlite3.Row) -> BucketSample:
        return BucketSample(
            id=int(row["id"]),
            ts=float(row["ts"]),
            account_email=row["account_email"],
            model_group=row["model_group"],
            bucket_window=row["bucket_window"],
            raw_remaining_pct=float(row["raw_remaining_pct"]),
            scale_factor=float(row["scale_factor"]),
            scaled_remaining_pct=float(row["scaled_remaining_pct"]),
            reset_ts=float(row["reset_ts"]) if row["reset_ts"] is not None else None,
            disabled=bool(row["disabled"]),
            source=row["source"],
        )

    @staticmethod
    def _row_to_warmup(row: sqlite3.Row) -> WarmupRecord:
        return WarmupRecord(
            id=int(row["id"]),
            ts=float(row["ts"]),
            account_email=row["account_email"],
            model_group=row["model_group"],
            reset_cycle_key=row["reset_cycle_key"],
            model_used=row["model_used"] or "",
            status=row["status"],
            detail=row["detail"] or "",
        )

    @staticmethod
    def _row_to_reset_event(row: sqlite3.Row) -> ResetEvent:
        return ResetEvent(
            id=int(row["id"]),
            ts=float(row["ts"]),
            account_email=row["account_email"],
            model_group=row["model_group"],
            bucket_window=row["bucket_window"],
            kind=row["kind"],
            prev_raw_pct=float(row["prev_raw_pct"]),
            curr_raw_pct=float(row["curr_raw_pct"]),
            scale_factor=float(row["scale_factor"]),
            prev_scaled_pct=float(row["prev_scaled_pct"]),
            curr_scaled_pct=float(row["curr_scaled_pct"]),
            expected_reset_ts=float(row["expected_reset_ts"]) if row["expected_reset_ts"] is not None else None,
            new_reset_ts=float(row["new_reset_ts"]) if row["new_reset_ts"] is not None else None,
            early_by_sec=float(row["early_by_sec"]),
        )

    def upsert_account(
        self,
        email: str,
        tier_id: str | None = None,
        tier_name: str | None = None,
        meter_session_id: str | None = None,
        warmup_session_id: str | None = None,
        warmup_turn_count: int | None = None,
        now_ts: float | None = None,
    ) -> AccountInfo:
        ts = now_ts if now_ts is not None else time.time()
        with self._lock:
            existing = self._conn.execute(
                "SELECT * FROM accounts WHERE email = ?", (email,)
            ).fetchone()
            if existing is None:
                detected_scale = infer_scale_factor(tier_id, tier_name)
                color = self._pick_next_color()
                self._conn.execute(
                    """
                    INSERT INTO accounts (
                        email, tier_id, tier_name, detected_scale, scale_override,
                        color_hex, meter_session_id, warmup_session_id, warmup_turn_count,
                        first_seen_ts, last_seen_ts
                    ) VALUES (?, ?, ?, ?, NULL, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        email,
                        tier_id,
                        tier_name,
                        detected_scale,
                        color,
                        meter_session_id,
                        warmup_session_id,
                        int(warmup_turn_count or 0),
                        ts,
                        ts,
                    ),
                )
            else:
                new_tier_id = tier_id if tier_id is not None else existing["tier_id"]
                new_tier_name = tier_name if tier_name is not None else existing["tier_name"]
                if tier_id is not None or tier_name is not None:
                    new_detected_scale = infer_scale_factor(new_tier_id, new_tier_name)
                else:
                    new_detected_scale = float(existing["detected_scale"])
                new_meter_sid = (
                    meter_session_id if meter_session_id is not None else existing["meter_session_id"]
                )
                new_warmup_sid = (
                    warmup_session_id if warmup_session_id is not None else existing["warmup_session_id"]
                )
                new_turn_count = (
                    int(warmup_turn_count)
                    if warmup_turn_count is not None
                    else int(existing["warmup_turn_count"])
                )
                self._conn.execute(
                    """
                    UPDATE accounts
                    SET tier_id = ?, tier_name = ?, detected_scale = ?,
                        meter_session_id = ?, warmup_session_id = ?, warmup_turn_count = ?,
                        last_seen_ts = ?
                    WHERE email = ?
                    """,
                    (
                        new_tier_id,
                        new_tier_name,
                        new_detected_scale,
                        new_meter_sid,
                        new_warmup_sid,
                        new_turn_count,
                        ts,
                        email,
                    ),
                )
            self._conn.commit()
            row = self._conn.execute("SELECT * FROM accounts WHERE email = ?", (email,)).fetchone()
            return self._row_to_account(row)

    def get_account(self, email: str) -> AccountInfo | None:
        with self._lock:
            row = self._conn.execute("SELECT * FROM accounts WHERE email = ?", (email,)).fetchone()
            return self._row_to_account(row) if row else None

    def list_accounts(self) -> list[AccountInfo]:
        with self._lock:
            rows = self._conn.execute(
                "SELECT * FROM accounts ORDER BY last_seen_ts DESC"
            ).fetchall()
            return [self._row_to_account(r) for r in rows]

    def set_account_scale_override(self, email: str, scale_override: float | None) -> None:
        with self._lock:
            self._conn.execute(
                "UPDATE accounts SET scale_override = ? WHERE email = ?",
                (scale_override, email),
            )
            self._conn.commit()

    def set_account_warmup_session(
        self, email: str, warmup_session_id: str | None, turn_count: int
    ) -> None:
        with self._lock:
            self._conn.execute(
                "UPDATE accounts SET warmup_session_id = ?, warmup_turn_count = ? WHERE email = ?",
                (warmup_session_id, int(turn_count), email),
            )
            self._conn.commit()

    def save_snapshot(self, snapshot: UsageSnapshot) -> list[BucketSample]:
        saved: list[BucketSample] = []
        with self._lock:
            for b in snapshot.buckets:
                scaled = b.raw_remaining_pct * snapshot.scale_factor
                cur = self._conn.execute(
                    """
                    INSERT INTO usage_samples (
                        ts, account_email, model_group, bucket_window,
                        raw_remaining_pct, scale_factor, scaled_remaining_pct,
                        reset_ts, disabled, source
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        snapshot.ts,
                        snapshot.account_email,
                        b.model_group,
                        b.bucket_window,
                        float(b.raw_remaining_pct),
                        float(snapshot.scale_factor),
                        float(scaled),
                        float(b.reset_ts) if b.reset_ts is not None else None,
                        1 if b.disabled else 0,
                        snapshot.source,
                    ),
                )
                saved.append(
                    BucketSample(
                        id=int(cur.lastrowid),
                        ts=snapshot.ts,
                        account_email=snapshot.account_email,
                        model_group=b.model_group,
                        bucket_window=b.bucket_window,
                        raw_remaining_pct=float(b.raw_remaining_pct),
                        scale_factor=float(snapshot.scale_factor),
                        scaled_remaining_pct=float(scaled),
                        reset_ts=float(b.reset_ts) if b.reset_ts is not None else None,
                        disabled=bool(b.disabled),
                        source=snapshot.source,
                    )
                )
            self._conn.commit()
        return saved

    def get_latest_sample_for_bucket(
        self, account_email: str, model_group: str, bucket_window: str
    ) -> BucketSample | None:
        with self._lock:
            row = self._conn.execute(
                """
                SELECT * FROM usage_samples
                WHERE account_email = ? AND model_group = ? AND bucket_window = ?
                ORDER BY ts DESC, id DESC
                LIMIT 1
                """,
                (account_email, model_group, bucket_window),
            ).fetchone()
            return self._row_to_sample(row) if row else None

    def get_latest_snapshot_for_account(self, account_email: str) -> UsageSnapshot | None:
        with self._lock:
            acct = self.get_account(account_email)
            row = self._conn.execute(
                """
                SELECT ts, source, scale_factor FROM usage_samples
                WHERE account_email = ?
                ORDER BY ts DESC, id DESC
                LIMIT 1
                """,
                (account_email,),
            ).fetchone()
            if row is None:
                return None
            latest_ts = float(row["ts"])
            rows = self._conn.execute(
                """
                SELECT * FROM usage_samples
                WHERE account_email = ? AND ABS(ts - ?) < 1.0
                ORDER BY id ASC
                """,
                (account_email, latest_ts),
            ).fetchall()
            buckets = [
                BucketReading(
                    model_group=r["model_group"],
                    bucket_window=r["bucket_window"],
                    raw_remaining_pct=float(r["raw_remaining_pct"]),
                    reset_ts=float(r["reset_ts"]) if r["reset_ts"] is not None else None,
                    disabled=bool(r["disabled"]),
                )
                for r in rows
            ]
            return UsageSnapshot(
                ts=latest_ts,
                account_email=account_email,
                tier_id=acct.tier_id if acct else None,
                tier_name=acct.tier_name if acct else None,
                scale_factor=acct.effective_scale if acct else float(row["scale_factor"]),
                buckets=buckets,
                source=row["source"],
            )

    def get_samples_in_range(
        self,
        model_group: str,
        bucket_window: str,
        since_ts: float | None = None,
        until_ts: float | None = None,
    ) -> list[BucketSample]:
        clauses = ["model_group = ?", "bucket_window = ?"]
        params: list[object] = [model_group, bucket_window]
        if since_ts is not None:
            clauses.append("ts >= ?")
            params.append(float(since_ts))
        if until_ts is not None:
            clauses.append("ts <= ?")
            params.append(float(until_ts))
        sql = f"""
            SELECT * FROM usage_samples
            WHERE {' AND '.join(clauses)}
            ORDER BY ts ASC, id ASC
        """
        with self._lock:
            rows = self._conn.execute(sql, params).fetchall()
            return [self._row_to_sample(r) for r in rows]

    def get_recent_samples_for_bucket(
        self,
        account_email: str,
        model_group: str,
        bucket_window: str,
        since_ts: float,
    ) -> list[BucketSample]:
        with self._lock:
            rows = self._conn.execute(
                """
                SELECT * FROM usage_samples
                WHERE account_email = ? AND model_group = ? AND bucket_window = ? AND ts >= ?
                ORDER BY ts ASC, id ASC
                """,
                (account_email, model_group, bucket_window, float(since_ts)),
            ).fetchall()
            return [self._row_to_sample(r) for r in rows]

    def record_warmup_event(self, record: WarmupRecord) -> int:
        with self._lock:
            cur = self._conn.execute(
                """
                INSERT INTO warmup_events (
                    ts, account_email, model_group, reset_cycle_key, model_used, status, detail
                ) VALUES (?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    record.ts,
                    record.account_email,
                    record.model_group,
                    record.reset_cycle_key,
                    record.model_used,
                    record.status,
                    record.detail,
                ),
            )
            self._conn.commit()
            return int(cur.lastrowid)

    def get_last_warmup_event(
        self, account_email: str, model_group: str
    ) -> WarmupRecord | None:
        with self._lock:
            row = self._conn.execute(
                """
                SELECT * FROM warmup_events
                WHERE account_email = ? AND model_group = ?
                ORDER BY ts DESC, id DESC
                LIMIT 1
                """,
                (account_email, model_group),
            ).fetchone()
            return self._row_to_warmup(row) if row else None

    def get_last_successful_warmup_for_cycle(
        self, account_email: str, model_group: str, reset_cycle_key: str
    ) -> WarmupRecord | None:
        with self._lock:
            row = self._conn.execute(
                """
                SELECT * FROM warmup_events
                WHERE account_email = ? AND model_group = ? AND reset_cycle_key = ? AND status = 'success'
                ORDER BY ts DESC, id DESC
                LIMIT 1
                """,
                (account_email, model_group, reset_cycle_key),
            ).fetchone()
            return self._row_to_warmup(row) if row else None

    def list_recent_warmups(self, limit: int = 50) -> list[WarmupRecord]:
        with self._lock:
            rows = self._conn.execute(
                """
                SELECT * FROM warmup_events
                ORDER BY ts DESC, id DESC
                LIMIT ?
                """,
                (int(limit),),
            ).fetchall()
            return [self._row_to_warmup(r) for r in rows]

    def record_reset_event(self, event: ResetEvent) -> int:
        with self._lock:
            cur = self._conn.execute(
                """
                INSERT INTO reset_events (
                    ts, account_email, model_group, bucket_window, kind,
                    prev_raw_pct, curr_raw_pct, scale_factor,
                    prev_scaled_pct, curr_scaled_pct,
                    expected_reset_ts, new_reset_ts, early_by_sec
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    event.ts,
                    event.account_email,
                    event.model_group,
                    event.bucket_window,
                    event.kind,
                    event.prev_raw_pct,
                    event.curr_raw_pct,
                    event.scale_factor,
                    event.prev_scaled_pct,
                    event.curr_scaled_pct,
                    event.expected_reset_ts,
                    event.new_reset_ts,
                    event.early_by_sec,
                ),
            )
            self._conn.commit()
            return int(cur.lastrowid)

    def list_reset_events(
        self,
        since_ts: float | None = None,
        account_email: str | None = None,
        model_group: str | None = None,
        bucket_window: str | None = None,
        early_only: bool = False,
        limit: int = 200,
    ) -> list[ResetEvent]:
        clauses: list[str] = []
        params: list[object] = []
        if since_ts is not None:
            clauses.append("ts >= ?")
            params.append(float(since_ts))
        if account_email is not None:
            clauses.append("account_email = ?")
            params.append(account_email)
        if model_group is not None:
            clauses.append("model_group = ?")
            params.append(model_group)
        if bucket_window is not None:
            clauses.append("bucket_window = ?")
            params.append(bucket_window)
        if early_only:
            clauses.append("kind = 'early_reset'")
        where = f"WHERE {' AND '.join(clauses)}" if clauses else ""
        sql = f"""
            SELECT * FROM reset_events
            {where}
            ORDER BY ts DESC, id DESC
            LIMIT ?
        """
        params.append(int(limit))
        with self._lock:
            rows = self._conn.execute(sql, params).fetchall()
            return [self._row_to_reset_event(r) for r in rows]

    def count_early_resets(
        self, account_email: str | None = None, since_ts: float | None = None
    ) -> int:
        clauses = ["kind = 'early_reset'"]
        params: list[object] = []
        if account_email is not None:
            clauses.append("account_email = ?")
            params.append(account_email)
        if since_ts is not None:
            clauses.append("ts >= ?")
            params.append(float(since_ts))
        sql = f"SELECT COUNT(*) AS cnt FROM reset_events WHERE {' AND '.join(clauses)}"
        with self._lock:
            row = self._conn.execute(sql, params).fetchone()
            return int(row["cnt"]) if row else 0
