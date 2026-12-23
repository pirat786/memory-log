//! Интервальное сжатие активности, нормализация имён процессов и даунсемплинг метрик.

use ml_core::sessions::{LEGACY_IDLE_SECS, MAX_GAP_SECS};
use ml_core::{ActivityEvent, Sample, Timestamp};
use rusqlite::{params, Connection, Transaction};

use crate::{opt_url, Result, BREAK_EVENT, IDLE_EVENT};

pub(crate) const INTERVAL_STEP_SECS: i64 = 60;
const DAY_SECONDS: i64 = 86_400;

/// Разворачивает интервал `[ts, end_ts]` в опорные точки с шагом `<= MAX_GAP_SECS`,
/// сохраняя точные границы для `sessionize_with_away`.
pub(crate) fn push_interval_events(
    out: &mut Vec<ActivityEvent>,
    ts: Timestamp,
    end_ts: Timestamp,
    kind: u8,
    app: String,
    title: String,
    idle_secs: u32,
    url: String,
) {
    let real_end = if end_ts > ts { end_ts } else { ts };
    match kind {
        BREAK_EVENT => out.push(ActivityEvent::Break(ts)),
        IDLE_EVENT => {
            let mut cur = ts;
            while cur < real_end {
                out.push(ActivityEvent::Idle(cur));
                cur = (cur + INTERVAL_STEP_SECS).min(real_end);
            }
            out.push(ActivityEvent::Idle(real_end));
        }
        _ => {
            let url_opt = opt_url(url);
            if real_end == ts {
                out.push(ActivityEvent::Window(Sample { ts, app, title, idle_secs, url: url_opt }));
                return;
            }
            let mut cur = ts;
            while cur < real_end {
                out.push(ActivityEvent::Window(Sample {
                    ts: cur,
                    app: app.clone(),
                    title: title.clone(),
                    idle_secs,
                    url: url_opt.clone(),
                }));
                cur = (cur + INTERVAL_STEP_SECS).min(real_end);
            }
            out.push(ActivityEvent::Window(Sample {
                ts: real_end,
                app,
                title,
                idle_secs,
                url: url_opt,
            }));
        }
    }
}

struct CompactRow {
    ts: i64,
    end_ts: i64,
    app: String,
    title: String,
    idle_secs: u32,
    is_break: u8,
    url: String,
}

fn compact_samples(tx: &Transaction<'_>) -> Result<()> {
    let mut rows: Vec<CompactRow> = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT ts, app, title, idle_secs, is_break, url, end_ts
             FROM samples ORDER BY ts, rowid",
        )?;
        let iter = stmt.query_map([], |r| {
            Ok(CompactRow {
                ts: r.get(0)?,
                app: r.get(1)?,
                title: r.get(2)?,
                idle_secs: r.get(3)?,
                is_break: r.get(4)?,
                url: r.get(5)?,
                end_ts: r.get(6)?,
            })
        })?;
        for row in iter {
            let r = row?;
            let r_end = if r.end_ts > r.ts { r.end_ts } else { r.ts };
            let merged = if let Some(last) = rows.last_mut() {
                let last_end = if last.end_ts > last.ts { last.end_ts } else { last.ts };
                let same_day = last.ts / DAY_SECONDS == r.ts / DAY_SECONDS;
                let can_merge = same_day
                    && r.is_break != BREAK_EVENT
                    && last.is_break == r.is_break
                    && r.ts >= last_end
                    && r.ts - last_end <= MAX_GAP_SECS
                    && last.app == r.app
                    && last.title == r.title
                    && last.url == r.url
                    && (last.idle_secs >= LEGACY_IDLE_SECS) == (r.idle_secs >= LEGACY_IDLE_SECS);
                if can_merge {
                    last.end_ts = r_end.max(last_end);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if !merged {
                rows.push(CompactRow {
                    end_ts: r_end,
                    ..r
                });
            }
        }
    }

    tx.execute("DELETE FROM samples", [])?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO samples (ts, app, title, idle_secs, is_break, url, end_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for r in rows {
            let end_val = if r.end_ts > r.ts { r.end_ts } else { 0 };
            insert.execute(params![r.ts, r.app, r.title, r.idle_secs, r.is_break, r.url, end_val])?;
        }
    }
    Ok(())
}

