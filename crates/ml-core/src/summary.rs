use std::collections::HashMap;

use serde::Serialize;

use crate::model::{Bookmark, Category, ClipEntry, Download, Goal, ProcSample, Session, SystemSample, Timestamp};
use crate::sites;
use crate::stats::{self, Health, LoadStats, NetStats, ProcLoad, Rhythm};
use crate::timeline::{self, TimelineBlock};

/// Минимальная длина «фокуса», чтобы попасть в сводку.
pub const FOCUS_MIN_SECS: i64 = 20 * 60;

#[derive(Debug, Clone, Serialize)]
pub struct CategoryTime {
    pub category: Category,
    pub secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppTime {
    pub app: String,
    pub secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FocusBlock {
    pub app: String,
    pub start: Timestamp,
    pub end: Timestamp,
    pub category: Category,
}

#[derive(Debug, Clone, Serialize)]
pub struct GoalProgress {
    pub category: Category,
    pub limit_mins: u32,
    pub used_mins: u32,
}

/// Всё, что нужно для сводки одного дня.
pub struct DayInput<'a> {
    pub date: &'a str,
    pub bounds: (Timestamp, Timestamp),
    pub sessions: &'a [Session],
    /// Сколько секунд человека не было за компьютером (см. `sessions::sessionize_with_away`).
    pub away_secs: i64,
    pub bookmarks: Vec<Bookmark>,
    pub system: &'a [SystemSample],
    pub procs: &'a [ProcSample],
    pub downloads: Vec<Download>,
    pub clips: Vec<ClipEntry>,
    pub goals: &'a [Goal],
}

#[derive(Debug, Clone, Serialize)]
pub struct DaySummary {
    pub date: String,
    pub day_start: Timestamp,
    pub day_end: Timestamp,
    pub active_secs: i64,
    pub away_secs: i64,
    pub by_category: Vec<CategoryTime>,
    pub top_apps: Vec<AppTime>,
    pub focus_blocks: Vec<FocusBlock>,
    /// Точные отрезки шкалы и отфильтрованной истории, от новых к старым.
    pub timeline: Vec<Session>,
    pub history_blocks: Vec<TimelineBlock>,
    pub sites: Vec<SiteTime>,
    pub bookmarks: Vec<Bookmark>,
    pub rhythm: Option<Rhythm>,
    pub load: Option<LoadStats>,
    pub net: Option<NetStats>,
    pub procs: Vec<ProcLoad>,
    pub health: Option<Health>,
    pub downloads: Vec<Download>,
    /// Скопированное за день, от новых к старым.
    pub clips: Vec<ClipEntry>,
    pub goals: Vec<GoalProgress>,
}

pub fn build(input: DayInput) -> DaySummary {
    let sessions = input.sessions;
    let mut cats: HashMap<Category, i64> = HashMap::new();
    let mut apps: HashMap<&str, i64> = HashMap::new();
    for s in sessions {
        *cats.entry(s.category).or_default() += s.secs();
        *apps.entry(s.app.as_str()).or_default() += s.secs();
    }

    let goals = input
        .goals
        .iter()
        .map(|g| GoalProgress {
            category: g.category,
            limit_mins: g.limit_mins,
            used_mins: (cats.get(&g.category).copied().unwrap_or(0) / 60) as u32,
        })
        .collect();

    let mut by_category: Vec<_> = cats.into_iter().map(|(category, secs)| CategoryTime { category, secs }).collect();
    by_category.sort_by(|a, b| b.secs.cmp(&a.secs));

    let mut top_apps: Vec<_> = apps.into_iter().map(|(app, secs)| AppTime { app: app.to_string(), secs }).collect();
    top_apps.sort_by(|a, b| b.secs.cmp(&a.secs));
    top_apps.truncate(8);

    DaySummary {
        date: input.date.to_string(),
        day_start: input.bounds.0,
        day_end: input.bounds.1,
        active_secs: sessions.iter().map(Session::secs).sum(),
        away_secs: input.away_secs,
        by_category,
        top_apps,
        focus_blocks: focus_blocks(sessions),
        timeline: sessions.iter().rev().cloned().collect(),
        history_blocks: timeline::build(sessions),
        sites: site_times(sessions),
        bookmarks: input.bookmarks,
        rhythm: stats::rhythm(sessions),
        load: stats::load_stats(input.system),
        net: stats::net_stats(input.system),
        procs: stats::proc_loads(input.procs, 6),
        health: stats::health(input.system),
        downloads: input.downloads,
        clips: input.clips.into_iter().rev().collect(),
        goals,
    }
}

/// Время на сайте. Пустое название — браузер, но сайт не узнан.
#[derive(Debug, Clone, Serialize)]
pub struct SiteTime {
    pub site: String,
    pub secs: i64,
}

fn site_times(sessions: &[Session]) -> Vec<SiteTime> {
    let mut by_site: HashMap<String, i64> = HashMap::new();
    for s in sessions {
        if let Some(site) = s.url.as_deref().and_then(sites::site_of_url) {
            *by_site.entry(site).or_default() += s.secs();
        } else if let Some(site) = sites::site_of(&s.app, &s.title) {
            *by_site.entry(site.to_string()).or_default() += s.secs();
        }
    }
    let mut out: Vec<SiteTime> = by_site.into_iter().map(|(site, secs)| SiteTime { site, secs }).collect();
    out.sort_by(|a, b| b.secs.cmp(&a.secs).then_with(|| a.site.cmp(&b.site)));
    out.truncate(8);
    out
}

/// Подряд идущие отрезки в одной программе (заголовок окна не важен).
pub(crate) fn merge_blocks(sessions: &[Session]) -> Vec<FocusBlock> {
    let mut blocks: Vec<FocusBlock> = Vec::new();
    for s in sessions {
        match blocks.last_mut() {
            Some(b) if b.app == s.app && s.start == b.end => b.end = s.end,
            _ => blocks.push(FocusBlock { app: s.app.clone(), start: s.start, end: s.end, category: s.category }),
        }
    }
    blocks
}

fn focus_blocks(sessions: &[Session]) -> Vec<FocusBlock> {
    let mut blocks = merge_blocks(sessions);
    blocks.retain(|b| b.end - b.start >= FOCUS_MIN_SECS);
    blocks.sort_by(|a, b| (b.end - b.start).cmp(&(a.end - a.start)));
    blocks.truncate(5);
    blocks
}

#[derive(Debug, Clone, Serialize)]
pub struct WeekDay {
    pub date: String,
    pub active_secs: i64,
    pub top_category: Option<Category>,
}

/// Краткая строка для недельного обзора.
pub fn week_day(date: &str, sessions: &[Session]) -> WeekDay {
    let mut cats: HashMap<Category, i64> = HashMap::new();
    for s in sessions {
        *cats.entry(s.category).or_default() += s.secs();
    }
    WeekDay {
        date: date.to_string(),
        active_secs: sessions.iter().map(Session::secs).sum(),
        top_category: cats.into_iter().max_by_key(|(_, secs)| *secs).map(|(c, _)| c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(start: i64, end: i64, app: &str, title: &str) -> Session {
        Session { start, end, app: app.into(), title: title.into(), category: Category::Work, url: None }
    }

    #[test]
    fn totals_focus_and_goals() {
        let sessions = vec![
            session(0, 600, "winword", "a"),
            session(600, 1500, "winword", "b"),
            session(1500, 1560, "chrome", "c"),
        ];
        let goals = [Goal { category: Category::Work, limit_mins: 20 }];
        let s = build(DayInput {
            date: "2026-10-27",
            bounds: (0, 86400),
            sessions: &sessions,
            away_secs: 120,
            bookmarks: vec![],
            system: &[],
            procs: &[],
            downloads: vec![],
            clips: vec![],
            goals: &goals,
        });
        assert_eq!(s.active_secs, 1560);
        assert_eq!(s.away_secs, 120);
        assert_eq!(s.top_apps[0].app, "winword");
        assert_eq!(s.focus_blocks.len(), 1);
        assert_eq!(s.focus_blocks[0].end, 1500);
        assert_eq!(s.goals[0].used_mins, 26);
        assert!(s.load.is_none());
        // Два куска winword с разными заголовками склеиваются в один блок.
        assert_eq!(s.timeline.len(), 3);
        assert_eq!(s.timeline[0].app, "chrome");
        assert_eq!(s.history_blocks.len(), 2);
        assert_eq!(s.history_blocks[1].title_count, 2);
        // «chrome» в тесте с заголовком «c» — браузер без известного сайта.
        assert_eq!(s.sites.len(), 1);
        assert_eq!(s.sites[0].site, "");
        assert_eq!(s.sites[0].secs, 60);
    }
}
