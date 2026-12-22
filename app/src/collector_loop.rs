use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use ml_collector::SystemCollector;
use ml_core::PrivacyFilter;

use crate::clip_watch;
use crate::log;
use crate::state::AppState;

/// Как часто снимаем активное окно.
const WINDOW_TICK: Duration = Duration::from_secs(3);
/// Как часто снимаем нагрузку, сеть и батарею.
const SYSTEM_TICK: Duration = Duration::from_secs(10);
/// Как часто чистим старые подробные данные.
const PRUNE_EVERY: Duration = Duration::from_secs(6 * 3600);
const KEEP_SYSTEM_DAYS: i64 = 180;
const KEEP_PROCS_DAYS: i64 = 30;
/// Сколько подряд ошибок записи подряд не засоряют журнал.
const MAX_LOGGED_ERRORS: u32 = 20;

fn system_tick(state: &AppState) -> Duration {
    if state.inactive.load(Ordering::Relaxed) { Duration::from_secs(30) } else { SYSTEM_TICK }
}

// Keep a heartbeat well below MAX_GAP_SECS. A transition is always written immediately.
fn should_record(last: &Option<(i64, Option<ml_core::Sample>)>, current: &Option<ml_core::Sample>, ts: i64) -> bool {
    let Some((previous_ts, previous)) = last else { return true };
    if !(0..15).contains(&(ts - previous_ts)) { return true; }
    match (previous, current) {
        (None, None) => false,
        (Some(a), Some(b)) => a.app != b.app || a.title != b.title || a.url != b.url,
        _ => true,
    }
}

/// Фоновый поток: пишет активное окно и состояние ПК в базу.
pub fn spawn(state: Arc<AppState>) {
    clip_watch::spawn(state.clone());
    thread::spawn(move || {
        let mut windows = ml_collector::default_collector();
        let mut system = SystemCollector::new();
        let mut last_activity = None;
        let mut activity_version = 0;
        let mut break_recorded = false;
        let privacy = PrivacyFilter::default();
        // Instant отсчитывается от запуска Windows, поэтому вычитание из него паникует,
        // если ПК включён недавно. Берём «давно» через checked_sub.
        let long_ago = |d: Duration| Instant::now().checked_sub(d).unwrap_or_else(Instant::now);
        let mut last_system = long_ago(SYSTEM_TICK);
        let mut last_prune: Option<Instant> = None;
        let mut last_retention = 0;
        let mut errors = 0u32;
        log::info("сборщик запущен");

        let mut last_tick = Instant::now();
        loop {
            // Если поток «проспал» намного дольше обычного (сон ПК, троттлинг Windows), пишем это в журнал.
            let slept = last_tick.elapsed();
            last_tick = Instant::now();
            let interrupted = slept > Duration::from_secs(30);
            if interrupted {
                log::info(&format!("сборщик не работал {} сек (сон ПК или замедление Windows)", slept.as_secs()));
            }
            let mut result = (|| -> Result<(), String> {
                let config_version = state.clipboard_config_version.load(Ordering::Acquire);
                let settings = state.cached_recording_settings();
                if last_prune.is_none_or(|last| last.elapsed() >= PRUNE_EVERY) || last_retention != settings.retention_days {
                    let storage = state.storage.lock().map_err(|e| e.to_string())?;
                    let now = Utc::now().timestamp();
                    if settings.retention_days > 0 {
                        let cutoff = now - i64::from(settings.retention_days) * 86400;
                        storage.delete_between(i64::MIN, cutoff).map_err(|e| e.to_string())?;
                    }
                    storage.prune(now - KEEP_SYSTEM_DAYS * 86400, now - KEEP_PROCS_DAYS * 86400)
                        .map_err(|e| e.to_string())?;
                    last_prune = Some(Instant::now());
                    last_retention = settings.retention_days;
                }
                if config_version != activity_version || interrupted {
                    last_activity = None;
                    activity_version = config_version;
                }
                if state.is_paused() {
                    return Ok(());
                }
                let interactive = ml_collector::interactive_desktop();
                let sample = if interactive { windows.sample_with_url(settings.record_urls) } else { None };
                let excluded = sample.as_ref().is_some_and(|sample| settings.excludes(&sample.app));
                let sample = sample.map(|sample| privacy.apply(sample));
                let threshold = state.idle_minutes.load(Ordering::Relaxed) * 60;
                let idle = interactive && sample.as_ref().map_or_else(
                    || ml_collector::idle_seconds().unwrap_or_default(),
                    |s| s.idle_secs,
                ) >= threshold;
                let ts = sample.as_ref().map_or_else(|| Utc::now().timestamp(), |s| s.ts);
                let inactive = !interactive || excluded || idle;
                state.inactive.store(inactive, Ordering::Relaxed);
                // Один замок для записи окна и постановки на паузу сохраняет порядок событий.
                let storage = state.storage.lock().map_err(|e| e.to_string())?;
                if state.is_paused() || config_version != state.clipboard_config_version.load(Ordering::Acquire) {
                    last_activity = None;
                    return Ok(());
                }
                if (!interactive || excluded || interrupted) && !break_recorded {
                    storage.insert_activity_break(ts).map_err(|e| e.to_string())?;
                    break_recorded = true;
                }
                if !interactive || excluded {
                    last_activity = None;
                    return Ok(());
                }
                let current = if idle { Some(None) } else { sample.map(Some) };
                if let Some(current) = current {
                    if should_record(&last_activity, &current, ts) {
                        if let Some(window) = &current {
                            storage.insert_sample(window).map_err(|e| e.to_string())?;
                        } else {
                            storage.insert_activity_idle(ts).map_err(|e| e.to_string())?;
                        }
                        last_activity = Some((ts, current));
                    }
                    break_recorded = false;
                } else {
                    last_activity = None;
                }
                Ok(())
            })();
            if result.is_ok() && !state.is_paused() && last_system.elapsed() >= system_tick(&state) {
                last_system = Instant::now();
                let (sample, mut procs) = system.snapshot();
                let settings = state.cached_recording_settings();
                procs.retain(|proc| !settings.excludes(&proc.name));
                result = state.storage.lock().map_err(|e| e.to_string()).and_then(|st| {
                    if state.is_paused() {
                        return Ok(());
                    }
                    st.insert_system(&sample, &procs).map_err(|e| e.to_string())
                });
            }
            match result {
                Ok(()) => errors = 0,
                Err(e) => {
                    last_activity = None;
                    if e.contains("malformed") || e.contains("not a database") {
                        state.recover_database();
                        break_recorded = false;
                    }
                    errors += 1;
                    if errors <= MAX_LOGGED_ERRORS {
                        log::info(&format!("ошибка записи: {e}"));
                    }
                }
            }
            thread::sleep(WINDOW_TICK);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_windows_keep_heartbeats_and_transitions() {
        let sample = |ts, title: &str| Some(ml_core::Sample {
            ts, app: "app".into(), title: title.into(), idle_secs: 0, url: None,
        });
        let mut last = None;
        let mut writes = 0;
        for ts in (0..60).step_by(3) {
            let current = sample(ts,"same");
            if should_record(&last, &current, ts) {
                last = Some((ts,current));
                writes += 1;
            }
        }
        assert_eq!(writes, 4);
        assert!(should_record(&last, &sample(57,"different"), 57));
        assert!(should_record(&last, &None, 57));
        assert!(should_record(&last, &sample(30,"same"), 30));
        assert!(!should_record(&Some((54,None)), &None, 57));
    }
}