struct PeerCompactRow {
    device: String,
    day: i64,
    ts: i64,
    end_ts: i64,
    app: String,
    title: String,
    idle_secs: u32,
    kind: u8,
    url: String,
}

fn compact_peer_samples(tx: &Transaction<'_>) -> Result<()> {
    let mut rows: Vec<PeerCompactRow> = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT device, day, ts, app, title, idle_secs, kind, url, end_ts
             FROM sync_peer_samples ORDER BY device, day, ts, position",
        )?;
        let iter = stmt.query_map([], |r| {
            Ok(PeerCompactRow {
                device: r.get(0)?,
                day: r.get(1)?,
                ts: r.get(2)?,
                app: r.get(3)?,
                title: r.get(4)?,
                idle_secs: r.get(5)?,
                kind: r.get(6)?,
                url: r.get(7)?,
                end_ts: r.get(8)?,
            })
        })?;
        for row in iter {
            let r = row?;
            let r_end = if r.end_ts > r.ts { r.end_ts } else { r.ts };
            let merged = if let Some(last) = rows.last_mut() {
                let last_end = if last.end_ts > last.ts { last.end_ts } else { last.ts };
                let can_merge = last.device == r.device
                    && last.day == r.day
                    && r.kind != BREAK_EVENT
                    && last.kind == r.kind
                    && r.ts >= last_end
                    && r.ts - last_end <= MAX_GAP_SECS
                    && last.app == r.app
                    && last.title == r.title
                    && last.url == r.url
                    && (last.idle_secs >= LEGACY_IDLE_SECS) == (r.idle_secs >= LEGACY_IDLE_SECS);
                if can_merge {
                    last.end_ts = r_end.max(last_end);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if !merged {
                rows.push(PeerCompactRow {
                    end_ts: r_end,
                    ..r
                });
            }
        }
    }

    tx.execute("DELETE FROM sync_peer_samples", [])?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO sync_peer_samples (device, day, position, ts, app, title, idle_secs, kind, url, end_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        let mut prev_key = (String::new(), i64::MIN);
        let mut pos = 0i64;
        for r in rows {
            if prev_key.0 != r.device || prev_key.1 != r.day {
                prev_key = (r.device.clone(), r.day);
                pos = 0;
            }
            let end_val = if r.end_ts > r.ts { r.end_ts } else { 0 };
            insert.execute(params![
                r.device, r.day, pos, r.ts, r.app, r.title, r.idle_secs, r.kind, r.url, end_val
            ])?;
            pos += 1;
        }
    }
    Ok(())
}

fn normalize_proc_samples(tx: &Transaction<'_>) -> Result<()> {
    let has_name_col: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('proc_samples') WHERE name = 'name')",
        [],
        |r| r.get(0),
    )?;
    if !has_name_col {
        return Ok(());
    }
    tx.execute_batch(
        "INSERT OR IGNORE INTO proc_names (name) SELECT DISTINCT name FROM proc_samples;
         CREATE TABLE proc_samples_new (
             ts      INTEGER NOT NULL,
             name_id INTEGER NOT NULL,
             cpu     REAL    NOT NULL,
             mem_mb  INTEGER NOT NULL
         );
         INSERT INTO proc_samples_new (ts, name_id, cpu, mem_mb)
             SELECT p.ts, n.id, p.cpu, p.mem_mb
             FROM proc_samples p
             JOIN proc_names n ON n.name = p.name;
         DROP TABLE proc_samples;
         ALTER TABLE proc_samples_new RENAME TO proc_samples;
         CREATE INDEX idx_proc_ts ON proc_samples(ts);",
    )?;
    Ok(())
}

pub(crate) fn migrate_v14_compact_and_normalize(tx: &Transaction<'_>) -> Result<()> {
    compact_samples(tx)?;
    compact_peer_samples(tx)?;
    normalize_proc_samples(tx)?;
    Ok(())
}

