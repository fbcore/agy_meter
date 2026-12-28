//! Thread-safe SQLite storage compatible with existing Python usage.db schema.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection, Result as SqlResult, Row};

use crate::config::get_db_path;
use crate::storage::models::{
    infer_scale_factor, now_unix_secs, AccountInfo, BucketReading, BucketSample, ResetEvent,
    UsageSnapshot, WarmupRecord, ACCOUNT_PALETTE,
};

const SCHEMA_SQL: &str = r#"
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
"#;

pub struct UsageDatabase {
    pub db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl UsageDatabase {
    pub fn open_default() -> SqlResult<Self> {
        Self::open(&get_db_path())
    }

    pub fn open(path: &Path) -> SqlResult<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(Self {
            db_path: path.to_path_buf(),
            conn: Mutex::new(conn),
        })
    }

    fn row_to_account(row: &Row<'_>) -> SqlResult<AccountInfo> {
        Ok(AccountInfo {
            email: row.get("email")?,
            tier_id: row.get("tier_id")?,
            tier_name: row.get("tier_name")?,
            detected_scale: row.get("detected_scale")?,
            scale_override: row.get("scale_override")?,
            color_hex: row.get("color_hex")?,
            meter_session_id: row.get("meter_session_id")?,
            warmup_session_id: row.get("warmup_session_id")?,
            warmup_turn_count: row.get("warmup_turn_count")?,
            first_seen_ts: row.get("first_seen_ts")?,
            last_seen_ts: row.get("last_seen_ts")?,
        })
    }

    fn row_to_sample(row: &Row<'_>) -> SqlResult<BucketSample> {
        let dis: i64 = row.get("disabled")?;
        Ok(BucketSample {
            id: Some(row.get("id")?),
            ts: row.get("ts")?,
            account_email: row.get("account_email")?,
            model_group: row.get("model_group")?,
            bucket_window: row.get("bucket_window")?,
            raw_remaining_pct: row.get("raw_remaining_pct")?,
            scale_factor: row.get("scale_factor")?,
            scaled_remaining_pct: row.get("scaled_remaining_pct")?,
            reset_ts: row.get("reset_ts")?,
            disabled: dis != 0,
            source: row.get("source")?,
        })
    }

    fn row_to_warmup(row: &Row<'_>) -> SqlResult<WarmupRecord> {
        Ok(WarmupRecord {
            id: Some(row.get("id")?),
            ts: row.get("ts")?,
            account_email: row.get("account_email")?,
            model_group: row.get("model_group")?,
            reset_cycle_key: row.get("reset_cycle_key")?,
            model_used: row.get::<_, Option<String>>("model_used")?.unwrap_or_default(),
            status: row.get("status")?,
            detail: row.get::<_, Option<String>>("detail")?.unwrap_or_default(),
        })
    }

