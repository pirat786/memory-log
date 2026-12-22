use std::collections::HashMap;

use chrono::{Datelike, DateTime, Duration, Local, NaiveDate, NaiveTime, TimeZone};
use ml_core::{Category, Goal, Session};
use serde::Serialize;

use crate::state::AppState;

#[derive(Default, Serialize)]
pub struct WeekTotals {
    from: String,
    pub(crate) through: String,
    pub(crate) active_secs: i64,
    pub(crate) away_secs: i64,
    pub(crate) switches: u32,
    pub(crate) longest_focus_secs: i64,
    pub(crate) recorded_days: u32,
    categories: HashMap<Category, i64>,
    apps: HashMap<String, i64>,
    pub(crate) goals_met: HashMap<Category, u32>,
}

#[derive(Serialize)]
pub struct WeekComparison {
    current: WeekTotals,
    previous: WeekTotals,
    goals: Vec<Goal>,
}

pub(crate) fn timestamp(date: NaiveDate, time: NaiveTime) -> i64 {
    let local = date.and_time(time);
    Local.from_local_datetime(&local).earliest()
        .unwrap_or_else(|| local.and_utc().with_timezone(&Local)).timestamp()
}

pub(crate) fn aggregate(
    start: NaiveDate,
    now: DateTime<Local>,
    hours: Option<(NaiveTime, NaiveTime)>,
    goals: &[Goal],
    load_day: impl Fn(i64, i64) -> Result<(Vec<Session>, i64), String>,
) -> Result<WeekTotals, String> {
    let offset = now.weekday().num_days_from_monday();
    let through = start + Duration::days(offset.into());
    let mut totals = WeekTotals { from: start.to_string(), through: through.to_string(), ..Default::default() };
    for index in 0..=offset {
        if index >= 5 && hours.is_some() {
            break;
        }
        let date = start + Duration::days(index.into());
        let (mut from, mut to) = ml_core::time::day_bounds(date);
        if let Some((start, end)) = hours {
            from = timestamp(date, start);
            to = timestamp(date, end);
        }
        if index == offset {
            to = to.min(timestamp(date, now.time()));
        }
        if to <= from {
            continue;
        }
        let mut daily = HashMap::new();
        let (mut sessions, away) = load_day(from, to)?;
        totals.away_secs += away;
        sessions.retain_mut(|s| {
            s.start = s.start.max(from);
            s.end = s.end.min(to);
            s.end > s.start
        });
        if let Some(rhythm) = ml_core::stats::rhythm(&sessions) {
            totals.switches += rhythm.switches;
            totals.longest_focus_secs = totals.longest_focus_secs.max(rhythm.longest_focus_secs);
        }
        for session in sessions {
            let seconds = session.end.min(to) - session.start.max(from);
            if seconds > 0 {
                totals.active_secs += seconds;
                *totals.apps.entry(session.app).or_default() += seconds;
                *totals.categories.entry(session.category).or_default() += seconds;
                *daily.entry(session.category).or_insert(0i64) += seconds;
            }
        }
        if !daily.is_empty() {
            totals.recorded_days += 1;
            for goal in goals {
                if daily.get(&goal.category).copied().unwrap_or(0) <= i64::from(goal.limit_mins) * 60 {
                    *totals.goals_met.entry(goal.category).or_default() += 1;
                }
            }
        }
    }
    Ok(totals)
}

pub fn compare(state: &AppState, work_hours: Option<[u32; 2]>) -> Result<WeekComparison, String> {
    let hours = match work_hours {
        Some([start, end]) if start < end && end < 1440 => Some((
            NaiveTime::from_num_seconds_from_midnight_opt(start * 60, 0).unwrap(),
            NaiveTime::from_num_seconds_from_midnight_opt(end * 60, 0).unwrap(),
        )),
        Some(_) => return Err(crate::i18n::t(&state.lang(), "compare.invalid_hours")),
        None => None,
    };
    let now = Local::now();
    let today = now.date_naive();
    let offset = today.weekday().num_days_from_monday();
    let monday = today - Duration::days(offset.into());
    let st = state.storage.lock().map_err(|e| e.to_string())?;
    let goals = st.goals().map_err(|e| e.to_string())?;
    let from = ml_core::time::day_bounds(monday - Duration::days(7)).0;
    let to = ml_core::time::day_bounds(today).1;
    let gap = ml_core::sessions::MAX_GAP_SECS;
    let events = st.activity_between(from-gap, to+gap).map_err(|e| e.to_string())?;
    let overrides = st.category_overrides(from, to).map_err(|e| e.to_string())?;
    drop(st);
    let load = |start, end| {
        let lo = events.partition_point(|e| e.timestamp() < start-gap);
        let hi = events.partition_point(|e| e.timestamp() < end+gap);
        let (mut sessions, away) = ml_core::sessions::sessionize_with_away(
            &events[lo..hi], &state.categorizer, (start, end));
        ml_core::categorize::apply_overrides(&mut sessions, &overrides);
        Ok((sessions, away))
    };
    Ok(WeekComparison {
        current: aggregate(monday, now, hours, &goals, load)?,
        previous: aggregate(monday - Duration::days(7), now, hours, &goals, load)?,
        goals,
    })
}