/// Агрегирует `system_samples` в бакеты по `bucket_secs` секунд на интервале `[from_ts, to_ts)`.
/// Идемпотентно: трогает только бакеты с `COUNT(*) > 1`.
pub(crate) fn downsample_system(
    conn: &Connection,
    from_ts: Timestamp,
    to_ts: Timestamp,
    bucket_secs: i64,
) -> Result<()> {
    if from_ts >= to_ts || bucket_secs <= 0 {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    let buckets: Vec<i64> = {
        let mut stmt = tx.prepare_cached(
            "SELECT (ts / ?3) AS b FROM system_samples
             WHERE ts >= ?1 AND ts < ?2
             GROUP BY b HAVING COUNT(*) > 1",
        )?;
        let rows = stmt.query_map(params![from_ts, to_ts, bucket_secs], |r| r.get(0))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    if buckets.is_empty() {
        return Ok(());
    }
    {
        let mut agg_stmt = tx.prepare_cached(
            "SELECT MIN(ts), AVG(cpu), AVG(mem), CAST(ROUND(AVG(mem_used_mb)) AS INTEGER),
                    SUM(net_rx), SUM(net_tx), AVG(disk_free_gb),
                    CASE WHEN AVG(battery_pct) IS NULL THEN NULL ELSE CAST(ROUND(AVG(battery_pct)) AS INTEGER) END,
                    MAX(on_battery), AVG(temp_c), MAX(uptime_s)
             FROM system_samples WHERE ts >= ?1 AND ts < ?2",
        )?;
        let mut del_stmt = tx.prepare_cached(
            "DELETE FROM system_samples WHERE ts >= ?1 AND ts < ?2",
        )?;
        let mut ins_stmt = tx.prepare_cached(
            "INSERT INTO system_samples (ts, cpu, mem, mem_used_mb, net_rx, net_tx, disk_free_gb, battery_pct, on_battery, temp_c, uptime_s)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        for b in buckets {
            let b_start = b * bucket_secs;
            let b_end = b_start + bucket_secs;
            let row = agg_stmt.query_row(params![b_start, b_end], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Option<f64>>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                    r.get::<_, Option<f64>>(9)?,
                    r.get::<_, i64>(10)?,
                ))
            })?;
            del_stmt.execute(params![b_start, b_end])?;
            ins_stmt.execute(params![
                row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7, row.8, row.9, row.10
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Агрегирует `proc_samples` в бакеты по `bucket_secs` секунд на интервале `[from_ts, to_ts)`.
/// Идемпотентно: трогает только бакеты, где у какого-либо `name_id` больше одной записи.
pub(crate) fn downsample_procs(
    conn: &Connection,
    from_ts: Timestamp,
    to_ts: Timestamp,
    bucket_secs: i64,
) -> Result<()> {
    if from_ts >= to_ts || bucket_secs <= 0 {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    let buckets: Vec<i64> = {
        let mut stmt = tx.prepare_cached(
            "SELECT (ts / ?3) AS b FROM proc_samples
             WHERE ts >= ?1 AND ts < ?2
             GROUP BY b, name_id HAVING COUNT(*) > 1",
        )?;
        let rows = stmt.query_map(params![from_ts, to_ts, bucket_secs], |r| r.get(0))?;
        let mut list: Vec<i64> = rows.collect::<std::result::Result<_, _>>()?;
        list.sort_unstable();
        list.dedup();
        list
    };
    if buckets.is_empty() {
        return Ok(());
    }
    {
        let mut agg_stmt = tx.prepare_cached(
            "SELECT MIN(ts), name_id, AVG(cpu), MAX(mem_mb)
             FROM proc_samples WHERE ts >= ?1 AND ts < ?2
             GROUP BY name_id",
        )?;
        let mut del_stmt = tx.prepare_cached(
            "DELETE FROM proc_samples WHERE ts >= ?1 AND ts < ?2",
        )?;
        let mut ins_stmt = tx.prepare_cached(
            "INSERT INTO proc_samples (ts, name_id, cpu, mem_mb) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for b in buckets {
            let b_start = b * bucket_secs;
            let b_end = b_start + bucket_secs;
            let rows: Vec<(i64, i64, f64, i64)> = {
                let it = agg_stmt.query_map(params![b_start, b_end], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
                it.collect::<std::result::Result<_, _>>()?
            };
            del_stmt.execute(params![b_start, b_end])?;
            for (ts, name_id, cpu, mem_mb) in rows {
                ins_stmt.execute(params![ts, name_id, cpu, mem_mb])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}