    fn row_to_reset_event(row: &Row<'_>) -> SqlResult<ResetEvent> {
        Ok(ResetEvent {
            id: Some(row.get("id")?),
            ts: row.get("ts")?,
            account_email: row.get("account_email")?,
            model_group: row.get("model_group")?,
            bucket_window: row.get("bucket_window")?,
            kind: row.get("kind")?,
            prev_raw_pct: row.get("prev_raw_pct")?,
            curr_raw_pct: row.get("curr_raw_pct")?,
            scale_factor: row.get("scale_factor")?,
            prev_scaled_pct: row.get("prev_scaled_pct")?,
            curr_scaled_pct: row.get("curr_scaled_pct")?,
            expected_reset_ts: row.get("expected_reset_ts")?,
            new_reset_ts: row.get("new_reset_ts")?,
            early_by_sec: row.get("early_by_sec")?,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_account(
        &self,
        email: &str,
        tier_id: Option<&str>,
        tier_name: Option<&str>,
        meter_session_id: Option<&str>,
        warmup_session_id: Option<&str>,
        warmup_turn_count: Option<i32>,
        now_ts: Option<f64>,
    ) -> SqlResult<AccountInfo> {
        let ts = now_ts.unwrap_or_else(now_unix_secs);
        let conn = self.conn.lock().unwrap();
        let existing: Option<AccountInfo> = conn
            .query_row(
                "SELECT * FROM accounts WHERE email = ?1",
                params![email],
                Self::row_to_account,
            )
            .ok();

        match existing {
            None => {
                let cnt: i64 = conn
                    .query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))
                    .unwrap_or(0);
                let color = ACCOUNT_PALETTE[(cnt as usize) % ACCOUNT_PALETTE.len()];
                let detected_scale = infer_scale_factor(tier_id, tier_name);
                conn.execute(
                    r#"
                    INSERT INTO accounts (
                        email, tier_id, tier_name, detected_scale, scale_override,
                        color_hex, meter_session_id, warmup_session_id, warmup_turn_count,
                        first_seen_ts, last_seen_ts
                    ) VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, ?9)
                    "#,
                    params![
                        email,
                        tier_id,
                        tier_name,
                        detected_scale,
                        color,
                        meter_session_id,
                        warmup_session_id,
                        warmup_turn_count.unwrap_or(0),
                        ts,
                    ],
                )?;
            }
            Some(ex) => {
                let new_tier_id = tier_id.map(|s| s.to_string()).or(ex.tier_id);
                let new_tier_name = tier_name.map(|s| s.to_string()).or(ex.tier_name);
                let new_detected = if tier_id.is_some() || tier_name.is_some() {
                    infer_scale_factor(new_tier_id.as_deref(), new_tier_name.as_deref())
                } else {
                    ex.detected_scale
                };
                let new_meter_sid = meter_session_id
                    .map(|s| s.to_string())
                    .or(ex.meter_session_id);
                let new_warmup_sid = warmup_session_id
                    .map(|s| s.to_string())
                    .or(ex.warmup_session_id);
                let new_turn_count = warmup_turn_count.unwrap_or(ex.warmup_turn_count);
                conn.execute(
                    r#"
                    UPDATE accounts
                    SET tier_id = ?1, tier_name = ?2, detected_scale = ?3,
                        meter_session_id = ?4, warmup_session_id = ?5, warmup_turn_count = ?6,
                        last_seen_ts = ?7
                    WHERE email = ?8
                    "#,
                    params![
                        new_tier_id,
                        new_tier_name,
                        new_detected,
                        new_meter_sid,
                        new_warmup_sid,
                        new_turn_count,
                        ts,
                        email,
                    ],
                )?;
            }
        }

        conn.query_row(
            "SELECT * FROM accounts WHERE email = ?1",
            params![email],
            Self::row_to_account,
        )
    }

    pub fn get_account(&self, email: &str) -> Option<AccountInfo> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT * FROM accounts WHERE email = ?1",
            params![email],
            Self::row_to_account,
        )
        .ok()
    }

    pub fn list_accounts(&self) -> Vec<AccountInfo> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare("SELECT * FROM accounts ORDER BY last_seen_ts DESC") else {
            return Vec::new();
        };
        stmt.query_map([], Self::row_to_account)
            .map(|iter| iter.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    pub fn set_account_scale_override(&self, email: &str, scale_override: Option<f64>) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE accounts SET scale_override = ?1 WHERE email = ?2",
            params![scale_override, email],
        )?;
        Ok(())
    }

    pub fn set_account_warmup_session(
        &self,
        email: &str,
        warmup_session_id: Option<&str>,
        turn_count: i32,
    ) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE accounts SET warmup_session_id = ?1, warmup_turn_count = ?2 WHERE email = ?3",
            params![warmup_session_id, turn_count, email],
        )?;
        Ok(())
    }

    pub fn save_snapshot(&self, snapshot: &UsageSnapshot) -> SqlResult<Vec<BucketSample>> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut saved = Vec::with_capacity(snapshot.buckets.len());
        for b in &snapshot.buckets {
            let scaled = b.raw_remaining_pct * snapshot.scale_factor;
            tx.execute(
                r#"
                INSERT INTO usage_samples (
                    ts, account_email, model_group, bucket_window,
                    raw_remaining_pct, scale_factor, scaled_remaining_pct,
                    reset_ts, disabled, source
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                "#,
                params![
                    snapshot.ts,
                    snapshot.account_email,
                    b.model_group,
                    b.bucket_window,
                    b.raw_remaining_pct,
                    snapshot.scale_factor,
                    scaled,
                    b.reset_ts,
                    if b.disabled { 1_i64 } else { 0_i64 },
                    snapshot.source,
                ],
            )?;
            let id = tx.last_insert_rowid();
            saved.push(BucketSample {
                id: Some(id),
                ts: snapshot.ts,
                account_email: snapshot.account_email.clone(),
                model_group: b.model_group.clone(),
                bucket_window: b.bucket_window.clone(),
                raw_remaining_pct: b.raw_remaining_pct,
                scale_factor: snapshot.scale_factor,
                scaled_remaining_pct: scaled,
                reset_ts: b.reset_ts,
                disabled: b.disabled,
                source: snapshot.source.clone(),
            });
        }
        tx.commit()?;
        Ok(saved)
    }

    pub fn get_latest_sample_for_bucket(
        &self,
        account_email: &str,
        model_group: &str,
        bucket_window: &str,
    ) -> Option<BucketSample> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            r#"
            SELECT * FROM usage_samples
            WHERE account_email = ?1 AND model_group = ?2 AND bucket_window = ?3
            ORDER BY ts DESC, id DESC
            LIMIT 1
            "#,
            params![account_email, model_group, bucket_window],
            Self::row_to_sample,
        )
        .ok()
    }

    pub fn get_latest_snapshot_for_account(&self, account_email: &str) -> Option<UsageSnapshot> {
        let acct = self.get_account(account_email);
        let conn = self.conn.lock().unwrap();
        let (latest_ts, source, scale_factor): (f64, String, f64) = conn
            .query_row(
                r#"
                SELECT ts, source, scale_factor FROM usage_samples
                WHERE account_email = ?1
                ORDER BY ts DESC, id DESC
                LIMIT 1
                "#,
                params![account_email],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok()?;

        let mut stmt = conn
            .prepare(
                r#"
                SELECT model_group, bucket_window, raw_remaining_pct, reset_ts, disabled
                FROM usage_samples
                WHERE account_email = ?1 AND ABS(ts - ?2) < 1.0
                ORDER BY id ASC
                "#,
            )
            .ok()?;
        let buckets = stmt
            .query_map(params![account_email, latest_ts], |r| {
                let dis: i64 = r.get(4)?;
                Ok(BucketReading {
                    model_group: r.get(0)?,
                    bucket_window: r.get(1)?,
                    raw_remaining_pct: r.get(2)?,
                    reset_ts: r.get(3)?,
                    disabled: dis != 0,
                    raw_description: String::new(),
                })
            })
            .ok()?
            .filter_map(|r| r.ok())
            .collect();

        Some(UsageSnapshot {
            ts: latest_ts,
            account_email: account_email.to_string(),
            tier_id: acct.as_ref().and_then(|a| a.tier_id.clone()),
            tier_name: acct.as_ref().and_then(|a| a.tier_name.clone()),
            scale_factor: acct
                .as_ref()
                .map(|a| a.effective_scale())
                .unwrap_or(scale_factor),
            buckets,
            source,
        })
    }

    pub fn get_samples_in_range(
        &self,
        model_group: &str,
        bucket_window: &str,
        since_ts: Option<f64>,
        until_ts: Option<f64>,
    ) -> Vec<BucketSample> {
        let mut clauses = vec!["model_group = ?".to_string(), "bucket_window = ?".to_string()];
        let mut dyn_params: Vec<rusqlite::types::Value> = vec![
            model_group.to_string().into(),
            bucket_window.to_string().into(),
        ];
        if let Some(s) = since_ts {
            clauses.push("ts >= ?".to_string());
            dyn_params.push(s.into());
        }
        if let Some(u) = until_ts {
            clauses.push("ts <= ?".to_string());
            dyn_params.push(u.into());
        }
        let sql = format!(
            "SELECT * FROM usage_samples WHERE {} ORDER BY ts ASC, id ASC",
            clauses.join(" AND ")
        );
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        stmt.query_map(rusqlite::params_from_iter(dyn_params), Self::row_to_sample)
            .map(|it| it.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    pub fn get_recent_samples_for_bucket(
        &self,
        account_email: &str,
        model_group: &str,
        bucket_window: &str,
        since_ts: f64,
    ) -> Vec<BucketSample> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(
            r#"
            SELECT * FROM usage_samples
            WHERE account_email = ?1 AND model_group = ?2 AND bucket_window = ?3 AND ts >= ?4
            ORDER BY ts ASC, id ASC
            "#,
        ) else {
            return Vec::new();
        };
        stmt.query_map(
            params![account_email, model_group, bucket_window, since_ts],
            Self::row_to_sample,
        )
        .map(|it| it.filter_map(|r| r.ok()).collect())
        .unwrap_or_default()
    }

    pub fn record_warmup_event(&self, record: &WarmupRecord) -> SqlResult<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO warmup_events (
                ts, account_email, model_group, reset_cycle_key, model_used, status, detail
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                record.ts,
                record.account_email,
                record.model_group,
                record.reset_cycle_key,
                record.model_used,
                record.status,
                record.detail,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn get_last_warmup_event(&self, account_email: &str, model_group: &str) -> Option<WarmupRecord> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            r#"
            SELECT * FROM warmup_events
            WHERE account_email = ?1 AND model_group = ?2
            ORDER BY ts DESC, id DESC
            LIMIT 1
            "#,
            params![account_email, model_group],
            Self::row_to_warmup,
        )
        .ok()
    }

    pub fn get_last_successful_warmup_for_cycle(
        &self,
        account_email: &str,
        model_group: &str,
        reset_cycle_key: &str,
    ) -> Option<WarmupRecord> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            r#"
            SELECT * FROM warmup_events
            WHERE account_email = ?1 AND model_group = ?2 AND reset_cycle_key = ?3 AND status = 'success'
            ORDER BY ts DESC, id DESC
            LIMIT 1
            "#,
            params![account_email, model_group, reset_cycle_key],
            Self::row_to_warmup,
        )
        .ok()
    }

    pub fn list_recent_warmups(&self, limit: usize) -> Vec<WarmupRecord> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(
            "SELECT * FROM warmup_events ORDER BY ts DESC, id DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        stmt.query_map(params![limit as i64], Self::row_to_warmup)
            .map(|it| it.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    pub fn record_reset_event(&self, event: &ResetEvent) -> SqlResult<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO reset_events (
                ts, account_email, model_group, bucket_window, kind,
                prev_raw_pct, curr_raw_pct, scale_factor,
                prev_scaled_pct, curr_scaled_pct,
                expected_reset_ts, new_reset_ts, early_by_sec
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            "#,
            params![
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
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_reset_events(
        &self,
        since_ts: Option<f64>,
        account_email: Option<&str>,
        model_group: Option<&str>,
        bucket_window: Option<&str>,
        early_only: bool,
        limit: usize,
    ) -> Vec<ResetEvent> {
        let mut clauses: Vec<String> = Vec::new();
        let mut dyn_params: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(s) = since_ts {
            clauses.push("ts >= ?".to_string());
            dyn_params.push(s.into());
        }
        if let Some(a) = account_email {
            clauses.push("account_email = ?".to_string());
            dyn_params.push(a.to_string().into());
        }
        if let Some(g) = model_group {
            clauses.push("model_group = ?".to_string());
            dyn_params.push(g.to_string().into());
        }
        if let Some(w) = bucket_window {
            clauses.push("bucket_window = ?".to_string());
            dyn_params.push(w.to_string().into());
        }
        if early_only {
            clauses.push("kind = 'early_reset'".to_string());
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let sql = format!("SELECT * FROM reset_events {where_sql} ORDER BY ts DESC, id DESC LIMIT ?");
        dyn_params.push((limit as i64).into());

        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        stmt.query_map(rusqlite::params_from_iter(dyn_params), Self::row_to_reset_event)
            .map(|it| it.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    pub fn count_early_resets(&self, account_email: Option<&str>, since_ts: Option<f64>) -> i64 {
        let mut clauses = vec!["kind = 'early_reset'".to_string()];
        let mut dyn_params: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(a) = account_email {
            clauses.push("account_email = ?".to_string());
            dyn_params.push(a.to_string().into());
        }
        if let Some(s) = since_ts {
            clauses.push("ts >= ?".to_string());
            dyn_params.push(s.into());
        }
        let sql = format!("SELECT COUNT(*) FROM reset_events WHERE {}", clauses.join(" AND "));
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            &sql,
            rusqlite::params_from_iter(dyn_params),
            |r| r.get(0),
        )
        .unwrap_or(0)
    }

    pub fn flush(&self) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
        }
    }
}
